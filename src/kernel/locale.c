#include <os/locale.h>
#include <stdbool.h>
#include <stddef.h>
#ifndef OS_SHELL_HOST_TEST
#include <os/virtio_blk.h>
#endif

/* These values are also the on-disk values. Zero denotes no valid record. */
enum { EN = 1, CN = 2, TW = 3 };
static unsigned current = EN;
static const char *const codes[] = {"", "en", "zh-CN", "zh-TW"};

static const struct message {
    const char *english, *simplified, *traditional;
} messages[] = {
    {"help - commands\n", "help - 命令列表\n", "help - 指令清單\n"},
    {"System: version clear uptime date uname whoami hostname env history\n",
     "系统: version clear uptime date uname whoami hostname env history\n",
     "系統: version clear uptime date uname whoami hostname env history\n"},
    {"Resources: ps free mem pci ticks threads sched disk\n",
     "资源: ps free mem pci ticks threads sched disk\n",
     "資源: ps free mem pci ticks threads sched disk\n"},
    {"Files: ls cd pwd cat write mkdir rm cp mv touch edit df\n",
     "文件: ls cd pwd cat write mkdir rm cp mv touch edit df\n",
     "檔案: ls cd pwd cat write mkdir rm cp mv touch edit df\n"},
    {"Power: reboot shutdown fault\n",
     "电源: reboot shutdown fault\n", "電源: reboot shutdown fault\n"},
    {"Language: lang [en|zh-CN|zh-TW]\n",
     "语言: lang [en|zh-CN|zh-TW]\n", "語言: lang [en|zh-CN|zh-TW]\n"},
    {"Install: install [vd0 uefi|legacy] (Live media)\n",
     "安装: install [vd0 uefi|legacy] (Live media)\n",
     "安裝: install [vd0 uefi|legacy] (Live media)\n"},
    {"Files: FAT32 DATA (persistent).\n",
     "文件: FAT32 DATA（重启保留）。\n", "檔案: FAT32 DATA（重啟保留）。\n"},
    {"Files: RAMFS (lost on reboot).\n",
     "文件: RAMFS（重启丢失）。\n", "檔案: RAMFS（重啟遺失）。\n"},
    {"Terminal: tty echo raw\n", "终端: tty echo raw\n", "終端: tty echo raw\n"},
    {"Ctrl+C - cancel input    Ctrl+U - erase line\n",
     "Ctrl+C - 取消输入    Ctrl+U - 清空当前行\n",
     "Ctrl+C - 取消輸入    Ctrl+U - 清除目前行\n"},
    {"\nSwitch: Alt+F1/F2 or serial Ctrl+] then 1/2.\nType help for commands.\n",
     "\n切换终端: Alt+F1/F2 或串口 Ctrl+] 后按 1/2。\n输入 help 查看命令。\n",
     "\n切換終端: Alt+F1/F2 或序列埠 Ctrl+] 後按 1/2。\n輸入 help 查看指令。\n"},
    {"Meridian OS development (TTY ABI v1)\n", "Meridian OS 开发版 (TTY ABI v1)\n", "Meridian OS 開發版 (TTY ABI v1)\n"},
    {"RTC clock unavailable.\n", "实时时钟不可用。\n", "即時時鐘無法使用。\n"},
    {"Unknown command. Type help.\n", "未知命令。请输入 help。\n", "未知指令。請輸入 help。\n"},
    {"Invalid command input.\n", "命令输入无效。\n", "指令輸入無效。\n"},
    {"Input too long. Line discarded.\n", "输入过长，已丢弃整行。\n", "輸入過長，已捨棄整行。\n"},
    {"Interrupted\n", "已中断\n", "已中斷\n"},
    {"Power operation unavailable on this machine.\n",
     "此设备不支持该电源操作。\n", "此裝置不支援這項電源操作。\n"},
    {"Rebooting...\n", "正在重新启动...\n", "正在重新啟動...\n"},
    {"Shutting down...\n", "正在关机...\n", "正在關機...\n"},
    {"Usage: lang [en|zh-CN|zh-TW]\n", "用法: lang [en|zh-CN|zh-TW]\n", "用法: lang [en|zh-CN|zh-TW]\n"},
    {"Usage: install vd0 uefi|legacy\n", "用法: install vd0 uefi|legacy\n", "用法: install vd0 uefi|legacy\n"},
    {"Available target: vd0 (marked 64/128 MiB disposable virtio disk)\n",
     "可用目标: vd0 (64/128 MiB 可覆盖的 virtio 测试盘)\n",
     "可用目標: vd0 (64/128 MiB 可覆寫的 virtio 測試磁碟)\n"},
    {"No eligible install target. Boot live media and attach a marked disposable disk.\n",
     "没有可用的安装目标。请从 Live 介质启动并接入有指定标记的测试盘。\n",
     "找不到可用的安裝目標。請從 Live 媒體啟動並接上有指定標記的測試磁碟。\n"},
    {"All data on vd0 will be erased. Type ERASE vd0 to continue or Ctrl+C to cancel.\n",
     "将清除 vd0 上的全部数据！输入 ERASE vd0 继续，或按 Ctrl+C 取消。\n",
     "將清除 vd0 上的所有資料！輸入 ERASE vd0 繼續，或按 Ctrl+C 取消。\n"},
    {"Installation cancelled.\n", "已取消安装。\n", "已取消安裝。\n"},
    {"Installation failed. Do not boot the target.\n", "安装失败。请勿从目标盘启动。\n", "安裝失敗。請勿從目標磁碟啟動。\n"},
    {"Installation complete. Remove the live media before booting the target.\n",
     "安装完成。请先移除 Live 介质，再从目标盘启动。\n", "安裝完成。請先移除 Live 媒體，再從目標磁碟啟動。\n"},
    {"Install progress: ", "安装进度: ", "安裝進度: "},
    {"History (this terminal):\n", "历史命令 (本终端):\n", "歷史指令 (本終端):\n"},
    {"ECHO on\n", "已开启回显\n", "已開啟回顯\n"},
    {"ECHO off\nType echo on to restore input echo.\n",
     "已关闭回显\n输入 echo on 恢复回显。\n", "已關閉回顯\n輸入 echo on 恢復回顯。\n"},
    {"RAW ready: type one byte\n", "原始模式: 请输入一个字节\n", "原始模式: 請輸入一個位元組\n"},
    {"TTY busy: settings unchanged.\n", "终端忙，设置未更改。\n", "終端忙碌，設定未變更。\n"},
};

static bool equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

void os_locale_init_v1(void) {
    current = EN;
#ifndef OS_SHELL_HOST_TEST
    unsigned saved = os_language_load_v1();
    if (saved >= EN && saved <= TW) current = saved;
#endif
}

void os_locale_reset_v1(void) { current = EN; }

unsigned os_locale_id_v1(void) { return current; }
const char *os_locale_name_v1(void) { return codes[current]; }

const char *os_tr_v1(const char *english) {
    if (current == EN) return english;
    for (size_t i = 0; i < sizeof messages / sizeof messages[0]; ++i) {
        const struct message *m = &messages[i];
        if (equal(english, m->english))
            return current == CN ? m->simplified : m->traditional;
    }
    return english; /* Machine diagnostics and unknown keys stay readable. */
}

const char *os_locale_command_v1(const char *arg) {
    static const char *const status[] = {
        "", "Language: en (English). Options: en, zh-CN, zh-TW.\n",
        "当前语言: zh-CN (简体中文)。可选: en, zh-CN, zh-TW。\n",
        "目前語言: zh-TW (繁體中文)。可選: en, zh-CN, zh-TW。\n",
    };
    static const char *const saved[] = {
        "", "Language: en (English), saved.\n",
        "已保存语言: zh-CN (简体中文)。\n", "已儲存語言: zh-TW (繁體中文)。\n",
    };
    static const char *const temporary[] = {
        "", "Language: en (English). Not saved; check the settings disk.\n",
        "已切换至 zh-CN (简体中文)，未能保存。请检查设置盘。\n",
        "已切換至 zh-TW (繁體中文)，無法儲存。請檢查設定磁碟。\n",
    };
    if (!*arg) return status[current];
    unsigned requested = EN;
    while (requested <= TW && !equal(arg, codes[requested])) ++requested;
    if (requested > TW) return os_tr_v1("Usage: lang [en|zh-CN|zh-TW]\n");
    current = requested;
    bool persisted = false;
#ifndef OS_SHELL_HOST_TEST
    persisted = os_language_save_v1(current);
#endif
    return persisted ? saved[current] : temporary[current];
}
