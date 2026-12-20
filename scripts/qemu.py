#!/usr/bin/env python3
"""Run Meridian OS with OVMF or SeaBIOS, or check its hardware-facing paths."""

import argparse
import errno
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import select
import subprocess
import tempfile
import time


# Linux KVM UAPI system requests: _IO(0xAE, nr).
KVM_GET_API_VERSION = 0xAE00
KVM_CREATE_VM = 0xAE01


def choose_accelerator():
    """Probe read/write access as the same user who will run QEMU."""
    try:
        device = os.open("/dev/kvm", os.O_RDWR | os.O_CLOEXEC)
    except OSError as error:
        if error.errno == errno.ENOENT:
            return "tcg", "/dev/kvm is missing"
        if error.errno in (errno.EACCES, errno.EPERM):
            return "tcg", "no read/write access to /dev/kvm"
        return "tcg", f"cannot open /dev/kvm: {error.strerror}"
    try:
        if fcntl.ioctl(device, KVM_GET_API_VERSION) != 12:
            return "tcg", "unsupported /dev/kvm API version"
        # An open device does not guarantee permission to create a VM.
        # Probe an empty VM and release it before starting QEMU.
        vm = fcntl.ioctl(device, KVM_CREATE_VM, 0)
        os.close(vm)
    except OSError as error:
        return "tcg", f"/dev/kvm not usable: {error.strerror}"
    finally:
        os.close(device)
    return "kvm", "/dev/kvm passed read/write and VM creation checks"


def ovmf_files():
    names = ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd")
    code, variables = os.environ.get("OVMF_CODE"), os.environ.get("OVMF_VARS")
    if code or variables:
        if not code or not variables or not all(Path(p).is_file() for p in (code, variables)):
            raise RuntimeError("Set both OVMF_CODE and OVMF_VARS to a matching OVMF pair")
        return Path(code), Path(variables)
    for directory in (Path("/usr/share/OVMF"), Path("/usr/share/edk2/x64")):
        for pair in (names, ("OVMF_CODE.fd", "OVMF_VARS.fd")):
            files = tuple(directory / n for n in pair)
            if all(p.is_file() for p in files):
                return files
    raise RuntimeError("OVMF not found; install ovmf or set OVMF_CODE/OVMF_VARS")


def arguments(build, work, accelerator, firmware):
    # Both guests boot from private copies. SeaBIOS is QEMU's default x86
    # firmware and needs neither OVMF variables nor a standalone ESP.
    if firmware == "bios":
        disk = build / "meridian-bios.img"
        if not disk.is_file():
            raise SystemExit("BIOS disk image missing; run make bios")
        image = shutil.copyfile(disk, work / disk.name)
        drives = ["-drive", f"if=ide,index=0,media=disk,format=raw,file={image}"]
    else:
        if not (build / "esp/EFI/BOOT/BOOTX64.EFI").is_file():
            raise SystemExit("UEFI image missing; run make")
        code, variables = ovmf_files()
        nvram = shutil.copyfile(variables, work / "vars.fd")
        esp = shutil.copytree(build / "esp", work / "esp")
        drives = [
            "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={code}",
            "-drive", f"if=pflash,format=raw,unit=1,file={nvram}",
            "-drive", f"format=raw,file=fat:rw:{esp}",
        ]
    return [
        os.environ.get("QEMU", "qemu-system-x86_64"),
        "-machine", f"q35,accel={accelerator}", "-m", "256M", "-smp", "1",
        *drives, "-boot", "order=c", "-nic", "none", "-monitor", "none",
    ]


def expect(serial, process, pattern, *, after=0, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        transcript = serial.read_text(errors="replace")
        match = re.search(pattern, transcript[after:])
        if match:
            return after + match.end(), match.groups()
        if process.poll() is not None:
            break
        time.sleep(0.05)
    raise RuntimeError(f"did not see {pattern!r} in guest serial log")


class QMP:
    def __init__(self, process):
        self.process = process
        self.buffer = bytearray()

    def read(self):
        deadline = time.monotonic() + 5
        fd = self.process.stdout.fileno()
        while b"\n" not in self.buffer:
            wait = max(0, deadline - time.monotonic())
            if not select.select([fd], [], [], wait)[0]:
                raise RuntimeError("QMP response timed out")
            data = os.read(fd, 4096)
            if not data:
                raise RuntimeError("QMP connection closed")
            self.buffer.extend(data)
        line, _, self.buffer = self.buffer.partition(b"\n")
        return json.loads(line)

    def write(self, payload):
        self.process.stdin.write(json.dumps(payload).encode() + b"\n")
        self.process.stdin.flush()


def qmp_command(stream, name, values=None):
    req = {"execute": name}
    if values:
        req["arguments"] = values
    stream.write(req)
    while True:
        result = stream.read()
        if "error" in result:
            raise RuntimeError(result["error"])
        if "return" in result:
            return result["return"]


def type_keys(stream, text):
    for char in text:
        key = {"\n": "ret", "\b": "backspace"}.get(char, char)
        qmp_command(stream, "send-key", {"keys": [{"type": "qcode", "data": key}],
                                         "hold-time": 30})
        time.sleep(0.06)


def check_screen(path):
    # QMP's PPM screenshot checks actual scanout, not just a firmware log line.
    data = path.read_bytes()
    head = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", data)
    if not head:
        raise RuntimeError("Unexpected VGA screenshot encoding")
    width, height = (int(v) for v in head.groups())
    pixels = data[head.end():]
    if (width < 320 or height < 200 or len(pixels) != width * height * 3
            or pixels[:3] != bytes.fromhex("101b29") or bytes.fromhex("e0edff") not in pixels):
        raise RuntimeError("Screenshot doesn't contain the diagnostic console palette")
    return width, height


BOOT_PATHS = {
    "uefi": ("UEFI: ExitBootServices complete", "GOP"),
    "bios": ("BIOS: long mode handoff complete", "VBE"),
}


def expect_boot(serial, process, firmware, *, after=0):
    """Require the same full handoff and kernel checks on cold boot and reset."""
    handoff, display = BOOT_PATHS[firmware]
    offset, _ = expect(serial, process, r"Meridian OS \| x86-64", after=after, timeout=60)
    offset, _ = expect(serial, process, handoff, after=offset)
    offset, size = expect(serial, process, rf"{display} ([1-9]\d*)x([1-9]\d*) pitch=[1-9]\d*",
                          after=offset)
    offset, (base,) = expect(serial, process, r"Image base=(0x[0-9a-f]+)\n", after=offset)
    for pattern in (
        rf"{firmware.upper()} memory map entries=[1-9]\d*", "MM: self-test passed",
        r"MEM total_pages=[1-9]\d* free_pages=[1-9]\d* cr3=0x0*[1-9a-f][0-9a-f]*",
        "PS/2 keyboard ready", r"PCI functions=[1-9]\d*", "OS> ",
    ):
        offset, _ = expect(serial, process, pattern, after=offset)
    return offset, tuple(map(int, size)), int(base, 16)


def smoke(cmd, build, accelerator, launch_message, firmware):
    prefix = "qemu-bios" if firmware == "bios" else "qemu"
    serial = build / f"{prefix}-serial.log"
    stderr = build / f"{prefix}-stderr.log"
    screen = build / f"{prefix}-screen.ppm"
    launch_log = build / f"{prefix}-launch.log"
    launch_log.write_text(launch_message + "\n")
    serial.write_text("")
    screen.unlink(missing_ok=True)
    cmd = cmd + [
        "-display", "none", "-serial", f"file:{serial}",
        "-qmp", "stdio",
    ]
    with stderr.open("wb") as err, subprocess.Popen(
            cmd, stderr=err, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        try:
            stream = QMP(process)
            if "QMP" not in stream.read():
                raise RuntimeError("Missing QMP greeting")
            qmp_command(stream, "qmp_capabilities")
            actual = "kvm" if qmp_command(stream, "query-kvm")["enabled"] else "tcg"
            if actual != accelerator:
                raise RuntimeError(f"QEMU accelerator mismatch: selected {accelerator}, actual {actual}")
            verified = f"QEMU accelerator (verified): {actual}"
            print(verified, flush=True)
            launch_log.write_text(f"{launch_message}\n{verified}\n")
            offset, boot_size, _ = expect_boot(serial, process, firmware)
            for keys, output in (("meq\bm\n", r"MEM total_pages=[1-9]\d*"),
                                 ("pci\n", r"[0-9a-f]{2}:[0-9a-f]{2}\.[0-7] [0-9a-f]{4}:[0-9a-f]{4} class=")):
                type_keys(stream, keys)
                offset, _ = expect(serial, process, output, after=offset)
                offset, _ = expect(serial, process, "OS> ", after=offset)
            qmp_command(stream, "screendump", {"filename": str(screen)})
            width, height = check_screen(screen)
            if (width, height) != boot_size:
                raise RuntimeError("Framebuffer dimensions do not match QEMU scanout")
            tick_values = []
            for _ in range(2):
                type_keys(stream, "ticks\n")
                offset, groups = expect(serial, process, r"TICKS ([1-9]\d*)\n", after=offset)
                tick_values.append(int(groups[0]))
            if tick_values[1] <= tick_values[0]:
                raise RuntimeError("PIT interrupt counter is not advancing")
            qmp_command(stream, "system_reset")
            offset, _, load_address = expect_boot(serial, process, firmware, after=offset)
            type_keys(stream, "fault\n")
            offset, (rip,) = expect(serial, process,
                                    r"EXCEPTION vector=0x0*6 error=0x0+ rip=(0x[0-9a-f]+)\s", after=offset)
            expect(serial, process, "PANIC:", after=offset)
            symbols = (build / "kernel.map").read_text()
            base = re.search(r"Preferred load address is\s+([0-9A-Fa-f]+)", symbols)
            symbol = re.search(r"\bos_test_exception\s+([0-9A-Fa-f]+)", symbols)
            if not base or not symbol or int(rip, 16) - load_address != (
                    int(symbol[1], 16) - int(base[1], 16)):
                raise RuntimeError("Guest exception address does not resolve to os_test_exception")
            display = BOOT_PATHS[firmware][1]
            print(f"PASS: {firmware.upper()}/cold boot/reset, {width}x{height} {display} console, "
                  "page/heap checks, PCI, PS/2 key input, PIT interrupts, and #UD panic")
        except Exception:
            print(serial.read_text(errors="replace")[-8000:])
            print(stderr.read_text(errors="replace")[-4000:])
            raise
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build", default="build", type=Path)
    parser.add_argument("--firmware", choices=BOOT_PATHS, default="uefi")
    parser.add_argument("mode", choices=("run", "debug", "smoke"))
    args = parser.parse_args(argv)
    build = args.build.resolve()
    with tempfile.TemporaryDirectory(prefix="os-qemu-") as tmp:
        accelerator, reason = choose_accelerator()
        cmd = arguments(build, Path(tmp), accelerator, args.firmware)
        launch_message = f"QEMU firmware: {args.firmware.upper()}\nQEMU accelerator: {accelerator} ({reason})"
        print(launch_message, flush=True)
        if args.mode == "smoke":
            smoke(cmd, build, accelerator, launch_message, args.firmware)
        else:
            cmd += ["-serial", "stdio"]
            if args.mode == "debug":
                gdb = build / ("gdb-bios.sock" if args.firmware == "bios" else "gdb.sock")
                if gdb.exists():
                    raise SystemExit(f"Debugger socket already exists: {gdb}")
                cmd.extend(("-gdb", f"unix:{gdb},server=on,wait=off", "-S"))
                print(f"Start GDB and run: target remote {gdb}", flush=True)
                try:
                    subprocess.run(cmd, check=True)
                finally:
                    gdb.unlink(missing_ok=True)
                return
            subprocess.run(cmd, check=True)


if __name__ == "__main__":
    main()
