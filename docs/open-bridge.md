# BT-Haptics 开源桥接实验

基于 `release/1.3.0-rc.2-public` 的 `92faf5d`（历史清理后的基线）。公开版仍使用原生 HID 枚举和 Rust 引擎。当前完整版使用 Rust 桥接核心与 Rust 守护进程，可做软件回环或在用户明确启动后尝试实体设备。旧 EXE 没有取得新的授权，以下实验也无法证明旧程序的源码归属。

## 当前 USB/IP 会话

从 1.3.0-rc.11 起，`bt-haptics-engine.exe --ds-usb-v1` 加载 ASB14，负责 USB/IP 服务、挂接与重试、反馈回调、中立输入和释放。两种模式和每次尝试均绑定 `127.0.0.1:0`，端口由系统分配。Windows 原生挂接使用 IPv4 数字地址。上游备用客户端传入 `localhost`，其地址解析仍需在目标机器验证。程序不添加防火墙规则。

Rust 会话进程管理 XInput 选择、滤波、体感、反馈混合、隔离和恢复。它通过匿名管道发送 33 字节 ASB14 输入，每次等待反馈和确认。Rust 回调只向有界队列投递，管道关闭时发送中立报告并拆除设备。实体输出另用引擎的 `--bridge-feedback-v2` 模式，保留独立的失联静音保护。

发布脚本调用 `python tests/usbip_loopback.py <引擎路径> <libVIIPER.dll路径>`，检查进程监听地址、导入 DualSense、读取描述符、双向 HID 和退出。测试不安装驱动。真机验收还需在启用 usbip-win2 的 Windows 上启动 DS，确认出现一个虚拟手柄、游戏能收到输入并回传震动、停止后设备消失，再重启一次会话。记录实际驱动及客户端版本、是否触发防火墙提示，以及备用客户端是否成功。

## 音频震动与 DS 同时运行

- 仅原生 DS 会话支持。按设备保存的 DualSense 配置中，`audioVibration` 默认为 false。启用后按启动时的音频配置读取通道、增益、曲线及声音处理选项。节奏和自适应沿用对应算法，连续或 FH5 配置使用节奏算法，保留已选通道。音源固定为 Windows 默认播放设备，使用该设备的播放增益。不会连接进程、遥测或适配器，也不会改写音频配置。
- 采集线程沿用音频处理流程，只发布最新采样。原生桥接进程统一写入手柄。肩键与握把在两路各自调节后逐通道取最大值。DS 自适应扳机开启时即使收到释放指令也不会切回音频。DS 控制期间，音频扳机不参与效果优先级计算，避免压低握把或肩键。关闭 DS 自适应扳机后，只接受切换后开始处理的新音频块。切换来源时，第一条扳机指令不受旧来源的 20 ms 更新间隔限制。连续振动仍共用原生 650 ms 上限。
- 音频断流重连时清除音频输出，超过 120 ms 的旧采样不再使用。音频不可用时 DS 仍可继续运行。面板的系统音频电平表示输入，游戏反馈读数表示混合前的 DS 请求。回环和普通 DS 模式不启动系统音频采集。

## 扳机与接收器排查

- 选择“纯游戏原生震动”后应用不输出扳机。要保留游戏握把震动并补充扳机，请在专业配置选“分区输出”、启用扳机并启动。自适应模式下开启低频阻力时，若左右基础阻力均为 0，会采用共用值（共用值也是 0 时为 9），可调回 0。
- DS 力反馈默认关闭。勾选并保存后，在反馈状态查看是否收到游戏扳机指令。只收到普通握把震动时，先检查游戏的 DualSense 支持与 Steam 输入设置。DS 脉冲逐侧计时，350 毫秒没有对应扳机指令就释放。原生输出保留 650 毫秒连续脉冲保护。双模式下游戏与音频的脉冲在最终输出端共用每侧一秒滑动窗口，切换来源不重置额度。DS 发送端也独立计时，目标上限 650 毫秒，固定 4 毫秒调度时持续脉冲约 604 毫秒截断。触发保护后，从该侧停止输出脉冲开始计算静默时间。至少 150 毫秒后且额度恢复，下一次新请求可触发。被跳过的短按不重新计时，也不延迟补发。持续高占空比连射可能因此被截短。静态阻力和段落独立于脉冲额度。启动时已开启反馈会保留首条指令。对于 0x23 和 0x27，单个标记表示从起点延续到满行程，双标记限定起止区间。
- 手柄睡眠后，先按 Home 键唤醒，再刷新设备列表。如果手柄仍未连接，先停止当前会话，再右击托盘图标选择“重启 USB 接收器…”。确认后，Windows 可能弹出管理员授权提示。[PnPUtil](https://learn.microsoft.com/windows-hardware/drivers/devtest/pnputil-command-syntax#restart-device) 的 `/restart-device` 只重启电脑端的 USB 接收器实例，会让共用它的设备短暂离线。它不向手柄发送唤醒指令，也不保证等同于物理拔插。完成后请再按 Home 键，确认连接后重新启动会话。
- 重启功能按 USB 标识判断，不区分星闪或普通无线协议。目前只支持 VID 20BC/20DD 且 PID 为 5174、518B、5127 的接收器。找不到受支持的实例、有多个候选或设备在确认期间发生变化时，程序不会请求提权。其他型号请检查配对、供电或手动重新插拔接收器。

## 样本与接口核对

本次仅静态读取两份原生 Windows x64 PE，SHA-256 见[库存](binary-inventory.md)。两个文件的 CLR 目录均为空。用 pefile、Capstone 检查 PE、导入和指令引用，使用 angr 对下表中的函数做局部反编译。地址为此版本样本中的 RVA。反编译器报告了不支持的指令和类型宽度不匹配，函数名、局部变量、数值算法和原始工程无法据此可靠还原。伪代码未加入仓库或源码包。

| 样本 | RVA | 可复核的外部行为 |
|---|---|---|
| KunpengBridge | 0xAA60 | 读取宿主进程及共享映射，识别 `--share-buttons`、`--motion-settings`，报告 ISOLATING、READY 和 INPUT_RATE。与旧 Web 调用端的参数顺序、32 字节模式和速率字段对应 |
| KunpengBridge | 0x2EE40 | 按名称解析 libVIIPER 的 ASB 原始输出回调 |
| KunpengBridge | 0x22050 | 旧程序报告 USB_RESTORING。新实现按临时规则的回读结果判定清理状态 |
| KunpengBridge | 0x1BCC0、0x248C0、0x249B0、0x10AF0 | 异步读取 64 字节，检查开头 02 35 与偏移 22 的 E7，提取偏移 2 至 13，另有 02 35 查询。未据此判定轴向、单位或精度 |
| KunpengBridge | 0x6240 | 另有映射读取路径，不能把所有映射都解释成 DS5 控制帧 |
| KP70HapticsEngine | 0x1000 | 包含映射打开与视图建立分支。其中一条路径请求 1544 字节，不能当作当前 Rust 协议的总长度 |

新实现以基准版本的会话协议、ASB 14 补丁和已有 Rust NativeMotors 为依据。源码采用项目的 GPL-3.0-only 标识。旧扫描进程、音频失败后切换旧引擎、旧桥接启动与 Native 目录通配嵌入已移除。移出当前索引不会删除旧提交、标签、远端包或本地样本。发布前仍要单独审查这些位置。

## 完整版与实验启动方式

完整版单文件默认在主页面提供 DualSense 兼容和 DS 兼容测试，点击启动才创建虚拟手柄。纯音频版禁用全部实验参数。下表适用于分离式实验包。浏览器可在启动 DS 时请求临时隔离，不能指定可执行文件、USB 路径或重连端口。请先从托盘退出已有实例。实验包的本机 API 与普通版一样要求启动器传入的访问令牌，请通过启动器打开页面。

| 本机启动器 | Web 参数 | 会改变什么 |
|---|---|---|
| Start-Bridge-Lab.cmd | --ds-loopback-preview | 只创建未附加的 VIIPER 软件设备，测试进程启停和退出清理 |
| Start-Native-Preview.cmd | --ds-native-preview | 在主页面启用 DualSense 兼容。启动时要求已有可用的 usbip-win2 UDE，实体手柄仍可见，游戏可能收到重复输入 |
| Start-Isolated-Preview.cmd | --ds-isolated-preview | 在原生预览的基础上，启动桥接时尝试通过已安装的 HidHide 临时隔离。先关闭游戏和 HidHide 配置窗口，确认桥接就绪后再开游戏 |

三种模式都不安装驱动。开启原生或隔离预览后，「环境与设置 → DualSense 兼容驱动」提供两个官方 Windows x64 直链。只用音频触觉时无需安装。原生启动会重扫设备，按设备 ID 和已保存的配置版本启动选中的兼容鲲鹏手柄；50 个鲲鹏 PID 按静态策略自动走 S6/F4/R4/G4，其余 PID 与 PG01A 不建桥。其他 PID 的手柄可保持连接，目标 PID 只能对应一台设备和一个 XInput 槽。体感、触摸模拟和自适应扳机新配置默认关闭；R4 的游戏扳机振动模拟（无阻力效果）默认关闭且未开放 PID。两种原生入口只从主界面的 DualSense 模式启动。使用软件回环不会打开原生入口。

### 临时隔离与异常退出

完整版默认保留实体设备可见。检测到 HidHide 驱动和命令行工具后，直接在「DualSense 兼容」开启「实体手柄隔离」。仅 S6 六通道路由支持隔离；F4/R4/G4 请求隔离会在启动前以 `isolation_unsupported` 拒绝，不会静默降级，旧隔离偏好可在页面显式关闭。保留旧启动参数 `--isolated`，指定时开关锁定为开启且四通道路由不能绕过。若已打开的 Steam 持有旧句柄，可试用 `BT-Haptics.exe --isolated --cycle-port`。该选项单独启用，要求[管理员权限](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/usbioctl/ni-usbioctl-ioctl_usb_hub_cycle_port)，不会自动提权。启动和停止 DS 会话时会让所选接收器所在的单个 USB 端口短暂离线，接收器连接的其他设备也会受影响。未经真机验证，不保证 Steam 一定释放旧句柄。

守护进程用所选 HID 路径追溯实时 PnP 子树，要求唯一的 USB 父设备和 MI_00，并查找 IG 接口。另从 `--dev-gaming` 采集同容器历史 IG。中文输出截断时只用实时树。重连后重新核实接口，若出现不在允许名单中的新接口或设备超时，停止并尝试撤销规则。

- 按 [HidHide CLI 文档](https://docs.nefarius.at/projects/HidHide/CLI-Usage/) 读取当前名单和设备树。只认所选 HID 路径对应的 USB 容器及游戏控制器接口。反向模式、已有冲突、意外输出或不唯一时拒绝应用。
- 只添加缺少的桥接和 Rust 进程例外，以及目标设备的隐藏项。启用前将差异原子写入 %LOCALAPPDATA%/BT-Haptics-Public/isolation.json，同时保存独立的 isolation.json.bak。名单回读和本次端口重连确认完成后才删除记录。若用绝对路径设置了 BT_HAPTICS_DATA_DIR，恢复工具也需使用同一目录。独立进程持有管道，进程退出或连接丢失后尝试撤销并回读。若后来出现别的隐藏项，保留全局启用状态，避免影响其他设备。会话期间请勿同时用另一工具编辑名单。
- 从托盘退出会先请求停止桥接。若提示未确认退出，可在页面或托盘重试。若崩溃后遗留隔离记录，重新打开完整版时便会尝试恢复。守卫取得全局互斥并校验桥接程序哈希和设备标识后，撤销记录中的差异并回读。失败时保留记录。手动恢复可运行实验包的 Recover-Isolation.cmd，或在原构建对应的 %LOCALAPPDATA%/BT-Haptics-Public/ds-bridge/版本目录执行 `.\KunpengBridge.Preview.exe --recover-isolation`。恢复不要求程序仍在记录时的路径，但需要同一构建的 Preview（journal 记录的 exe hash 相符）；旧 journal 无 hash 时保留兼容判定。没有待恢复记录时该命令不会调用 HidHide。若记录损坏，优先读取副本。若两份都不可用，程序不会猜测或重写隐藏项。请先在 HidHide 中核对原有设置。仅当手动恢复确认隐藏功能关闭且设备名单为空时，才会归档损坏记录，应用例外仍需手动核对。名单回读成功只说明规则已经撤销，仍要确认游戏中的手柄可用。
- 公开完整版是单 EXE，不附带实验包的 Recover-Isolation.cmd。恢复提示中会显示有限的失败类别及构建核对信息，但不会自动运行其他构建的程序。原启动器 SHA-256 前 32 位（大写）是原完整版解包桥接的目录名；可通过 PowerShell 的 Get-FileHash 核对当时使用的可信原 EXE，即使 RC.14 等版本号相同，重新发布的构建也可能不同。这与记录里用于验证桥接自身的 PreviewHash 不是同一个哈希。请使用原 Windows 账号及原数据目录。先正常停止会话、从托盘退出 BT-Haptics，关闭 HidHide 配置窗口，再尝试原完整版的自动恢复或上述手动命令；不要任意删除两份记录、清空所有 HidHide 名单或执行来源不明的程序。若仍失败，反馈恢复命令最后一行错误即可（不需要提交含设备标识的完整记录）。
- 默认不重连 USB 设备。启动过程短暂掉线会等待重新枚举，运行时断连即停止。若游戏仍持有原有设备句柄，请关闭游戏并在退出桥接后重新插拔。本次实测范围见下方的接收器记录。

## 输入、输出与限制

- 桥接写入 33 字节 ASB 输入，覆盖常用按键、方向键、摇杆、模拟扳机。启用触摸模拟后按住 Back 并移动右摇杆模拟单点触摸，同时按下右摇杆模拟点击。体感实验读取六个原始字，过期 120 ms 清空。页面显示是否收到了有效帧。轴序、方向、比例、采样率和游戏识别待真机确认。
- 32 字节共享控制区按小端 int32 读写。偏移 0 停止，4、8、12、16 为左右肩部、左右握把增益，20 启用扳机，24 为 Web 心跳，28 的位0/1为触摸/体感，位2为可选原生触觉优先（默认传统兼容逻辑）。
- ASB 14 的 30 字节 HID 负载提供双侧兼容震动和带更新标志的扳机状态。优先处理 1 或 2 kHz 双通道触觉波形的均方根和瞬态，过滤重复序号，忽略扬声器峰值，缺波形时使用音频能量与瞬态摘要。输出为强度映射，不保证逐样本回放。
- 参考 [DualSense 扳机编码](https://github.com/MysteriousJ/Joystick-Input-Examples/blob/main/README.md) 将游戏效果映射为阻力、脉冲或硬段落。桥接力度字段上限 80，脉冲频率字段上限 63，硬段落模式的最后一字节表示宽度。0x21 和 0x26 按实体扳机行程分十区，关闭的区间不沿用上一段力度。静态阻力在第一个有效区前可预置起点。0x23 和 0x27 按[区间编码](https://gist.github.com/Nielk1/6d54cc2c00d2201ccb8c2720ad7538db)的起止区映射为脉冲，节律和力度近似。0x23、0x26、0x27 在实体扳机行程读数为 0 时静默，读数为 1 时可触发已启用的第一区。相同脉冲分区换频或换力度时保留迟滞状态。
- 普通震动仍会在 120 ms 后过期。静态阻力和段落保留至该侧收到新效果、清除指令（0x00 或 0x05）、未知效果或会话结束。脉冲在有效区外停止，未续期的效果仍会过期。明确绑定的游戏PID及出生时间由桥接持有句柄核对，游戏退出时关闭整个会话并等待清零；手动未绑定模式退出游戏后仍须手动停止DS。该生命周期经过软件验证，实体退振必须实测。原生优先可选模式仅对真实新鲜后置PCM、能量、HID依次选择，来源切换先零幅；不把静态机械阻力当音频。需要排查时可在启动前设置环境变量 `BT_TRIGGER_LOG=1`，记录变化的 TRIG_RAW 和 TRIG_OUT。
- 六路反馈写入单独的共享内存，容量 1552 字节，前 25 字节为 B2 格式。偏移 0 为 64 位毫秒计时，8 至 13 为左右肩、握把及扳机开度信号，14 至 21 为左右扳机模式、起点、力度和频率，22 至 23 为 B2，偏移 24 的位 0 开启体感轮询，位 1 表示 DS 控制扳机。偏移 25 至 26 在原预留区内存储小端 XInput 按键值，27 和 28 为实体 LT、RT 原始读数。音频的按下生效条件与 DS 输入共用同一次采样。偏移 32 为 worker 的 64 位 `GetTickCount64` 回执，偏移 40 为 worker 最近处理完成的请求序号回显，偏移 48 为主机每帧递增写入的请求序号；主循环每帧发送后核对回执时间，超过 1000ms 未刷新即失败退出，不再只凭进程是否已退出判断。feedback worker 活动时把 Windows 计时器粒度设为 1ms 并在退出时恢复，避免 4ms 轮询被默认 15.6ms tick 量化。Rust 校验帧和时效，超时或停止时尝试清零。拔线、进程强制结束或硬件写入超时后无法保证实体状态。
- 连续音频握把模式另有居中人声频段与持续背景声衰减。属于启发式信号处理，可能连带削弱音乐和其他居中音效。没有复用旧模型或声称与旧效果完全一致。

## 构建与复验

Windows 11 x64，使用 PowerShell 7、Python 3.12、Rust 1.100.0、Node 24、Go 1.26.12 与 LLVM-MinGW 20260826 UCRT。详见[公开版说明](public-release.md)与 [VIIPER 构建说明](../third_party/libviiper/README.md)。以下测试不附加虚拟设备，不修改 HidHide 或写实体手柄。

~~~powershell
./tools/build-engine.ps1
cargo test --locked --manifest-path desktop/Cargo.toml
cargo test --locked --manifest-path padlink/Cargo.toml
cargo test --locked --manifest-path desktop/Cargo.toml --features full
cargo test --locked --manifest-path engine/Cargo.toml
node --test "tests/web/*.test.mjs"
cargo run --locked --manifest-path padlink/Cargo.toml --release -- --self-test
cargo run --locked --manifest-path padlink/Cargo.toml --release -- --test-output "$PWD/engine/target/release/bt-haptics-engine.exe"
cargo run --locked --manifest-path padlink/Cargo.toml --release -- --bench-feedback "$PWD/engine/target/release/bt-haptics-engine.exe"
~~~

最后两项会让心跳过期，出现 Missing or stale bridge feedback 后应看到 PASS。`--test-output` 还会挂起所属 Rust worker 约 1.2 秒，验证回执超过 1000ms 未刷新时以 stopped responding 失败、保持该主错误并终止卡住的 worker。`--bench-feedback` 以 250Hz 目标节拍发送，每帧等待“该次 Send 的请求序号被 worker 处理并回显”，做 3 秒 dry-run 串行往返测量，输出一行 `BRIDGE_BENCH ...`（`ack_roundtrip` 与 `send_period` 的 n、p50/p95/p99/max，单位微秒）。本机 2026-12-14 修正请求序号回执后的两次测量为 `frames=647 elapsed_ms=3001 ack_roundtrip_p50_us=2442 p95_us=4478 p99_us=4988 max_us=5067 send_period_p50_us=4000 p95_us=8479 p99_us=8989 max_us=9069` 和 `frames=658 elapsed_ms=3002 ack_roundtrip_p50_us=2344 p95_us=4492 p99_us=4994 max_us=5348 send_period_p50_us=4000 p95_us=8494 p99_us=8994 max_us=9348`；worker 活动时启用 1ms 计时器粒度（退出时恢复）。这是未走 HID 的软件回执往返，不是实体手柄写延迟，也不能外推正式循环的吞吐。此前把 worker 每轮自增序号当作请求回执得到的 `2210µs` 等数字无效，已废弃。原生模式每秒的 `INPUT_RATE` 现在附带 `loop_period_*_us`；真实 HID 写入的 `PERF hid_write count=... p50_le_us=... p95_le_us=... p99_le_us=... max_us=...` 由 Rust 在 worker 退出时经 Preview 透传到宿主日志，仍需真机验收。使用新的空目标目录生成本机预览并测试。两个打包脚本都会调用 tools/build-engine.ps1，统一 Rust 源码路径并检查本机目录残留。

~~~powershell
./third_party/libviiper/Build.ps1 -GoExe C:/toolchain/go/bin/go.exe -ClangExe C:/toolchain/llvm-mingw/bin/clang.exe
./tools/package-bridge-web-lab.ps1 -ViiperDll "$PWD/third_party/libviiper/out/libVIIPER.dll" -OutputName bridge-web-lab-v2
./tools/test-ds-loopback.ps1 -Candidate artifacts/bridge-web-lab-v2 -TestWorkerStall
~~~

开发源码包用 python tools/bridge_source.py artifacts/open-bridge-v2-source.zip 生成。在 Git 工作树中运行时，源码清单来自 `git ls-files --cached`；打包会写入包内的 `SOURCE-MANIFEST.txt`，所以解压后没有 `.git` 的源码目录也能按该清单重建（桥接源码包与公开版源码包都支持）。本地未跟踪文件不会进入包中。省略历史二进制与 Go 原始模块缓存，自带 VIIPER 上游源码、补丁和编译 DLL 及测试所需的依赖源码。首次恢复 Rust 依赖仍需网络或本地缓存。纯音频包由 `tools/publish.ps1 -AudioOnly` 独立生成。开发构建仅供本机测试。

## rc.12 接收器实测

鲲鹏 70 6D 升级款使用 USB 接收器（PID `5174`），通过 WebUI 开启实体手柄隔离。测试前后分别启动独立进程检查 XInput 和 HID 读取权限，另行回读 HidHide 配置。未启用 USB 端口重连。

| 检查项 | 启动前 | 桥接就绪 | 正常停止后 |
| --- | --- | --- | --- |
| 实体手柄 XInput | 槽位 0 | 不可见 | 槽位 0 |
| 实体手柄游戏 HID 接口 | 可读取 | 拒绝访问 | 可读取 |
| 虚拟 DualSense（`054C:0CE6`） | 未出现 | 可读取 | 已移除 |
| HidHide 隐藏设备条目 | 0 | 6 | 0 |

停止后，HidHide 的隐藏开关、反向模式、设备列表和应用白名单均恢复到启动前的值，临时恢复记录已清除。以上结果限于该接收器的正常启动与停止。已打开的游戏、Steam 持有的旧句柄、USB 直连及异常退出需要单独验证。

## 真机验收顺序

1. 先用 USB 数据线，只连一台鲲鹏 70 6D，拔掉接收器，切 XInput，退出北通智控和其它映射工具。先确认发现、输出接口和输入槽，记录 PID 与实际连接方式。先不启用隔离。
2. 低强度逐侧核对肩、握把和扳机，停止后确认归零。用游戏声音比较连续模式过滤开关、节奏与自适应模式，检查拔线后的错误提示。
3. 已有可用 UDE 时再进行原生桥接。逐项核对虚拟按键、双摇杆、触摸、体感六轴、游戏波形、左右阻力和停止释放。保留原始数据与对应动作，校准符号和比例。
4. 最后单独验证隔离、正常停止、进程意外退出、名单恢复及实体手柄重新可用。改用接收器后重复前述操作。干净 Windows 验收另行记录。

## 发布阻断（未闭环）

以下事项不因本次代码修复而改变，也不能由本机测试证明：

- 2026-12-15 已从 `main`、`release/1.3.0-rc.2-public`、`codex/open-bridge` 的全部分支历史与对象库移除 7 个旧运行文件，并 force-with-lease 同步 origin；无 tag，查询时无 GitHub Release。原权利人的授权与源码归属仍未证明——移除不等于许可，旧副本、外部镜像和平台缓存也无法由本仓库保证。详见[历史清理记录](history-cleanup-2026-12-15.md)。
- 旧 EXE 的授权与源码归属仍未证明（见[二进制库存](binary-inventory.md)）。本次历史清理只是移除仓库副本，不是许可；公开分发前不得重新引入旧二进制，也不能用本文件的独立实现替代授权或归属判断。
- 其他连接方式的隔离、体感轴序/比例/采样率、实体 HID 写入延迟等仍需真机验收；`--bench-feedback`、`INPUT_RATE` 的循环分位数和 `PERF hid_write` 只提供可复跑的测量入口，不等于真机通过。
