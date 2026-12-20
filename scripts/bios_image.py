#!/usr/bin/env python3
"""包入与 UEFI 相同的 PE；NASM 仅需要经校验的复制表和入口地址。"""

import argparse
from dataclasses import dataclass
from pathlib import Path
import struct

SECTOR = 512
STAGE2_SECTORS = 32
KERNEL_LBA = 1 + STAGE2_SECTORS
STAGING = 0x10000
RAW_LIMIT = 0x70000           # 暂存止于 0x80000，避开常用 EBDA/VGA 区域
IMAGE_BASE = 0x200000
IMAGE_CAP = 32 * 1024 * 1024
BIOS_EXPORT = b"os_bios_entry\0"


def sectors(length):
    return (length + SECTOR - 1) // SECTOR


@dataclass(frozen=True)
class Section:
    rva: int
    span: int
    raw: int
    size: int
    flags: int


def describe(pe):
    """校验 PE32+ 后返回实际映像大小、BIOS 入口 RVA 和非空节复制范围。"""
    def read(fmt, offset):
        if offset < 0 or offset + struct.calcsize(fmt) > len(pe):
            raise ValueError("truncated PE header")
        return struct.unpack_from(fmt, pe, offset)

    if not pe.startswith(b"MZ") or not 0 < len(pe) <= RAW_LIMIT:
        raise ValueError("PE does not fit the conventional-memory staging window")
    (nt,) = read("<I", 0x3C)
    if pe[nt:nt + 4] != b"PE\0\0":
        raise ValueError("missing PE signature")
    machine, nsec, _, _, _, optsize, _ = read("<HHIIIHH", nt + 4)
    opt = nt + 24
    sec_base = opt + optsize
    if (machine != 0x8664 or not 1 <= nsec <= 96 or optsize < 120
            or read("<H", opt)[0] != 0x20B or read("<H", opt + 68)[0] != 10):
        raise ValueError("expected a PE32+ x86-64 EFI application")
    (base,) = read("<Q", opt + 24)
    image_size, headers_size = read("<II", opt + 56)
    if (base != IMAGE_BASE or not 0 < image_size <= IMAGE_CAP
            or not sec_base + nsec * 40 <= headers_size <= min(len(pe), image_size)):
        raise ValueError("invalid fixed-base PE image dimensions")
    result = []
    for i in range(nsec):
        start = sec_base + i * 40
        virtual, rva, size, raw = read("<IIII", start + 8)
        (flags,) = read("<I", start + 36)
        span = max(virtual, size)
        if not span:
            continue
        if not headers_size <= rva < rva + span <= image_size:
            raise ValueError("section lies outside the loaded image")
        if size and not headers_size <= raw < raw + size <= len(pe):
            raise ValueError("section lies outside the PE file")
        if any(rva < s.rva + s.span and s.rva < rva + span for s in result):
            raise ValueError("overlapping PE sections")
        result.append(Section(rva, span, raw, size, flags))

    def at(rva, size):
        for s in result:
            delta = rva - s.rva
            if 0 <= delta and size <= s.size - delta:
                return s.raw + delta
        raise ValueError("PE directory points outside backed sections")

    export, export_size = read("<II", opt + 112)
    if read("<I", opt + 108)[0] < 1 or export_size < 40:
        raise ValueError("PE BIOS entry export missing")
    directory = at(export, export_size)
    functions_count, names_count, functions, names, ordinals = read("<IIIII", directory + 20)
    funcs, strs, ords = (at(functions, 4 * functions_count),
                         at(names, 4 * names_count), at(ordinals, 2 * names_count))
    for i in range(names_count):
        (name,) = read("<I", strs + 4 * i)
        name_start = at(name, 1)
        if not pe.startswith(BIOS_EXPORT, name_start):
            continue
        at(name, len(BIOS_EXPORT))  # 整个导出名（含终止符）须位于同一原始节。
        (ordinal,) = read("<H", ords + 2 * i)
        if ordinal >= functions_count:
            raise ValueError("invalid PE export ordinal")
        (entry,) = read("<I", funcs + 4 * ordinal)
        if (export <= entry < export + export_size
                or not any(s.flags & 0x20000000 and s.rva <= entry < s.rva + s.size
                           for s in result)):
            raise ValueError("BIOS export is not backed executable code")
        # 保留 PE 头与各个节；像正常 PE 加载一样，未初始化区域由引导器置零。
        return image_size, entry, [(0, 0, headers_size)] + [
            (s.rva, s.raw, s.size) for s in result if s.size]
    raise ValueError("os_bios_entry was not exported")


def layout(pe):
    image_size, entry, copies = describe(pe)
    lines = [
        "; 由 scripts/bios_image.py 生成，不手工编辑。",
        f"%define KERNEL_SECTORS {sectors(len(pe))}",
        f"%define KERNEL_LBA {KERNEL_LBA}",
        f"%define KERNEL_IMAGE_BASE {IMAGE_BASE:#x}",
        f"%define KERNEL_IMAGE_SIZE {image_size:#x}",
        f"%define KERNEL_ENTRY {IMAGE_BASE + entry:#x}",
        "%macro COPY_KERNEL_SECTIONS 0",
    ]
    for rva, raw, length in copies:
        lines.extend([f"    mov esi, {STAGING + raw:#x}",
                      f"    mov edi, {IMAGE_BASE + rva:#x}",
                      f"    mov ecx, {length}", "    rep movsb"])
    return "\n".join(lines + ["%endmacro", ""])


def image(pe, mbr, stage2):
    describe(pe)
    if len(mbr) != SECTOR or mbr[-2:] != b"\x55\xaa":
        raise ValueError("MBR must be 512 bytes with a boot signature")
    if not 0 < len(stage2) <= STAGE2_SECTORS * SECTOR:
        raise ValueError("stage 2 does not fit its reserved sectors")
    # 这是裸启动镜像，暂不包含文件系统或可挂载的 MBR 分区。
    disk = mbr + stage2.ljust(STAGE2_SECTORS * SECTOR, b"\0")
    disk += pe.ljust(sectors(len(pe)) * SECTOR, b"\0")
    return disk.ljust(max(len(disk), 1024 * 1024), b"\0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    inc = commands.add_parser("layout")
    inc.add_argument("pe", type=Path)
    inc.add_argument("output", type=Path)
    raw = commands.add_parser("image")
    for name in ("pe", "mbr", "stage2", "output"):
        raw.add_argument(name, type=Path)
    args = parser.parse_args()
    try:
        pe = args.pe.read_bytes()
        if args.action == "layout":
            args.output.write_text(layout(pe), encoding="utf-8")
        else:
            args.output.write_bytes(image(pe, args.mbr.read_bytes(), args.stage2.read_bytes()))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
