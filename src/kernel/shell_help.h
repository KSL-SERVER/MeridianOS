#ifndef OS_SHELL_HELP_H
#define OS_SHELL_HELP_H

/* Private Shell resource table. Keep the command spelling in one place for
 * both the grouped index and help <command>. No dispatch callbacks here:
 * help must never invoke an operation, even for install, upgrade, disk or fault. */
enum help_group { H_OVERVIEW, H_SYSTEM, H_RESOURCES, H_POWER, H_FILES,
                  H_LANGUAGE, H_INSTALL, H_TERMINAL };

#if OS_SHELL_LOCALE
struct help_text { const char *en, *cn, *tw; };
#define TR(en, cn, tw) { en, cn, tw }
#else
struct help_text { const char *en; };
#define TR(en, cn, tw) { en }
#endif

struct help_topic {
    const char *name;
    enum help_group group;
    struct help_text syntax, arguments, description;
};

static const struct help_text usage_label = TR("Usage: ", "用法: ", "用法: ");
static const struct help_text arguments_label = TR("Arguments: ", "参数: ", "參數: ");
static const struct help_text description_label = TR("Description: ", "说明: ", "說明: ");
static const struct help_text unavailable = TR("Not available in this session.",
                                               "当前会话不可用。", "目前工作階段無法使用。");
static const struct help_text suggestion_label = TR("Did you mean: help ", "您是否要输入: help ", "您是否要輸入: help ");

#define NO_ARGS TR("", "", ""), TR("none", "无", "無")
static const struct help_topic topics[] = {
    {"help", H_OVERVIEW, TR("[command]", "[命令]", "[指令]"),
     TR("Optional command name, e.g. mkdir.", "可选命令名，例如 mkdir。", "可選指令名稱，例如 mkdir。"),
     TR("List available commands or show one command's help.",
        "列出可用命令或查看指定命令的帮助。", "列出可用指令或查看指定指令的說明。")},
#if OS_SHELL_TOOLS
    {"version", H_SYSTEM, NO_ARGS,
     TR("Show the image version and TTY ABI.", "显示镜像版本和 TTY ABI。", "顯示映像版本與 TTY ABI。")},
    {"clear", H_SYSTEM, NO_ARGS,
     TR("Clear this terminal's screen without erasing its history.",
        "清空当前终端的屏幕，保留命令历史。", "清除目前終端的畫面，保留指令歷史。")},
    {"uptime", H_SYSTEM, NO_ARGS,
     TR("Show time since boot as hours:minutes:seconds.",
        "显示开机时长（时:分:秒）。", "顯示開機時間長度（時:分:秒）。")},
#if OS_IPC_CLOCK_QUERY && !defined(OS_SHELL_HOST_TEST)
    {"ipc-clock", H_SYSTEM, TR("begin|status|cancel", "begin|status|cancel", "begin|status|cancel"),
     TR("Start, take, or cancel one query from this VT.", "仅由本终端发起、收取或取消一次查询。", "僅由本終端發起、收取或取消一次查詢。"),
     TR("Read a monotonic sample via a kernel worker's IPC reply.",
        "经内核工作线程的 IPC 回复读取单调时间。", "經核心工作執行緒的 IPC 回覆讀取單調時間。")},
#endif
#if OS_TIME_ZONES
#define DATE_SYNTAX "[rtc | local +/-HH:MM 12h|24h | zone [NAME 12h|24h]]"
#define DATE_NAMES "\nNAME: Etc/UTC Asia/Shanghai Asia/Taipei Asia/Tokyo Asia/Kolkata Asia/Kathmandu\n" \
                   "Europe/London Europe/Berlin Europe/Paris America/New_York America/Los_Angeles\n" \
                   "Australia/Sydney Australia/Lord_Howe"
    {"date", H_SYSTEM, TR(DATE_SYNTAX DATE_NAMES, DATE_SYNTAX DATE_NAMES, DATE_SYNTAX DATE_NAMES),
     TR("rtc: hardware clock. local: -14:00 to +14:00. zone: UTC 2000-2099.",
        "rtc: 硬件时钟。local: -14:00 到 +14:00。zone: UTC 2000-2099。",
        "rtc: 硬體時鐘。local: -14:00 到 +14:00。zone: UTC 2000-2099。"),
     TR("date zone: this VT's TZ, HOUR_CYCLE (12h|24h), DATE_ORDER (ymd|mdy|dmy).",
        "date zone: 使用本终端的 TZ、HOUR_CYCLE (12h|24h)、DATE_ORDER (ymd|mdy|dmy)。",
        "date zone: 使用本終端的 TZ、HOUR_CYCLE (12h|24h)、DATE_ORDER (ymd|mdy|dmy)。")},
#undef DATE_NAMES
#undef DATE_SYNTAX
#elif OS_CIVIL_TIME
    {"date", H_SYSTEM, TR("[rtc | local +/-HH:MM 12h|24h]", "[rtc | local +/-HH:MM 12h|24h]",
                          "[rtc | local +/-HH:MM 12h|24h]"),
     TR("rtc: read the hardware clock. local: set a display offset from -14:00 to +14:00.",
        "rtc: 读取硬件时钟。local: 指定与 UTC 的偏移（-14:00 到 +14:00）。",
        "rtc: 讀取硬體時鐘。local: 指定與 UTC 的偏移（-14:00 到 +14:00）。"),
     TR("Show the system clock or a one-off local display. No settings are saved.",
        "显示系统时间，或仅本次转换本地时间。不保存设置。",
        "顯示系統時間，或僅本次轉換本地時間。不儲存設定。")},
#else
    {"date", H_SYSTEM, TR("[rtc]", "[rtc]", "[rtc]"),
     TR("rtc: read the hardware clock.", "rtc: 读取硬件时钟。", "rtc: 讀取硬體時鐘。"),
     TR("Show the system clock without time zone conversion.",
        "显示系统时钟，不转换时区。", "顯示系統時鐘，不轉換時區。")},
#endif
    {"uname", H_SYSTEM, NO_ARGS,
     TR("Show the system name and architecture.", "显示系统名称和架构。", "顯示系統名稱與架構。")},
    {"whoami", H_SYSTEM, NO_ARGS,
     TR("Show the fixed shell identity, not a login account.",
        "显示固定的 Shell 身份，不代表登录账号。", "顯示固定的 Shell 身分，不代表登入帳號。")},
    {"hostname", H_SYSTEM, NO_ARGS,
     TR("Show the system host name (read-only).",
        "显示当前系统主机名（只读）。", "顯示目前系統主機名稱（唯讀）。")},
    {"env", H_SYSTEM, TR("[NAME[=value] | -u NAME]", "[NAME[=内容] | -u NAME]", "[NAME[=內容] | -u NAME]"),
     TR("Show or change this terminal's variables.", "显示或设置当前终端的设置项。", "顯示或設定目前終端變量。"),
     TR("List variables, show NAME, set NAME=value or remove with -u NAME.\n"
        "HOSTNAME, USER, LANG and TTY are read-only. Up to 8 variables; names 16 bytes, values 64 bytes.",
        "列出设置项，查看 NAME，用 NAME=内容 设置，或用 -u NAME 删除。\n"
        "HOSTNAME、USER、LANG、TTY 只读。最多 8 项，名称 16 字节，内容 64 字节。",
        "列出變量，查看 NAME，用 NAME=內容 設定，或用 -u NAME 刪除。\n"
        "HOSTNAME、USER、LANG、TTY 唯讀。最多 8 個變量，名稱 16 位元組，內容 64 位元組。")},
    {"history", H_SYSTEM, NO_ARGS,
     TR("List up to 32 recent commands on this terminal.\n"
        "Up/Down browse; Down past the newest restores the pending line and cursor.",
        "列出当前终端最近的 32 条命令。\n"
        "用 Up/Down 查看；在最新一条再按 Down 可恢复原输入和输入位置。",
        "列出目前終端最近的 32 筆指令。\n"
        "用 Up/Down 查看；在最新一筆再按 Down 可恢復原輸入與輸入位置。")},
    {"ps", H_RESOURCES, NO_ARGS,
     TR("List kernel threads and their states, like threads.",
        "列出内核线程及其状态，与 threads 相同。", "列出核心執行緒及狀態，與 threads 相同。")},
#if OS_TIME_ZONES
    {"free", H_RESOURCES, TR("[local]", "[local]", "[local]"),
     TR("local: use this VT's NUMBER_GROUP (none|comma|dot).",
        "local: 使用本终端的 NUMBER_GROUP (none|comma|dot)。",
        "local: 使用本終端的 NUMBER_GROUP (none|comma|dot)。"),
#else
    {"free", H_RESOURCES, NO_ARGS,
#endif
     TR("Show total, used and free physical memory in KiB.",
        "显示物理内存的总量、已用量和可用量（KiB）。", "顯示實體記憶體總量、已用量與可用量（KiB）。")},
    {"mem", H_RESOURCES, NO_ARGS,
     TR("Show page counts and the page table root address.",
        "显示内存页数和页表根地址。", "顯示記憶體頁數與頁表根位址。")},
    {"pci", H_RESOURCES, TR("[caps|ext|tree|iommu]", "[caps|ext|tree|iommu]", "[caps|ext|tree|iommu]"),
#if OS_AHCI_STATE_DIAG && OS_VIRTIO_STATE_DIAG
     TR("caps: capability IDs, offsets and MSI/MSI-X limits. ext: PCIe extended IDs, offsets and versions.\n"
        "tree: boot parents, bound I/O windows and tracked Virtio-blk/AHCI state. iommu: boot DMA status.",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 显示开机时的上级设备和保留的 I/O 地址和记录的 Virtio-blk/AHCI 状态。 iommu: 显示开机时的 DMA 状态。",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 顯示開機時的上級裝置和保留的 I/O 位址和記錄的 Virtio-blk/AHCI 狀態。 iommu: 顯示開機時的 DMA 狀態。"),
#elif OS_AHCI_STATE_DIAG
     TR("caps: capability IDs, offsets and MSI/MSI-X limits. ext: PCIe extended IDs, offsets and versions.\n"
        "tree: boot parents, bound I/O windows and tracked AHCI state. iommu: boot DMA status.",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 显示开机时的上级设备和保留的 I/O 地址和记录的 AHCI 状态。 iommu: 显示开机时的 DMA 状态。",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 顯示開機時的上級裝置和保留的 I/O 位址和記錄的 AHCI 狀態。 iommu: 顯示開機時的 DMA 狀態。"),
#elif OS_VIRTIO_STATE_DIAG
     TR("caps: capability IDs, offsets and MSI/MSI-X limits. ext: PCIe extended IDs, offsets and versions.\n"
        "tree: boot parents, bound I/O windows and tracked Virtio-blk state. iommu: boot DMA status.",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 显示开机时的上级设备和保留的 I/O 地址和记录的 Virtio-blk 状态。 iommu: 显示开机时的 DMA 状态。",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 顯示開機時的上級裝置和保留的 I/O 位址和記錄的 Virtio-blk 狀態。 iommu: 顯示開機時的 DMA 狀態。"),
#else
     TR("caps: capability IDs, offsets and MSI/MSI-X limits. ext: PCIe extended IDs, offsets and versions.\n"
        "tree: boot parents and bound I/O windows. iommu: boot DMA status.",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 显示开机时的上级设备和保留的 I/O 地址。 iommu: 显示开机时的 DMA 状态。",
        "caps: 列出 Cap ID@位置 和 MSI/MSI-X 上限。ext: PCIe ID@位置 和版本。\n"
        "tree: 顯示開機時的上級裝置和保留的 I/O 位址。 iommu: 顯示開機時的 DMA 狀態。"),
#endif
     TR("List PCI functions with device, vendor and class IDs.",
        "列出 PCI 设备的功能、厂商和类别编号。", "列出 PCI 裝置的功能、廠商與類別編號。")},
#if OS_EDU_MSI && !defined(OS_SHELL_HOST_TEST)
    {"edu", H_RESOURCES, TR("irq", "irq", "irq"),
     TR("irq: raise one MSI.", "irq: 触发一次 MSI。", "irq: 觸發一次 MSI。"),
     TR("Check delivery from QEMU EDU at 00:05.0 and restore its PCI settings.",
        "测试 00:05.0 上的 QEMU EDU 中断，完成后恢复 PCI 设置。",
        "測試 00:05.0 上的 QEMU EDU 中斷，完成後復原 PCI 設定。")},
#endif
#if OS_RP_MSIX && !defined(OS_SHELL_HOST_TEST)
    {"rp", H_RESOURCES, TR("irq", "irq", "irq"),
     TR("irq: exercise one masked MSI-X.", "irq: 测试一次屏蔽期间的 MSI-X。", "irq: 測試一次遮罩期間的 MSI-X。"),
     TR("Check pending and delivery on the dedicated empty QEMU root port at 00:06.0.",
        "核对 QEMU 专用空根端口 00:06.0 的待决位和中断投递。",
        "核對 QEMU 專用空根連接埠 00:06.0 的待決位和中斷投遞。")},
#endif
    {"rng", H_RESOURCES, NO_ARGS,
     TR("Show RNG status only. No random bytes are printed.",
        "显示 RNG 状态，不输出数据。", "顯示 RNG 狀態，不輸出資料。")},
    {"ticks", H_RESOURCES, NO_ARGS,
     TR("Show PIT ticks since boot.", "显示开机以来的 PIT 计时次数。", "顯示開機以來的 PIT 計時次數。")},
    {"threads", H_RESOURCES, NO_ARGS,
     TR("Show kernel thread states, dispatch counts and reclamation.",
        "显示内核线程状态、调度次数和回收情况。", "顯示核心執行緒狀態、排程次數與回收情形。")},
    {"sched", H_RESOURCES, NO_ARGS,
     TR("Run the cooperative scheduling and thread cleanup test.",
        "测试协作调度和线程回收。", "測試協作排程與執行緒回收。")},
#if OS_EXT4_PROBE
    {"disk", H_RESOURCES, TR("[partuuid [GUID] | ext4 GUID]", "[partuuid [GUID] | ext4 GUID]",
                            "[partuuid [GUID] | ext4 GUID]"),
     TR("partuuid: list or find GPT partition IDs without mounting or writing.\n"
        "ext4: read root UID/GID and mode by PARTUUID. No mount or writes.",
        "partuuid: 只读列出或查找 GPT 分区 ID，不挂载。\n"
        "ext4: 按分区 ID 只读查看根目录 UID/GID 和 mode，不挂载。",
        "partuuid: 只讀列出或查找 GPT 分割區 ID，不掛載。\n"
        "ext4: 按分割區 ID 只讀查看根目錄 UID/GID 和 mode，不掛載。"),
#else
    {"disk", H_RESOURCES, TR("[partuuid [GUID]]", "[partuuid [GUID]]", "[partuuid [GUID]]"),
     TR("partuuid: list or find GPT partition IDs without mounting or writing.",
        "partuuid: 只读列出或查找 GPT 分区 ID，不挂载。",
        "partuuid: 只讀列出或查找 GPT 分割區 ID，不掛載。"),
#endif
     TR("Manage SATA and Virtio partitions. Up/Down: move, Enter: select, Esc: back.\n"
        "Create, format, mount, unmount or delete. Format and delete need two confirmations.",
        "管理 SATA 和 Virtio 分区。Up/Down 选择，Enter 确认，Esc 返回。\n"
        "可创建、格式化、挂载、卸载或删除。格式化和删除需两次确认。",
        "管理 SATA 和 Virtio 分割區。Up/Down 選取，Enter 確認，Esc 返回。\n"
        "可建立、格式化、掛載、卸載或刪除。格式化和刪除需兩次確認。")},
    {"reboot", H_POWER, NO_ARGS,
     TR("Restart immediately. RAMFS data will be lost.",
        "立即重启，RAMFS 数据将丢失。", "立即重新啟動，RAMFS 資料將遺失。")},
    {"shutdown", H_POWER, NO_ARGS,
     TR("Power off immediately. RAMFS data will be lost.",
        "立即关闭，RAMFS 数据将丢失。", "立即關閉，RAMFS 資料將遺失。")},
    {"fault", H_POWER, NO_ARGS,
     TR("Warning: trigger a test exception and halt the system.",
        "警告: 触发测试异常，系统将停止运行。", "警告: 觸發測試例外，系統將停止運作。")},
#endif
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    {"ls", H_FILES, TR("[path]", "[路径]", "[路徑]"),
     TR("File or directory; defaults to the current directory.",
        "文件或目录，默认使用当前目录。", "檔案或目錄，預設使用目前目錄。"),
     TR("List a file or the contents of a directory.",
        "列出文件名或目录内容。", "列出檔名或目錄內容。")},
    {"cd", H_FILES, TR("[directory]", "[目录]", "[目錄]"),
     TR("Directory; .. goes up, no argument selects /.",
        "目录路径，.. 返回上级，省略时进入 /。", "目錄路徑，.. 回到上層，省略時進入 /。"),
     TR("Change this terminal's working directory.",
        "切换当前终端的工作目录。", "切換目前終端的工作目錄。")},
    {"pwd", H_FILES, NO_ARGS,
     TR("Show the absolute path of the working directory.",
        "显示工作目录的绝对路径。", "顯示工作目錄的絕對路徑。")},
#ifdef OS_LIVE_RESOURCE_READ_V1
    {"cat", H_FILES, TR("<file> | --resource FONT|LANG OFFSET 1..256",
                         "<文件> | --resource FONT|LANG 位置 1..256",
                         "<檔案> | --resource FONT|LANG 位置 1..256"),
     TR("Text file path or Live resource, byte offset from 0 and byte count.",
        "文本文件路径，或 Live 资源、从 0 开始的位置和字节数。",
        "文字檔案路徑，或 Live 資源、從 0 開始的位置和位元組數。"),
     TR("Print text. --resource: read verified Live bytes as hex.",
        "显示文本。--resource: 只读 Live 资源，十六进制输出。",
        "顯示文字。--resource: 只讀 Live 資源，十六進位輸出。")},
#else
    {"cat", H_FILES, TR("<file>", "<文件>", "<檔案>"),
     TR("Path to a text file.", "文本文件路径。", "文字檔案路徑。"),
     TR("Print the file contents.", "显示文件内容。", "顯示檔案內容。")},
#endif
#if OS_RAMFS_WATCH_SHELL && !defined(OS_SHELL_HOST_TEST)
    {"watchfile", H_FILES, TR("/file | off", "/文件 | off", "/檔案 | off"),
     TR("One absolute RAMFS file path per terminal; off cancels.",
        "每个终端一个 RAMFS 文件绝对路径，off 关闭。", "每個終端一個 RAMFS 檔案絕對路徑，off 關閉。"),
#if OS_RAMFS_SHELL_COMMIT
     TR("Next prompt: VFS updates, write, edit :wq, and new files from touch or cp. Not mv or rm.",
        "下次显示命令行时通知 VFS 更新、write、edit :wq 和 touch、cp 新建文件，不支持 mv、rm。",
        "下次顯示指令行時通知 VFS 更新、write、edit :wq 和 touch、cp 新建檔案，不支持 mv、rm。")},
#else
     TR("Report VFS changes (e.g. echo -o) at the next prompt. Not write, mv or rm.",
        "下次显示命令行时通知 VFS 更新（如 echo -o），不支持 write、mv、rm 的通知。",
        "下次顯示指令行時通知 VFS 更新（如 echo -o），不支持 write、mv、rm 的通知。")},
#endif
#endif
    {"write", H_FILES, TR("<file> <text>", "<文件> <文本>", "<檔案> <文字>"),
     TR("File path and one line of nonempty ASCII text.",
        "文件路径和一行非空 ASCII 文本。", "檔案路徑與一行非空 ASCII 文字。"),
     TR("Create or overwrite the file, adding a final newline.",
        "创建或覆盖文件，在末尾加入换行。", "建立或覆寫檔案，在結尾加入換行。")},
    {"mkdir", H_FILES, TR("<directory>", "<目录>", "<目錄>"),
     TR("New directory path; the parent must exist.",
        "新目录的路径，上级目录必须已存在。", "新目錄的路徑，上層目錄必須已存在。"),
     TR("Create a directory. Example: mkdir docs",
        "创建目录。示例: mkdir docs", "建立目錄。範例: mkdir docs")},
    {"rm", H_FILES, TR("[-fIirdRv] [--no-preserve-root] [--] FILE...",
                       "[-fIirdRv] [--no-preserve-root] [--] 文件...",
                       "[-fIirdRv] [--no-preserve-root] [--] 檔案..."),
     TR("GNU-style: -r recursive, -f ignore missing, -i each prompt, -I once, -d empty directories, -v verbose.",
        "GNU 风格：-r 递归，-f 忽略不存在，-i 逐项确认，-I 一次确认，-d 空目录，-v 显示结果。",
        "GNU 風格：-r 遞迴，-f 忽略不存在，-i 逐項確認，-I 一次確認，-d 空目錄，-v 顯示結果。"),
     TR("By default / is protected. -i prompts for recursive entries; -v reports each removal. --no-preserve-root permits clearing / contents; Stage 2 has one mounted volume.",
        "默认保护 /。-i 逐项确认递归删除，-v 逐项输出；--no-preserve-root 允许清空 / 的内容。阶段 2 仅有一个活动卷。",
        "預設保護 /。-i 逐項確認遞迴刪除，-v 逐項輸出；--no-preserve-root 允許清空 / 的內容。階段 2 僅有一個作用中的卷。")},
    {"cp", H_FILES, TR("<file> <destination>", "<文件> <目标>", "<檔案> <目標>"),
     TR("Source file and a new path or existing directory.",
        "源文件和新路径或已有目录。", "來源檔案與新路徑或現有目錄。"),
     TR("Copy one file without overwriting.", "复制文件，不覆盖已有文件。", "複製檔案，不覆寫現有檔案。")},
    {"mv", H_FILES, TR("<source> <destination>", "<源> <目标>", "<來源> <目標>"),
     TR("Source path and a new path or existing directory.",
        "源路径和新路径或已有目录。", "來源路徑與新路徑或現有目錄。"),
     TR("Move or rename without overwrite. FAT32: rename dirs in place only.",
        "移动或改名，不覆盖。FAT32 目录仅能在原位置改名。",
        "移動或改名，不覆寫。FAT32 目錄僅能在原位置改名。")},
    {"touch", H_FILES, TR("<file>", "<文件>", "<檔案>"),
     TR("File path.", "文件路径。", "檔案路徑。"),
     TR("Create an empty file if missing. Does not update timestamps.",
        "文件不存在时创建空文件，不更新时间戳。", "檔案不存在時建立空檔，不更新時間戳記。")},
    {"edit", H_FILES, TR("<file>", "<文件>", "<檔案>"),
     TR("New or existing text file.", "新建或已有的文本文件。", "新建或現有的文字檔案。"),
     TR(":n numbers rows from 1; :r N [text] replaces, :i N [text] inserts before N, :d [N] deletes (last by default).\n"
        "Enter text to append. :p print, :clear erase, :wq save, :q or Ctrl+C cancel. Start with :: to store a colon.",
        ":n 从 1 显示行号；:r N [文本] 改第 N 行，:i N [文本] 在第 N 行前加一行，:d [N] 删除（默认末行）。\n"
        "输入文本追加。:p 查看，:clear 清空，:wq 保存，:q 或 Ctrl+C 取消。输入 :: 可保存 :。",
        ":n 從 1 顯示行號；:r N [文字] 改第 N 行，:i N [文字] 在第 N 行前加一行，:d [N] 刪除（預設末行）。\n"
        "輸入文字追加。:p 查看，:clear 清空，:wq 儲存，:q 或 Ctrl+C 取消。輸入 :: 可儲存 :。")},
    {"df", H_FILES, NO_ARGS,
     TR("Show the current file system, usage and limits.",
        "显示当前文件系统的用量和限制。", "顯示目前檔案系統的用量與限制。")},
#endif
#if OS_SHELL_LOCALE
#if OS_CONFIG_LANGUAGE
    {"lang", H_LANGUAGE, TR("[en|zh-CN|zh-TW|system]", "[en|zh-CN|zh-TW|system]", "[en|zh-CN|zh-TW|system]"),
     TR("Omit to query. A language code saves if a settings disk is present.",
        "省略时查看当前语言。有可用的设置盘时保存指定语言。",
        "省略時查看目前語言。有可用的設定磁碟時儲存指定語言。"),
     TR("system: apply the configured language to both VTs without saving.",
        "system: 切换所有终端到系统设置的语言，不保存。",
        "system: 切換所有終端到系統設定的語言，不儲存。")},
#else
    {"lang", H_LANGUAGE, TR("[en|zh-CN|zh-TW]", "[en|zh-CN|zh-TW]", "[en|zh-CN|zh-TW]"),
     TR("English, Simplified Chinese or Traditional Chinese; omit to query.",
        "英文、简体中文或繁体中文，省略时查看当前语言。",
        "英文、簡體中文或繁體中文，省略時查看目前語言。"),
     TR("Set all terminals' language. Save if a settings disk is present.",
        "切换所有终端的语言。有可用的设置盘时保存。", "切換所有終端的語言。有可用的設定磁碟時儲存。")},
#endif
#endif
#if OS_SHELL_INSTALLER
    {"install", H_INSTALL, NO_ARGS,
     TR("Choose a SATA or Virtio disk, boot mode and language.\n"
        "Confirm twice to repartition the disk. All data will be lost!\n"
        "Up/Down: move   Enter: select   Esc: back   Ctrl+C: cancel",
        "选择 SATA 或 Virtio 磁盘、启动模式与语言。\n"
        "两次确认后重新分区，所有数据将丢失！\n"
        "Up/Down: 选择   Enter: 确认   Esc: 返回   Ctrl+C: 取消",
        "選取 SATA 或 Virtio 磁碟、啟動模式與語言。\n"
        "兩次確認後重新分割，所有資料將遺失！\n"
        "Up/Down: 選取   Enter: 確認   Esc: 返回   Ctrl+C: 取消")},
    {"upgrade", H_INSTALL, NO_ARGS,
     TR("Boot newer Live media, select an installed system and confirm twice.\n"
        "Only system and boot files change. DATA and language settings are kept.",
        "从新版 Live 介质启动，选择已安装的系统并确认两次。\n"
        "只更新系统和启动文件，保留 DATA 分区和语言设置。",
        "從新版 Live 媒體啟動，選取已安裝的系統並確認兩次。\n"
        "只更新系統和啟動檔案，保留 DATA 分割區和語言設定。")},
#endif
    {"tty", H_TERMINAL, NO_ARGS,
     TR("Show terminal number, input mode, echo and interrupt settings.",
        "显示终端编号、输入模式、回显和中断设置。", "顯示終端編號、輸入模式、回顯與中斷設定。")},
#if OS_SHELL_RAMFS
#define ECHO_OUT_OPT "-o|"
#define ECHO_OUT_EN "\nOnly in RAMFS: echo -o [text] > /file overwrites; >> /file appends."
#define ECHO_OUT_CN "\n仅 RAMFS: echo -o [文本] > /文件 覆盖，>> /文件 追加。"
#define ECHO_OUT_TW "\n僅 RAMFS: echo -o [文字] > /檔案 覆寫，>> /檔案 追加。"
#else
#define ECHO_OUT_OPT ""
#define ECHO_OUT_EN ""
#define ECHO_OUT_CN ""
#define ECHO_OUT_TW ""
#endif
#if OS_SHELL_TOOLS
    {"echo", H_TERMINAL, TR("[" ECHO_OUT_OPT "--|-v] [text]", "[" ECHO_OUT_OPT "--|-v] [文本]", "[" ECHO_OUT_OPT "--|-v] [文字]"),
     TR("Print text or set input echo.",
        "输出文本或设置输入回显。", "輸出文字或設定輸入回顯。"),
     TR("echo on/off toggles input echo; echo -- always prints literally. Plain echo also prints literally.\n"
        "echo -v expands $NAME or ${NAME} into output only; $$ prints $. No quote or command parsing." ECHO_OUT_EN,
        "echo on/off 切换输入回显；echo -- 按原文输出。\n"
        "echo -v 展开 $NAME 或 ${NAME} 后只输出；$$ 输出 $。保留符号，不执行命令。" ECHO_OUT_CN,
        "echo on/off 切換輸入回顯；echo -- 按原文輸出。\n"
        "echo -v 展開 $NAME 或 ${NAME} 後只輸出；$$ 輸出 $。保留符號，不執行指令。" ECHO_OUT_TW)},
#else
    {"echo", H_TERMINAL, TR("[" ECHO_OUT_OPT "--] [text]", "[" ECHO_OUT_OPT "--] [文本]", "[" ECHO_OUT_OPT "--] [文字]"),
     TR("Print text or set input echo.",
        "输出文本或设置输入回显。", "輸出文字或設定輸入回顯。"),
     TR("Print text and a newline. echo on/off toggles input echo; echo -- on prints on.\n"
        "Additional spaces, quotes and backslashes are literal." ECHO_OUT_EN,
        "输出文本并换行。echo on/off 切换输入回显；echo -- on 输出 on。\n"
        "空格和符号按原文输出。" ECHO_OUT_CN,
        "輸出文字並換行。echo on/off 切換輸入回顯；echo -- on 輸出 on。\n"
        "空格與符號按原文輸出。" ECHO_OUT_TW)},
#endif
#undef ECHO_OUT_OPT
#undef ECHO_OUT_EN
#undef ECHO_OUT_CN
#undef ECHO_OUT_TW
    {"raw", H_TERMINAL, NO_ARGS,
     TR("Read a raw byte, print its hex value and restore input mode.",
        "读取一个原始字节，显示十六进制值后恢复输入模式。",
        "讀取一個原始位元組，顯示十六進位值後恢復輸入模式。")},
};
#undef NO_ARGS
#undef TR

#endif
