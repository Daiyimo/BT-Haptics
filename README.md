# BT-Haptics

BT-Haptics 是适用于 Windows x64 的北通手柄触觉调节工具。它通过浏览器配置音频震动、扳机和预设，托盘负责打开配置页与退出服务。支持情况取决于手柄型号和连接方式。

## 快速开始

1. 双击发布版的 `BT-Haptics.exe`，浏览器会打开本地配置页，默认地址为 [127.0.0.1:18821/release/](http://127.0.0.1:18821/release/)。
2. 连接手柄或接收器，点击「重新检测」并选择设备。
3. 调好参数后保存，再启动音频震动或 DualSense 兼容。离线演示可直接试调，试调结果仅在页面中预览。

服务只监听本机回环地址。关闭浏览器后服务仍在托盘运行，可从托盘重新打开页面或退出。停止 DualSense 兼容后，请保持实体手柄连接，直到设备恢复流程结束。

如果默认端口被占用，可通过参数指定其他端口。也可在 EXE 同目录创建 `BT-Haptics.ini`，在 `[Runtime]` 下设置 `Port=18822`。

| 启动参数 | 用途 |
| --- | --- |
| `--port 18822` | 本次运行使用指定端口 |
| `--no-browser` | 启动服务并驻留托盘 |
| `--startup` | 随 Windows 登录启动并驻留托盘 |

## 主要功能

- 按设备能力调节左右肩键、握把和扳机的强度、灵敏度、门限和频率曲线。运行时可查看输入电平与各通道输出。
- LT 和 RT 可跟随共用参数，也可独立调整与左右复制。线性振动、行程和力反馈选项按设备能力显示。
- 支持播放设备增益、对白抑制及背景音乐抑制。只启用握把音频触觉、关闭附加音频处理且能通过 XInput 唯一识别设备时优先使用 Rust 引擎，其余模式由兼容组件处理。
- 支持保存、重命名、删除、导入和导出预设，兼容旧版 JSON。其他窗口修改配置或预设后，基于旧版本的保存会提示冲突。
- 支持符合条件的设备创建虚拟 DualSense。使用前请在「驱动与设置」检查 HidHide 和 USB/IP 是否就绪。

## 构建与发布

在 Windows x64 开发机上安装 .NET 8 SDK、Rustup、MSVC C++ Build Tools 和 Windows SDK。项目使用 Rust stable 的 Windows MSVC 工具链，构建时由 MSBuild 调用 Cargo。

```powershell
dotnet build .\BT-Haptics.sln -c Release
dotnet run --project .\src\BT-Haptics.Web\BT-Haptics.Web.csproj -c Release
```

从源码生成运行包时，先退出托盘中的现有实例，再运行发布脚本。

```powershell
.\tools\publish.ps1
```

脚本会在项目根目录生成自包含的 `BT-Haptics.exe`，其中包含 WebUI、Rust 引擎和原生兼容组件。发布版运行时无需另装 .NET SDK 或 Rust 工具链。根目录 EXE 由 Git 忽略。

## 项目结构

| 路径 | 内容 |
| --- | --- |
| [src/BT-Haptics.Web](src/BT-Haptics.Web) | WebUI、本地 API、Windows 托盘和启动入口 |
| [src/BT-Haptics.Core](src/BT-Haptics.Core) | 设备识别、配置、预设、会话控制及原生兼容资源 |
| [engine](engine) | Rust 音频触觉引擎 |
| [tests](tests) | .NET 自动化测试 |
| [tools](tools) | 发布和参考包检查工具 |
| [docs](docs) | 协议记录、兼容组件及产品图来源 |
| [legacy/BT-Haptics.Wpf](legacy/BT-Haptics.Wpf) | 可单独构建的旧版 WPF 迁移参考 |

配置和日志存放在 `%LOCALAPPDATA%\BT-Haptics`，原生资源也会按哈希解包到该目录。旧版 `%LOCALAPPDATA%\KP70Studio` 中的 `<PID>.json`、`<PID>.dualsense.json` 和 `<PID>.presets.json` 可在备份后复制到新目录。

## 验证

```powershell
dotnet test .\BT-Haptics.sln -c Release
Push-Location .\engine
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
Pop-Location
```

自动化验证覆盖配置与预设、会话控制和接口行为。实体手柄输出、驱动安装与设备恢复仍需实机验收。

## 项目与素材来源

BT-Haptics 是非官方社区项目。北通、鲲鹏、盘古等名称与产品图用于标识兼容设备。界面设计与素材来源见 [设计规范](DESIGN.md) 和 [产品图来源](docs/product-images.md)。

仓库包含从参考包取得的兼容引擎、桥接程序和第三方组件。原生资源的来源与随附许可证见 [兼容组件记录](docs/reverse-engineering.md#原生资源和来源)。项目源码目前未附项目级许可证。
