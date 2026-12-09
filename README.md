# BT-Haptics

Windows x64 兼容北通手柄的音频触觉社区工具。双击 `BT-Haptics.exe` 后会启动本地回环服务，并自动打开浏览器配置页；没有 WPF 桌面管理窗口。

> BT-Haptics 是非官方开源社区项目，与北通官方无隶属关系。北通、鲲鹏、盘古等名称仅用于说明兼容设备；相关商标与产品图片权利归原权利方所有，本项目不将北通商标用作项目标识。

## 运行

双击项目根目录的 [BT-Haptics.exe](BT-Haptics.exe)，浏览器将打开以下地址。

```text
http://127.0.0.1:18821/release/
```

- 服务只监听 `127.0.0.1`，不开放局域网访问。
- 右下角托盘可重新打开配置页或退出服务；关闭浏览器不会停止触觉会话。
- 重复启动 EXE 只会唤醒已运行实例并打开配置页。
- 端口被占用时会提示失败，可改用其他端口：

```powershell
.\BT-Haptics.exe --port 18822
```

也可以在 EXE 同目录放置 `BT-Haptics.ini`：

```ini
[Runtime]
Port=18821
```

其他参数：

```powershell
.\BT-Haptics.exe --no-browser
.\BT-Haptics.exe --startup
```

## 功能

- 北通鲲鹏/盘古设备扫描、型号识别与能力展示。
- 肩键、握把、扳机六通道强度、灵敏度、门限和频率曲线。
- 音频对白抑制、背景音乐策略、播放设备增益。
- 预设保存、重命名、删除、导入和导出，兼容旧版 JSON。
- DualSense 虚拟手柄兼容及 HidHide、USB/IP 驱动管理。
- 实时音频输入与六通道输出电平。
- Windows 启动项与托盘生命周期。

未连接手柄时，首页显示演示机型的产品照片。点击「试调触觉」直接进入参数区，或连接兼容手柄后点击「重新检测」。演示改动只在当前页面预览，设备输出与保存均禁用。

「触觉调节」「预设管理」「驱动与设置」分别打开独立视图，切换视图会保留本页尚未保存的调节。浏览器前进和返回会同步切换视图。

音频触觉的扳机页支持 LT／RT 跟随共用设置、独立调节、左右复制和实时输出电平。线性振动、可调生效行程和力反馈的选项按设备能力展示。「扳机方案」可选择三档强度或套用现有预设中的扳机参数，保存后生效。独立调节沿用现有北通输出协议。 [DfoVibration 的设计参考](https://github.com/baiz13166-commits/DfoVibration-Xbox-Trigger/blob/xbox-trigger-background/CHANGELOG.md)

## 构建

开发机需要 .NET 8 SDK、Rustup 的 Windows x64 MSVC 工具链，以及 Visual Studio 的 C++ Build Tools 和 Windows SDK。MSBuild 会调用 Cargo 并把 Rust 引擎嵌入发布程序。

```powershell
dotnet build .\BT-Haptics.sln -c Release
dotnet run --project .\src\BT-Haptics.Web\BT-Haptics.Web.csproj
```

运行发布脚本，将自包含的 Windows x64 EXE 更新到项目根目录。

```powershell
.\tools\publish.ps1
```

HTML、CSS、JavaScript、Rust 引擎和原生兼容组件均内嵌在 EXE 中。运行所需的引擎文件会按哈希释放到 `%LOCALAPPDATA%\BT-Haptics`。

## 界面语言

WebUI 的红白产品语言参考北通官网与北通游戏厅，但项目使用独立的 BT-Haptics Community 标识，不使用北通官方 Logo 或标语。设计 token 与组件规范记录在 [DESIGN.md](DESIGN.md)，产品图来源与权利说明见 [product-images.md](docs/product-images.md)。

## 项目结构

```text
BT-Haptics/
├── BT-Haptics.exe              Windows 启动入口
├── BT-Haptics.sln              当前版解决方案
├── src/
│   ├── BT-Haptics.Web/         WebUI、托盘和本地服务
│   └── BT-Haptics.Core/        设备、会话、配置及原生兼容资源
├── engine/                     Rust 音频触觉引擎
├── tests/                      .NET 自动化测试
├── tools/                      发布和参考包检查工具
├── docs/                       协议分析与产品图来源
├── legacy/BT-Haptics.Wpf/      旧版 WPF 迁移参考
└── artifacts/preview/          本地界面与图标验证截图
```

| 功能 | 源码 |
| --- | --- |
| 本地服务、浏览器入口、托盘与启动参数 | [Launcher.cs](src/BT-Haptics.Web/Launcher.cs) |
| Web API 与静态资源 | [WebApi.cs](src/BT-Haptics.Web/WebApi.cs)、[index.html](src/BT-Haptics.Web/wwwroot/index.html) |
| 设备、配置、预设与数据兼容 | [StudioService.cs](src/BT-Haptics.Core/StudioService.cs)、[ProfileStore.cs](src/BT-Haptics.Core/ProfileStore.cs) |
| 音频会话与共享内存协议 | [HapticSession.Audio.cs](src/BT-Haptics.Core/HapticSession.Audio.cs) |
| DualSense 桥接会话 | [HapticSession.DualSense.cs](src/BT-Haptics.Core/HapticSession.DualSense.cs) |
| 驱动检测与安装 | [DriverManager.cs](src/BT-Haptics.Core/DriverManager.cs) |
| Rust 引擎、DSP 和 XInput | [win.rs](engine/src/win.rs)、[dsp.rs](engine/src/dsp.rs)、[protocol.rs](engine/src/protocol.rs) |

旧版 WPF 源码可单独构建，供迁移和界面对照。正常开发和发布使用根目录解决方案中的 WebUI 项目。 [旧版 WPF 项目](legacy/BT-Haptics.Wpf/BT-Haptics.csproj)

## 数据与兼容性

设置和日志存放在 `%LOCALAPPDATA%\BT-Haptics`。旧版 `<PID>.json`、`<PID>.dualsense.json` 和 `<PID>.presets.json` 可继续作为数据放入新目录；原版目录为 `%LOCALAPPDATA%\KP70Studio`。

音频模式会自动选择引擎。只启用音频握把且 XInput 能唯一识别手柄时使用 Rust；肩键、扳机、对白抑制、背景音乐策略和 DualSense 使用兼容引擎。

## 验证

```powershell
Push-Location .\engine
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
Pop-Location

dotnet build .\BT-Haptics.sln -c Release
dotnet test .\BT-Haptics.sln -c Release
```

当前环境没有实体手柄在线验收，真实肩键、握把、扳机、重连、驱动安装和虚拟设备创建仍需硬件环境联调。
