#include <os/locale.h>
#include <stdbool.h>
#include <stddef.h>
#ifndef OS_SHELL_HOST_TEST
#include <os/virtio_blk.h>
#endif

static unsigned current = OS_LANG_EN;
static const char *const codes[] = {"", "en", "zh-CN", "zh-TW"};

static const struct message {
    const char *english, *simplified, *traditional;
} messages[] = {
    {"help - commands\n", "help - 命令列表\n", "help - 指令清單\n"},
    {"System:", "系统:", "系統:"},
    {"Resources:", "资源:", "資源:"},
    {"Files:", "文件:", "檔案:"},
    {"Power:", "电源:", "電源:"},
    {"Language:", "语言:", "語言:"},
    {"Install:", "安装:", "安裝:"},
    {"No data was written.\n", "未写入数据。\n", "未寫入資料。\n"},
    {"No disk available for this check. No data was written.\n",
     "没有可检查的磁盘，未写入数据。\n", "無可檢查的磁碟，未寫入資料。\n"},
    {"Files: unavailable.\n", "文件功能不可用。\n", "檔案功能無法使用。\n"},
    {"Files: FAT32 DATA (persistent).\n",
     "文件: FAT32 DATA（重启保留）。\n", "檔案: FAT32 DATA（重啟保留）。\n"},
    {"Files: RAMFS (lost on reboot).\n",
     "文件: RAMFS（重启丢失）。\n", "檔案: RAMFS（重啟遺失）。\n"},
    {"GPT: invalid PARTUUID.\n", "GPT: 分区 ID 格式无效。\n", "GPT: 分割區 ID 格式無效。\n"},
    {"GPT: PARTUUID not found.\n", "GPT: 未找到分区 ID。\n", "GPT: 未找到分割區 ID。\n"},
    {"GPT: duplicate GUID. No selection.\n",
     "GPT: ID 重复，未选择分区。\n", "GPT: 發現重複的 ID，未選取分割區。\n"},
    {"GPT: invalid or unsupported table.\n",
     "GPT: 分区表无效或不支持。\n", "GPT: 分割區表無效或不支援。\n"},
    {"GPT: incomplete inventory or I/O failure.\n",
     "GPT: 磁盘列表不完整或读取失败。\n", "GPT: 磁碟清單不完整或讀取失敗。\n"},
#if OS_EXT4_PROBE
    {"Usage: disk ext4 PARTUUID\n", "用法: disk ext4 PARTUUID\n", "用法: disk ext4 PARTUUID\n"},
    {"GPT: unsupported partition type.\n", "GPT: 此分区不支持此操作。\n", "GPT: 此分割區不支援此操作。\n"},
    {"ext4: unavailable.\n", "ext4: 不可用。\n", "ext4: 無法使用。\n"},
    {"ext4: unsupported format or features.\n",
     "ext4: 格式或功能不支持。\n", "ext4: 格式或功能不支援。\n"},
    {"ext4: not clean. No recovery attempted.\n",
     "ext4: 状态异常，未执行恢复。\n", "ext4: 狀態有誤，未執行復原。\n"},
    {"ext4: invalid metadata.\n", "ext4: 元数据无效。\n", "ext4: 資料無效。\n"},
    {"ext4: duplicate filesystem UUID.\n",
     "ext4: 文件系统 UUID 重复。\n", "ext4: 檔案系統 UUID 重複。\n"},
    {"ext4: read failed.\n", "ext4: 读取失败。\n", "ext4: 讀取失敗。\n"},
#endif
    {"Terminal:", "终端:", "終端:"},
    {"Ctrl+C - cancel input    Ctrl+U - erase line\n",
     "Ctrl+C - 取消输入    Ctrl+U - 清空当前行\n",
     "Ctrl+C - 取消輸入    Ctrl+U - 清除目前行\n"},
    {"\nSwitch: Alt+F1/F2 or serial Ctrl+] then 1/2.\nType help for commands.\n",
     "\n切换终端: Alt+F1/F2 或串口 Ctrl+] 后按 1/2。\n输入 help 查看命令。\n",
     "\n切換終端: Alt+F1/F2 或序列埠 Ctrl+] 後按 1/2。\n輸入 help 查看指令。\n"},
    {" (system)\n", " (系统)\n", " (系統)\n"},
    {"System clock unavailable.\n", "系统时钟不可用。\n", "系統時鐘無法使用。\n"},
#if OS_SHELL_TOOLS && OS_CIVIL_TIME
    {"Usage: date local +/-HH:MM 12h|24h\n",
     "用法: date local +/-HH:MM 12h|24h\n", "用法: date local +/-HH:MM 12h|24h\n"},
#if OS_TIME_ZONES
    {"Usage: date zone [NAME 12h|24h]\n", "用法: date zone [NAME 12h|24h]\n",
     "用法: date zone [NAME 12h|24h]\n"},
    {"Unknown time zone. See help date.\n", "未知时区。请查看 help date。\n",
     "未知時區。請查看 help date。\n"},
    {"Time zone data: UTC 2000-2099 only.\n", "时区数据仅支持 UTC 2000-2099。\n",
     "時區資料僅支援 UTC 2000-2099。\n"},
#endif
    {" AM", " 上午", " 上午"},
    {" PM", " 下午", " 下午"},
#endif
    {"RTC clock unavailable.\n", "实时时钟不可用。\n", "即時時鐘無法使用。\n"},
    {"Unknown command. Type help.\n", "未知命令。请输入 help。\n", "未知指令。請輸入 help。\n"},
    {"RAMFS output unavailable.\n", "RAMFS 输出不可用。\n", "RAMFS 輸出無法使用。\n"},
#if OS_SHELL_RAMFS || OS_SHELL_FAT32
    {"Saved to RAMFS.\n", "已保存到 RAMFS。\n", "已儲存到 RAMFS。\n"},
    {"Usage: echo -o [text] > /file or >> /file\n",
     "用法: echo -o [文本] > /文件 或 >> /文件\n",
     "用法: echo -o [文字] > /檔案 或 >> /檔案\n"},
    {"Output target is protected.\n", "目标受保护。\n", "目標受保護。\n"},
    {"Output target is in use.\n", "目标正在使用。\n", "目標正在使用。\n"},
    {"Invalid output target.\n", "输出目标无效。\n", "輸出目標無效。\n"},
    {"Output file exceeds 1024 bytes.\n", "文件超过 1024 字节。\n", "檔案超過 1024 位元組。\n"},
    {"RAMFS has no free file slot.\n", "内存盘已满。\n", "記憶體磁碟已滿。\n"},
    {"RAMFS output failed.\n", "RAMFS 输出失败。\n", "RAMFS 輸出失敗。\n"},
#endif
    {"Echo expansion unavailable.\n", "不能展开设置项。\n", "不能展開變量。\n"},
#if OS_SHELL_TOOLS
    {"Invalid variable name or arguments.\n", "名称或参数无效。\n", "變量名或參數無效。\n"},
    {"Variable not set.\n", "未设置此项。\n", "未設定變量。\n"},
    {"Built-in variable is read-only.\n", "内置项只读。\n", "內建變量唯讀。\n"},
    {"Invalid variable value or more than 64 bytes.\n", "内容无效或超过 64 字节。\n", "變量內容無效或超過 64 位元組。\n"},
    {"Terminal variable table is full.\n", "当前终端的设置项已满。\n", "目前終端變量已滿。\n"},
    {"Invalid variable reference.\n", "展开格式无效。\n", "變量格式無效。\n"},
    {"Expanded text exceeds 256 bytes.\n", "展开的文本超过 256 字节。\n", "展開的文字超過 256 位元組。\n"},
#endif
    {"No wildcard match; keeping literal: ",
     "通配符没有匹配项，保留原路径: ", "萬用字元沒有符合項目，保留原路徑: "},
    {"Wildcard result is too large. Nothing was run.\n",
     "通配结果过多或过长，未执行。\n", "萬用字元結果過多或過長，未執行。\n"},
    {"Unable to expand wildcard. Nothing was run.\n",
     "无法展开通配符，未执行。\n", "無法展開萬用字元，未執行。\n"},
    {"Expanded command is too long. Nothing was run.\n",
     "展开后的命令过长，未执行。\n", "展開後的指令過長，未執行。\n"},
    {"Protected deletion [1/2]\n",
     "删除保护 [1/2]\n", "刪除保護 [1/2]\n"},
    {"Protected deletion [2/2]\n",
     "删除保护 [2/2]\n", "刪除保護 [2/2]\n"},
    {"Only these data paths will be deleted; root and boot media are not erased.\n",
     "仅删除以下数据路径，不删除根目录或启动介质。\n", "僅刪除下列資料路徑，不刪除根目錄或開機媒體。\n"},
    {"Review deletion\n",
     "继续确认删除\n", "繼續確認刪除\n"},
    {"Delete listed data permanently\n",
     "永久删除列出的数据\n", "永久刪除列出的資料\n"},
    {"Deletion canceled.\n",
     "已取消删除。\n", "已取消刪除。\n"},
    {"Protected root: /, . and .. cannot be deleted. Nothing was removed.\n",
     "根目录保护：不能删除 /、. 或 ..。未删除任何数据。\n", "根目錄保護：不能刪除 /、. 或 ..。未刪除任何資料。\n"},
    {"Deletion paths cannot be safely resolved. Nothing was removed.\n",
     "无法安全确认删除路径，未删除任何数据。\n", "無法安全確認刪除路徑，未刪除任何資料。\n"},
    {"Too many protected paths to review. Delete smaller groups.\n",
     "受保护路径过多，请分批删除。\n", "受保護路徑過多，請分批刪除。\n"},
    {"Usage: rm [-r] [-f] [--] PATH...\n",
     "用法: rm [-r] [-f] [--] 路径...\n", "用法: rm [-r] [-f] [--] 路徑...\n"},
    {"Wildcard argument syntax is invalid. Nothing was run.\n",
     "通配符参数用法不正确，未执行。\n", "萬用字元參數用法不正確，未執行。\n"},
    {"This command needs one match per path. Nothing was run.\n",
     "此命令的每条路径只能匹配一项，未执行。\n", "此指令的每條路徑只能符合一項，未執行。\n"},
    {"Invalid command input.\n", "命令输入无效。\n", "指令輸入無效。\n"},
    {"Input too long. Line discarded.\n", "输入过长，已丢弃整行。\n", "輸入過長，已捨棄整行。\n"},
    {"Interrupted\n", "已中断\n", "已中斷\n"},
    {"Power operation unavailable on this machine.\n",
     "此设备不支持该电源操作。\n", "此裝置不支援這項電源操作。\n"},
    {"Rebooting...\n", "正在重新启动...\n", "正在重新啟動...\n"},
    {"Shutting down...\n", "正在关机...\n", "正在關機...\n"},
    {"Usage: lang [en|zh-CN|zh-TW]\n", "用法: lang [en|zh-CN|zh-TW]\n", "用法: lang [en|zh-CN|zh-TW]\n"},
    {"Usage: upgrade\n", "用法: upgrade\n", "用法: upgrade\n"},
    {"Boot from newer Live media to upgrade.\n",
     "请从新版 Live 介质启动后再升级。\n", "請從新版 Live 媒體啟動後再升級。\n"},
    {"Select an installed system\n\n", "选择已安装的系统\n\n", "選取已安裝的系統\n\n"},
    {"Review system upgrade\n\n", "检查系统升级信息\n\n", "檢查系統升級資訊\n\n"},
    {"Confirm system upgrade\n\n", "确认系统升级\n\n", "確認系統升級\n\n"},
    {"Only system and boot files change. DATA and language settings are kept.\n\n",
     "只更新系统和启动文件，保留 DATA 分区和语言设置。\n\n",
     "只更新系統和啟動檔案，保留 DATA 分割區和語言設定。\n\n"},
    {"Confirm upgrade on ", "确认升级目标: ", "確認升級目標: "},
    {"Upgrade now on ", "立即升级: ", "立即升級: "},
    {"Upgrade cancelled.\n", "已取消升级。\n", "已取消升級。\n"},
    {"Upgrade progress: ", "升级进度: ", "升級進度: "},
    {"Upgrade complete. Remove the live media before booting the target.\n",
     "升级完成。请先移除 Live 介质，再从目标盘启动。\n",
     "升級完成。請先移除 Live 媒體，再從目標磁碟啟動。\n"},
    {"Upgrade stopped: ", "升级已停止: ", "升級已停止: "},
    {"Disk I/O error. Check the disk and its connection.\n",
     "磁盘读写失败。请检查磁盘和连接。\n", "磁碟讀寫失敗。請檢查磁碟和連接。\n"},
    {"The live version is not newer.\n",
     "Live 版本不高于已安装版本。\n", "Live 版本不高於已安裝版本。\n"},
    {"Cannot verify the installed or live version.\n",
     "无法确认已安装系统或 Live 介质的版本。\n", "無法確認已安裝系統或 Live 媒體的版本。\n"},
    {"Cannot verify the boot switch. Check the disk before retrying.\n",
     "无法确认启动项是否已切换。请先检查磁盘再重试。\n",
     "無法確認啟動項目是否已切換。請先檢查磁碟再重試。\n"},
    {"No supported Meridian OS installation found.\n",
     "未找到支持升级的 Meridian OS 系统。\n", "找不到支援升級的 Meridian OS 系統。\n"},
    {"System or media verification failed.\n",
     "系统或介质检查失败。\n", "系統或媒體檢查失敗。\n"},
    {"Usage: install\n", "用法: install\n", "用法: install\n"},
    {"Boot from installation media to start the installer.\n",
     "请从安装介质启动后再运行安装程序。\n", "請從安裝媒體啟動後再執行安裝程式。\n"},
    {"Direct DMA blocked. See pci iommu.\n",
     "本次开机无法使用 DMA。请查看 pci iommu。\n", "本次開機無法使用 DMA。請查看 pci iommu。\n"},
    {"No disk detected. Connect a supported disk and reboot.\n",
     "未检测到磁盘。请连接受支持的磁盘再重新启动。\n",
     "未偵測到磁碟。請連接受支援的磁碟並重新啟動。\n"},
    {"Unknown capacity", "容量未知", "容量未知"},
    {"Unsupported", "不支持", "不支援"},
    {"Available for installation", "可安装", "可安裝"},
    {"Protected", "受保护", "受保護"},
    {"Read-only", "只读", "唯讀"},
    {"I/O unavailable", "无法读写", "無法讀寫"},
    {"Select a disk\n\n", "选择磁盘\n\n", "選取磁碟\n\n"},
    {"Partitions: ", "分区: ", "分割區: "},
    {"Create partition (62 MiB)", "创建分区 (62 MiB)", "建立分割區 (62 MiB)"},
    {"Format as FAT32", "格式化为 FAT32", "格式化為 FAT32"},
    {"Delete partition", "删除分区", "刪除分割區"},
    {"Mount", "挂载", "掛載"},
    {"Unmount", "卸载", "卸載"},
    {"Partition created.\n", "已创建分区。\n", "已建立分割區。\n"},
    {"Partition formatted.\n", "已格式化分区。\n", "已格式化分割區。\n"},
    {"Partition deleted.\n", "已删除分区。\n", "已刪除分割區。\n"},
    {"Partition mounted at /.\n", "已挂载分区到 /。\n", "已掛載分割區至 /。\n"},
    {"Partition unmounted.\n", "已卸载分区。\n", "已卸載分割區。\n"},
    {" sectors", " 扇区", " 磁區"},
    {"Basic data", "基本数据", "基本資料"},
    {"Other", "其他", "其他"},
    {"Unformatted", "未格式化", "未格式化"},
    {"Unknown", "未知", "未知"},
    {"None", "无", "無"},
    {" [mounted /]", " [已挂载 /]", " [已掛載 /]"},
    {" [protected]", " [受保护]", " [受保護]"},
    {"Partial list. Changes disabled.\n",
     "仅显示部分分区，不能更改。\n", "僅顯示部分分割區，無法變更。\n"},
    {"No available operations.\n", "没有可用操作。\n", "沒有可用操作。\n"},
    {"Unmount the active partition first.\n",
     "请先卸载正在使用的分区。\n", "請先卸載正在使用的分割區。\n"},
    {"To mount here, unmount the active partition first.\n",
     "若要挂载此分区，请先卸载正在使用的分区。\n", "若要掛載此分割區，請先卸載正在使用的分割區。\n"},
    {"Switches / for all terminals. RAM files are kept in memory.\n",
     "所有终端将切换至新的根目录。内存文件将保留在内存中。\n",
     "所有終端將切換至新的根目錄。記憶體檔案將保留在記憶體中。\n"},
    {"On a mounted volume, file changes are saved to disk.\n",
     "挂载后文件更改将保存到磁盘。\n", "掛載後檔案變更將儲存至磁碟。\n"},
    {"Create a primary partition in the first free MBR slot.\n",
     "在 MBR 第一个空位创建主分区。\n", "在 MBR 第一個空位建立主分割區。\n"},
    {"This will write a new partition table.\n",
     "将写入新的分区表。\n", "將寫入新的分割表。\n"},
    {"All data on this partition will be lost.\n",
     "警告：此分区上的所有数据将丢失！\n", "警告：此分割區上的所有資料將遺失！\n"},
    {"Continue: ", "继续: ", "繼續: "},
    {"Exit\n", "退出\n", "離開\n"},
    {"Cannot read this disk. Recheck the disk before continuing.\n",
     "无法读取磁盘。请检查磁盘再继续。\n", "無法讀取磁碟。請檢查磁碟再繼續。\n"},
    {"Operation failed. Check the disk and partition before retrying.\n",
     "操作失败。请检查磁盘和分区后重试。\n", "操作失敗。請檢查磁碟和分割區後重試。\n"},
    {"Working...\n", "正在处理...\n", "正在處理...\n"},
    {"Finish editing on all terminals first.\n",
     "请先结束所有终端上的编辑和输入。\n", "請先結束所有終端上的編輯和輸入。\n"},
    {"Select a target disk\n\n", "选择目标磁盘\n\n", "選取目標磁碟\n\n"},
    {"Select boot mode\n\n", "选择启动模式\n\n", "選取啟動模式\n\n"},
    {"Select the installed system language\n\n", "选择安装后的系统语言\n\n", "選取安裝後的系統語言\n\n"},
    {"Confirm disk replacement\n\n", "确认清空磁盘\n\n", "確認清空磁碟\n\n"},
    {"Confirm installation\n\n", "确认安装\n\n", "確認安裝\n\n"},
    {"Cancel\n", "取消\n", "取消\n"},
    {"Back\n", "返回\n", "返回\n"},
    {"Confirm data loss on ", "确认清空 ", "確認清空 "},
    {"Repartition and install on ", "重新分区并安装到 ", "重新分割並安裝到 "},
    {"\nUp/Down: move   Enter: select   Esc: back   Ctrl+C: cancel\n",
     "\nUp/Down: 选择   Enter: 确认   Esc: 返回   Ctrl+C: 取消\n",
     "\nUp/Down: 選取   Enter: 確認   Esc: 返回   Ctrl+C: 取消\n"},
    {"Too many disks. Disconnect extra disks and reboot.\n",
     "磁盘过多。请断开多余磁盘并重新启动。\n",
     "磁碟過多。請中斷多餘磁碟並重新啟動。\n"},
    {"No eligible install target. Attach a writable disk: Virtio 64/128 MiB or SATA 128 MiB to 64 GiB.\n",
     "没有可用的安装目标。请接入可写的磁盘：Virtio 64/128 MiB 或 SATA 128 MiB 至 64 GiB。\n",
     "找不到可用的安裝目標。請接上可寫入的磁碟：Virtio 64/128 MiB 或 SATA 128 MiB 至 64 GiB。\n"},
    {"Checking for a blank disk. Larger disks take longer.\n",
     "正在检查磁盘是否为空，大容量磁盘需要更多时间。\n",
     "正在檢查磁碟是否空白，大容量磁碟需要更多時間。\n"},
    {"Boot: 62 MiB, DATA: 62 MiB. Remaining space will be unused.\n",
     "启动区 62 MiB，DATA 62 MiB，其余容量不使用。\n",
     "啟動區 62 MiB，DATA 62 MiB，其餘容量不使用。\n"},
    {"Warning: ", "警告：", "警告："},
    {" will be repartitioned. All data will be lost!\nBoot mode: ",
     " 将重新分区，所有数据将丢失！\n启动模式：", " 將重新分割，所有資料將遺失！\n啟動模式："},
    {"This is not a secure erase. Some data may be recoverable.\n\n",
     "并非安全清除，部分数据可能恢复。\n\n", "並非安全清除，部分資料可能復原。\n\n"},
    {"Checking the target disk.\n", "正在检查目标磁盘。\n", "正在檢查目標磁碟。\n"},
    {"Target disk changed. Select the disk again.\n",
     "目标磁盘已更改。请重新选择磁盘。\n", "目標磁碟已變更。請重新選取磁碟。\n"},
    {"Target disk is protected or unsupported.\n",
     "目标磁盘受保护或不支持安装。\n", "目標磁碟受保護或不支援安裝。\n"},
    {"Disk I/O error. Check the disk and its connection. Do not boot the target.\n",
     "磁盘读写失败。请检查磁盘和连接，请勿从该盘启动。\n",
     "磁碟讀寫失敗。請檢查磁碟和連接，請勿從該磁碟啟動。\n"},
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
    current = OS_LANG_EN;
#ifndef OS_SHELL_HOST_TEST
    unsigned saved = os_language_load_v1();
    if (os_language_valid_v1(saved)) current = saved;
#endif
}

void os_locale_reset_v1(void) { current = OS_LANG_EN; }

unsigned os_locale_id_v1(void) { return current; }
const char *os_locale_name_v1(void) { return codes[current]; }

const char *os_tr_language_v1(unsigned language, const char *english) {
    if (language != OS_LANG_ZH_CN && language != OS_LANG_ZH_TW) return english;
    for (size_t i = 0; i < sizeof messages / sizeof messages[0]; ++i) {
        const struct message *m = &messages[i];
        if (equal(english, m->english))
            return language == OS_LANG_ZH_CN ? m->simplified : m->traditional;
    }
    return english; /* Machine diagnostics and unknown keys stay readable. */
}

const char *os_tr_v1(const char *english) {
    return os_tr_language_v1(current, english);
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
    unsigned requested = OS_LANG_EN;
    while (requested <= OS_LANG_ZH_TW && !equal(arg, codes[requested])) ++requested;
    if (requested > OS_LANG_ZH_TW) return os_tr_v1("Usage: lang [en|zh-CN|zh-TW]\n");
    current = requested;
    bool persisted = false;
#ifndef OS_SHELL_HOST_TEST
    if (os_disk_live_v1()) {
        static const char *const live[] = {
            "", "Language: en (English). Live session only.\n",
            "已切换至 zh-CN (简体中文)，仅本次 Live 有效。\n",
            "已切換至 zh-TW (繁體中文)，僅本次 Live 有效。\n",
        };
        return live[current];
    }
    persisted = os_language_save_v1(current);
#endif
    return persisted ? saved[current] : temporary[current];
}
