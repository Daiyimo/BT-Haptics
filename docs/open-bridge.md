# BT-Haptics 开源桥接实验

基于 `release/1.3.0-rc.2-public` 的 `92faf5d`（历史清理后的基线）。公开版仍使用原生 HID 枚举和 Rust 引擎。开发版另有 C# 桥接，可做软件回环或在用户明确启动后尝试实体设备。旧 EXE 没有取得新的授权，以下实验也无法证明旧程序的源码归属。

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

新实现以仓库中的 C# 调用方、ASB 14 补丁和已有 Rust NativeMotors 为依据。源码采用项目的 GPL-3.0-only 标识。旧扫描进程、音频失败后切换旧引擎、旧桥接启动与 Native 目录通配嵌入已移除。旧构建开关 `IncludeLegacyPayloads=true` 会报错。移出当前索引不会删除旧提交、标签、远端包或本地样本。发布前仍要单独审查这些位置。

## 完整版与实验启动方式

完整版单文件默认在主页面提供 DualSense 兼容和 DS 兼容测试，点击启动才创建虚拟手柄。纯音频版禁用全部实验参数。下表适用于分离式实验包。浏览器不能指定可执行文件、USB 路径或临时隔离模式。请先从托盘退出已有实例。实验包的本机 API 与普通版一样要求启动器传入的访问令牌，请通过启动器打开页面。

| 本机启动器 | Web 参数 | 会改变什么 |
|---|---|---|
| Start-Bridge-Lab.cmd | --ds-loopback-preview | 只创建未附加的 VIIPER 软件设备，测试进程启停和退出清理 |
| Start-Native-Preview.cmd | --ds-native-preview | 在主页面启用 DualSense 兼容。启动时要求已有可用的 usbip-win2 UDE，实体手柄仍可见，游戏可能收到重复输入 |
| Start-Isolated-Preview.cmd | --ds-isolated-preview | 在原生预览的基础上，启动桥接时尝试通过已安装的 HidHide 临时隔离。先关闭游戏和 HidHide 配置窗口，确认桥接就绪后再开游戏 |

三种模式都不安装驱动。开启原生或隔离预览后，「环境与设置 → DualSense 兼容驱动」提供两个官方 Windows x64 直链。只用音频触觉时无需安装。原生启动会重扫设备，按设备 ID 和已保存的配置版本启动选中的 KP70C 系列手柄。其他 PID 的手柄可保持连接，目标 PID 只能对应一台设备和一个 XInput 槽。体感、触摸模拟和自适应扳机新配置默认关闭。两种原生入口只从主界面的 DualSense 模式启动。使用软件回环不会打开原生入口。

### 临时隔离与异常退出

- 按 [HidHide CLI 文档](https://docs.nefarius.at/projects/HidHide/CLI-Usage/) 读取当前名单和设备树。只认所选 HID 路径对应的 USB 容器及游戏控制器接口。反向模式、已有冲突、意外输出或不唯一时拒绝应用。
- 只添加缺少的桥接和 Rust 进程例外，以及目标设备的隐藏项。启用前将差异写入 %LOCALAPPDATA%/BT-Haptics-Public/isolation.json。若用绝对路径设置了 BT_HAPTICS_DATA_DIR，恢复工具也需使用同一目录。独立进程持有管道，进程退出或连接丢失后尝试撤销并回读。若后来出现别的隐藏项，保留全局启用状态，避免影响其他设备。会话期间请勿同时用另一工具编辑名单。
- 从托盘退出会先请求停止桥接。若提示未确认退出，可在页面或托盘重试。若崩溃后遗留日志，在新（或原）目录运行 Recover-Isolation.cmd 重试；恢复不要求程序仍在记录时的路径，但需要同一构建的 Preview（journal 记录的 exe hash 相符）；旧 journal 无 hash 时保留兼容判定。没有待恢复记录时该命令不会调用 HidHide。名单回读成功只说明规则已经撤销，仍要确认游戏中的手柄可用。
- 不自动提权或强制重启 USB 设备。启动过程短暂掉线会等待重新枚举，运行时断连即停止。若游戏仍持有原有设备句柄，请关闭游戏并在退出桥接后重新插拔。尚未实测此机器上的驱动、设备树字段和实际可见性。

## 输入、输出与限制

- 桥接写入 33 字节 ASB 输入，覆盖常用按键、方向键、摇杆、模拟扳机。启用触摸模拟后按住 Back 并移动右摇杆模拟单点触摸，同时按下右摇杆模拟点击。体感实验读取六个原始字，过期 120 ms 清空。页面显示是否收到了有效帧。轴序、方向、比例、采样率和游戏识别待真机确认。
- 32 字节共享控制区按小端 int32 读写。偏移 0 停止，4、8、12、16 为左右肩部、左右握把增益，20 启用扳机，24 为 Web 心跳，28 的低两位分别代表触摸和体感。
- ASB 14 的 30 字节 HID 负载提供双侧兼容震动和带更新标志的扳机状态。优先处理 1 或 2 kHz 双通道触觉波形的均方根和瞬态，过滤重复序号，忽略扬声器峰值，缺波形时使用音频能量与瞬态摘要。输出为强度映射，不保证逐样本回放。
- 参考 [DualSense 扳机编码](https://github.com/MysteriousJ/Joystick-Input-Examples/blob/main/README.md) 将游戏效果映射为阻力、脉冲或硬段落。桥接力度字段上限 80，脉冲频率字段上限 63，硬段落模式的最后一字节表示宽度。0x21 和 0x26 的可变曲线按实体扳机行程分十区，重复效果包保留左右各自的迟滞状态。
- 普通震动仍会在 120 ms 后过期。扳机效果在桥接运行时保持到该侧收到新效果、清除指令（0x00 或 0x05）或未知效果。退出游戏后若阻力仍在，请停止 DS 会话。需要排查时可在启动前设置环境变量 `BT_TRIGGER_LOG=1`，记录变化的 TRIG_RAW 和 TRIG_OUT。
- 六路反馈写入单独的共享内存，容量 1552 字节，前 25 字节为 B2 格式。偏移 0 为 64 位毫秒计时，8 至 13 为左右肩、握把及扳机开度信号，14 至 21 为左右扳机模式、起点、力度和频率，22 至 23 为 B2，24 开启体感轮询。偏移 32 为 worker 的 64 位 `GetTickCount64` 回执，偏移 40 为 worker 最近处理完成的请求序号回显，偏移 48 为主机每帧递增写入的请求序号；主循环每帧发送后核对回执时间，超过 1000ms 未刷新即失败退出，不再只凭进程是否已退出判断。feedback worker 活动时把 Windows 计时器粒度设为 1ms 并在退出时恢复，避免 4ms 轮询被默认 15.6ms tick 量化。Rust 校验帧和时效，超时或停止时尝试清零。拔线、进程强制结束或硬件写入超时后无法保证实体状态。
- 连续音频握把模式另有居中人声频段与持续背景声衰减。属于启发式信号处理，可能连带削弱音乐和其他居中音效。没有复用旧模型或声称与旧效果完全一致。

## 构建与复验

Windows 11 x64，使用 .NET SDK 10.0.405、运行时 10.0.16、Rust 1.100.0、Node 24、Go 1.26.12 与 LLVM-MinGW 20260826 UCRT。详见[公开版说明](public-release.md)与 [VIIPER 构建说明](../third_party/libviiper/README.md)。以下测试不附加虚拟设备，不修改 HidHide 或写实体手柄。

~~~powershell
dotnet test BT-Haptics.sln -c Release
dotnet test BT-Haptics.sln -c Release -p:EnableBridgeLab=true
cargo test --locked --manifest-path engine/Cargo.toml
node --test "tests/web/*.test.mjs"
dotnet run --project src/KunpengBridge.Preview -c Release -- --self-test
dotnet run --project src/KunpengBridge.Preview -c Release -- --test-output "$PWD/engine/target/release/bt-haptics-engine.exe"
dotnet run --project src/KunpengBridge.Preview -c Release -- --bench-feedback "$PWD/engine/target/release/bt-haptics-engine.exe"
~~~

最后两项会让心跳过期，出现 Missing or stale bridge feedback 后应看到 PASS。`--test-output` 还会挂起所属 Rust worker 约 1.2 秒，验证回执超过 1000ms 未刷新时以 stopped responding 失败、保持该主错误并终止卡住的 worker。`--bench-feedback` 以 250Hz 目标节拍发送，每帧等待“该次 Send 的请求序号被 worker 处理并回显”，做 3 秒 dry-run 串行往返测量，输出一行 `BRIDGE_BENCH ...`（`ack_roundtrip` 与 `send_period` 的 n、p50/p95/p99/max，单位微秒）。本机 2026-12-14 修正请求序号回执后的两次测量为 `frames=647 elapsed_ms=3001 ack_roundtrip_p50_us=2442 p95_us=4478 p99_us=4988 max_us=5067 send_period_p50_us=4000 p95_us=8479 p99_us=8989 max_us=9069` 和 `frames=658 elapsed_ms=3002 ack_roundtrip_p50_us=2344 p95_us=4492 p99_us=4994 max_us=5348 send_period_p50_us=4000 p95_us=8494 p99_us=8994 max_us=9348`；worker 活动时启用 1ms 计时器粒度（退出时恢复）。这是未走 HID 的软件回执往返，不是实体手柄写延迟，也不能外推正式循环的吞吐。此前把 worker 每轮自增序号当作请求回执得到的 `2210µs` 等数字无效，已废弃。原生模式每秒的 `INPUT_RATE` 现在附带 `loop_period_*_us`；真实 HID 写入的 `PERF hid_write count=... p50_le_us=... p95_le_us=... p99_le_us=... max_us=...` 由 Rust 在 worker 退出时经 Preview 透传到宿主日志，仍需真机验收。使用新的空目标目录生成本机预览并测试。两个打包脚本都会调用 tools/build-engine.ps1，统一 Rust 源码路径并检查本机目录残留。

~~~powershell
./third_party/libviiper/Build.ps1 -GoExe C:/toolchain/go/bin/go.exe -ClangExe C:/toolchain/llvm-mingw/bin/clang.exe
./tools/package-bridge-web-lab.ps1 -ViiperDll "$PWD/third_party/libviiper/out/libVIIPER.dll" -OutputName bridge-web-lab-v2
./tools/test-ds-loopback.ps1 -Candidate artifacts/bridge-web-lab-v2 -TestWorkerStall
~~~

开发源码包用 python tools/bridge_source.py artifacts/open-bridge-v2-source.zip 生成。在 Git 工作树中运行时，源码清单来自 `git ls-files --cached`；打包会写入包内的 `SOURCE-MANIFEST.txt`，所以解压后没有 `.git` 的源码目录也能按该清单重建（桥接源码包与公开版源码包都支持）。本地未跟踪文件不会进入包中。省略历史二进制与 Go 原始模块缓存，自带 VIIPER 上游源码、补丁和编译 DLL 及测试所需的依赖源码。首次恢复 .NET 与 Rust 依赖仍需网络或本地缓存。纯音频包由 `tools/publish.ps1 -AudioOnly` 独立生成。开发构建仅供本机测试。

## 真机验收顺序

1. 先用 USB 数据线，只连一台鲲鹏 70 6D，拔掉接收器，切 XInput，退出北通智控和其它映射工具。先确认发现、输出接口和输入槽，记录 PID 与实际连接方式。先不启用隔离。
2. 低强度逐侧核对肩、握把和扳机，停止后确认归零。用游戏声音比较连续模式过滤开关、节奏与自适应模式，检查拔线后的错误提示。
3. 已有可用 UDE 时再进行原生桥接。逐项核对虚拟按键、双摇杆、触摸、体感六轴、游戏波形、左右阻力和停止释放。保留原始数据与对应动作，校准符号和比例。
4. 最后单独验证隔离、正常停止、进程意外退出、名单恢复及实体手柄重新可用。改用接收器后重复前述操作。干净 Windows 验收另行记录。

## 发布阻断（未闭环）

以下事项不因本次代码修复而改变，也不能由本机测试证明：

- 2026-12-15 已从 `main`、`release/1.3.0-rc.2-public`、`codex/open-bridge` 的全部分支历史与对象库移除 7 个旧运行文件，并 force-with-lease 同步 origin；无 tag，查询时无 GitHub Release。原权利人的授权与源码归属仍未证明——移除不等于许可，旧副本、外部镜像和平台缓存也无法由本仓库保证。详见[历史清理记录](history-cleanup-2026-12-15.md)。
- 旧 EXE 的授权与源码归属仍未证明（见[二进制库存](binary-inventory.md)）。本次历史清理只是移除仓库副本，不是许可；公开分发前不得重新引入旧二进制，也不能用本文件的独立实现替代授权或归属判断。
- 隔离、体感轴序/比例/采样率、实体 HID 写入延迟等仍需真机验收；`--bench-feedback`、`INPUT_RATE` 的循环分位数和 `PERF hid_write` 只提供可复跑的测量入口，不等于真机通过。
