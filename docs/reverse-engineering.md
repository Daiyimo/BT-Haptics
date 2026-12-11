# KunpengHaptics 2.8.6 逆向分析

## 参考包

| 项目 | 结果 |
| --- | --- |
| 样本 | `KunpengHaptics-2.8.6.exe`，115,000,535 字节 |
| SHA-256 | `fb6491ea80b65388c14a6ccaf39ec1b78fce3723f39f61766955804316f17f7b` |
| 外层 | Windows x64 GUI apphost，Authenticode 状态为未签名 |
| .NET 包 | 单文件格式 6.0，包含 441 个托管程序集条目、5 个原生二进制条目和 2 个 JSON 配置条目 |
| 运行时 | 包内运行时配置记录 .NET 8.0.19 与 Windows Desktop 8.0.19 |
| 游戏手柄程序 | `AudioRumble.dll`，60,646,912 字节，入口为 `KP70Studio.App.Main` |
| 主程序集内容 | 7 个顶层业务类型、3 个 WPF BAML 页面、24 张设备图、2 个图标及 9 项单独内嵌资源 |

外层 apphost 中的标记在文件偏移 `7975480`，其前 8 个字节指向偏移 `114973569` 的清单。清单记录每项的文件名、类型、解压大小和包内位置。压缩项使用无 zlib 包头的 DEFLATE。逐项解压并计算哈希后可与 [reference-bundle.json](reference-bundle.json) 交叉验证。 [.NET 单文件条目格式](https://github.com/dotnet/runtime/blob/main/src/installer/managed/Microsoft.NET.HostModel/Bundle/FileEntry.cs)

使用 Python 3.10 或更高版本重新提取到空目录。

```powershell
python .\tools\inspect_reference.py ..\BT-Haptics-reference\KunpengHaptics-2.8.6.exe `
  --extract .\artifacts\reference --manifest .\artifacts\reference-bundle.json
```

托管代码使用 ILSpy 9.1 反编译。设备记录的构造函数额外与 IL 对照以恢复产品映射。BAML 用于核对控件、事件、初始状态和参数范围，新项目使用可编辑的 XAML。外层调试目录指向 Microsoft apphost 的 PDB，两个业务原生 EXE 只包含各自的 PDB 标识和文件名。符号和源码随参考样本缺失。 [ILSpy 9.1](https://www.nuget.org/packages/ilspycmd/9.1.0.7988)

## 执行路径

- **设备发现**。启动后运行 `KP70HapticsEngine.exe --devices`，解析以制表符分隔的 `DEVICE, PID, transport, access, input, path, shoulders` 七列，也接受参考程序支持的第八列。应用按设备接口去重并在接收器重连后复查。厂商 ID 为 `20BC`。PID 和接口可访问性共同决定肩键、握把、线性扳机或 DualSense 模式的可用性。
- **音频触觉**。原生引擎通过 WASAPI 捕获默认播放设备并计算触觉输出。配置按左右肩键、左右握把、左右扳机排列，包含幅度、灵敏度、门限和频率曲线。Silero VAD 和 ONNX Runtime 用于对白检测。设备扫描和控制走 SetupAPI、HID 与 XInput。参考引擎字符串和导入表中可见播放端点重连、对白失败回退和 HID 报告状态。
- **DualSense 兼容**。桥接程序使用 libVIIPER 创建虚拟 USB 手柄，并通过 USB/IP 与 HidHide 完成虚拟设备连接和物理输入隔离。应用设置四路输出强度、开关及扳机和体感权限，监视启动、隔离和恢复事件。原生程序负责实际控制报告。
- **配置和交互**。应用选项按 Windows 用户持久化。产品配置、DualSense 配置及预设以 PID 区分。预设导入支持旧数组和版本为 `1` 的预设包。默认键盘组合键为 Ctrl + Shift + F9，手柄组合键判定为连续按住 450 ms 后松开。切换模式时等待当前工作进程释放设备，再按配置播放震动提示。

## 音频引擎协议

启动参数为 `--studio-calibration <映射名> <父进程 PID> <十六进制设备 PID> <接口路径>`。父进程创建长度为 1552 字节的映射 `KP70Studio_<GUID>`、同名加 `_lock` 的互斥体和加 `_stop` 的手动复位事件。设置以小端 32 位整数写入。

| 字节偏移 | 内容 |
| --- | --- |
| 0–35 | 传动组启用标记、默认扳机参数、保留位及按住时输出标记 |
| 36–299 | 六个 44 字节通道块，每块为强度、灵敏度、阈值、曲线标记和七个频段值 |
| 300–323 | 六个按住时输出标记，左右肩键和扳机使用组设置 |
| 324–355 | 左右扳机的基础阻力、反冲强度、起点和频率，各参数先左后右 |
| 356–363 | 对白抑制强度、背景音乐抑制与低延迟标志 |
| 364–1539 | 六个 196 字节曲线点块，每块为点数及最多 24 组坐标，坐标比例为 10,000 |
| 1540–1543 | 留给原生进程的区域，由重建的配置写入器跳过 |
| 1544–1551 | 播放端点代数及输入增益 dB |

引擎输出 `READY` 表示启动。 `AUDIO_ENDPOINT` 报告端点代数、标识和名称。 `STUDIO` 后跟 10 个整数，依次是手柄绑定、音频输入电平、左右肩键、左右握把、左右扳机电平、左右扳机状态。另有 `AUDIO_RECONNECT`、`DIALOGUE_UNAVAILABLE` 和 `CONTROL` 错误信息。结束时父进程置位停止事件并等待原生进程退出。

Rust 引擎每秒额外报告 `OUTPUT_RATE <Hz>`，以该窗口成功的 XInput 输出调用数除以实际耗时计算。未变的输出会去重，失败的调用不计数；此统计不表示硬件 USB 回报率。兼容组件没有对应的报告，前端不以 `STUDIO` 状态行的频率代替。测量超过三秒未更新或音频重连后失效。

## 六通道节奏与静音测试（2026-12-11）

新增 Rust `--studio-calibration … --native-rhythm` 路径，复用原来的映射布局，直接控制已验证的 KP70C 系列；连续音量模式继续使用原来的引擎选择。频率曲线仍按六通道读取，快包络与慢基线的差值触发短脉冲，时间参数按实际采样率计算。合成持续音与 200 BPM 鼓点回归用于验证退振和节奏间隔，并不代替机械延迟测量。

静音测试入口为 `--motor-test <path> <PID> <channel>`。以下为既有兼容组件使用的临时输出命令，所有报告填充到 64 字节；在打开指定路径后核对 VID/PID、HID usage `FF:03` 与输出长度，不更改固件或保存配置。

| 输出 | 报告前缀及参数 | 核对位置 |
| --- | --- | --- |
| 肩键 | `02 76 01 04/05 <level>` | 兼容组件 RVA `F817`，发送点 `F852` |
| 握把 | `02 16 <left> <right> 00 00` | 官方 `kp70c.js` 的 `_setVibrate`；兼容组件 RVA `10198` |
| 力反馈扳机 | `02 56 <side> 02 <start> <force> <force> <frequency>` | 兼容组件 RVA `FDD4`–`FE12` |
| 停止扳机 | `02 56 <side> 00 …` | 兼容组件 RVA `FE9C`–`FEB0` |

肩键／握把变更至少间隔 10 ms，扳机至少 20 ms；零输出立即下发。停止、捕获重连和正常退出均发送清零。`OUTPUT_RATE` 在此路径统计各报告成功发送数之和，界面称「触觉指令发送率」，不冒充硬件输入回报率或马达刷新率。静音测试使用两个 130 ms 脉冲，中间 100 ms 安静间隔，不调用音频播放 API。

用户提供的北通客户端 `20261202.asar` 中，`kp70c.js` 同时解析映射前与映射后的按键。`02 25` 响应的第 2–11 字节是映射前的六个轴字节与四个按键字节，M1–M6 位于按键区的位 16–21。第 12 字节起是映射后的游戏输出。原生示意图使用前一个区块绘制普通按键与 M 键，游戏输入列表使用浏览器的 Gamepad API。

直接查询超时后，读取器补发北通 USB 客户端的状态查询 `02 21 00 10` 并重试 `02 25`。读取使用 HID 描述符声明的输入长度，核对接口 VID/PID、usage `FF:03` 和 64 字节输出长度。每次查询均以独立 OVERLAPPED 执行，超时会取消并等待 I/O 结束。映射前后的数据分流已通过自动化验证，实机查询仍待 USB 与接收器验收。

后续 Windows 实机验证已通过真实 WASAPI 捕获、原生 HID 身份检查、六通道 IPC、状态回报和停止流程，验证时六通道强度均为零、不播放音频；另在接收器上完成六个静音通道命令的短测。触感质量和音乐节拍的机械同步仍需用户持机比较。

## DualSense 桥接协议

启动参数为 `<映射名> <父进程 PID> <十六进制设备 PID> <接口路径> --share-buttons --motion-settings`。桥接入口使用 `Local\AudioRumble-DS-<GUID>` 的 32 字节映射。应用保留参考版的 `Local\KunpengDS5.Control` 互斥体以协调桥接和驱动操作。

| 字节偏移 | 内容 |
| --- | --- |
| 0 | 父进程设置停止请求 |
| 4、8、12、16 | 左肩、右肩、左握把、右握把增益。禁用时写 0 |
| 20 | 扳机相关输出标记 |
| 24 | 桥接写入的共享按钮状态 |
| 28 | 体感配置标记 |

标准输出中 `ISOLATING` 表示物理接口隔离，`READY …` 表示可用，`USB_RESTORING` 表示恢复物理设备，`AUDIO_WARNING …` 表示音频问题。桥接二进制包含额外的测试和虚拟手柄模式字符串，重建的 WPF 前端使用上面的 DualSense 会话入口。

运行期间桥接每秒输出 `INPUT_RATE elapsed_ms=… xinput_reads=… state_changes=… ds_writes=… ds_stick_changes=… max_poll_gap_us=…`。侧栏的虚拟手柄刷新率取 `ds_writes * 1000 / elapsed_ms`，表示发送给虚拟 DualSense 的输入报告频率；不将 XInput 轮询次数或实体触觉输出与它混用。超过三秒无报告则不再显示旧读数。

## 原生资源和来源

| 文件 | 已识别内容 |
| --- | --- |
| `KP70HapticsEngine.exe` | x64，583,168 字节，PE 入口 RVA `0x131d0`。音频环回、检测和输出引擎 |
| `KunpengBridge.exe` | x64，1,144,320 字节，PE 入口 RVA `0x2f9a0`。虚拟手柄桥接与物理控制 |
| `libVIIPER.dll` | x64，3,868,888 字节，有 `GetVIIPERASBPatchVersion`、`NewUSBServerASBLoopback` 和 DualSense ASB 扩展，参考包中缺少该补丁的对应源码标识 |
| `onnxruntime.dll`、`silero_vad.onnx` | 推理库和模型。参考包提供两份许可证文本，已随资源保留 |
| `UsbIpSetup.exe` | USB/IP 0.9.8.1，Cloudyne Systems 签名有效 |
| `HidHideSetup.exe` | HidHide 1.5.230，Nefarius Software Solutions 签名有效 |

参考原生可执行文件继续为兼容模式提供 DSP、专用 HID 报告和 DualSense 桥接。独立 Rust 引擎已接管符合条件的 XInput 握把音频会话，使用相同的 1552 字节配置、停止事件及状态行协议，并实现独立的滤波和包络算法。 [原生资源细节](reference-resources.json) · [Rust 工作进程](../engine/src/win.rs)

上游项目提供 USB/IP、HidHide 和 libVIIPER 的代码。libVIIPER 上游文档标明库使用 GPL-3.0。参考包中 ASB 修改版与特定上游提交的对应关系还有待核对。 [USB/IP 0.9.8.1](https://github.com/vadimgrn/usbip-win2/releases/tag/v.0.9.8.1) · [HidHide 1.5.230](https://github.com/nefarius/HidHide/releases/tag/v1.5.230.0) · [VIIPER 库及许可](https://alia5.github.io/VIIPER/stable/getting-started/installation/)

## 初期验证记录（2026-12-09 至 2026-12-10）

以下保留初期构建和无手柄环境的验证记录。2026-12-11 已进行本页六通道章节所述的实机联调；最新自动化结果与尚未通过的物理 M 键验收见 [变更日志](../CHANGELOG.md#2026-12-11)。

在 Windows 11 x64 上构建并发布，编译 0 警告、0 错误。发布版正常启动并释放五项引擎文件，逐项哈希与参考资源一致。

用模拟扫描输出与参考程序集对照，58 条设备结果一致。对握把专用、带肩键、线性扳机三种设备，1552 字节音频参数以及序列化的设备 JSON 均一致。两种 DualSense 设备的 32 字节映射和停止标记一致，手柄组合键的短按和按住后松开行为也通过验证。

Rust 重构版通过 7 项单元测试。使用关闭实体输出的运行参数，验证了实际 WASAPI 播放端点、输入与握把电平回报、配置兼容性判断和停止事件。发布版启动时解包的 Rust 工作者与 Cargo 构建产物逐字节一致。

实物手柄扫描返回空列表。实体肩键、握把、扳机、重连、驱动安装和虚拟设备创建仍待硬件环境联调。

归档的 WPF 应用包含一个渲染入口，可在离线状态生成历史界面预览。

```powershell
$preview = Join-Path $PWD 'artifacts\wpf-preview.png'
dotnet run --project .\legacy\BT-Haptics.Wpf\BT-Haptics.csproj -c Release -- --preview $preview devices
```

页面参数支持 `devices`、`20`、`70`、`70a`、`40e`、`ds70`、`appsettings`、`shortcuts` 和 `tuning`，主题参数可选 `red`、`dark` 或 `light`。当前版入口为根目录的 [BT-Haptics.exe](../BT-Haptics.exe)。
