# BT-Haptics

> **公开候选请看 [公开版说明](docs/public-release.md)。** 默认构建不含旧兼容引擎、旧 DualSense 桥接或驱动。以下历史版功能仅用于说明开发背景，不视为公开候选的验收范围。

面向北通鲲鹏 70 6D 系列的 Windows 本地触觉控制台。通过浏览器调节左右肩部、握把和扳机，支持音频触觉、游戏方案、手柄检测与 DualSense 兼容模式。可用通道取决于手柄型号和连接方式。

![CI](https://github.com/Daiyimo/BT-Haptics/actions/workflows/ci.yml/badge.svg)
![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue)

非官方社区项目，按 GPL-3.0 许可证发布；随包第三方组件另有许可，详见 [第三方声明](THIRD_PARTY_NOTICES.md)。

## 开始使用

1. 在 Windows x64 上解压玩家包，双击 `BT-Haptics.exe`。程序自带 .NET 运行时，默认打开 [本地控制台](http://127.0.0.1:18821/release/)。
2. 没有手柄时，点击首页的「预览模式」。可切换六通道音频与 DS5 模拟反馈，选择方案或逐通道试调。预览不驱动手柄、不采集音频，也不保存参数。
3. 连接手柄后选择设备和音源。使用游戏方案时，先让游戏开始播放声音，确认进程后再启动音频触觉。内置 10 个方案，其中《影之刃零》使用 `PBZ.exe` 的音频，不代表已支持游戏原生反馈。
4. 如需虚拟 DualSense，请先在「驱动与设置」检查 HidHide 与 USB/IP。桥接、体感和游戏识别受设备、驱动及游戏支持情况影响。停止后请保持手柄连接，等待设备恢复。

服务只监听本机。关闭网页后程序仍在托盘运行，完全退出请使用托盘菜单。更换程序前请先退出正在运行的实例。本机配置保存在当前用户的本地应用数据目录下的 `BT-Haptics` 文件夹中。

## 从源码构建

在 Windows x64 上安装 .NET 8 SDK、Rust 1.95.0（MSVC，支持 Rust 2024）、Visual Studio C++ 构建工具和 Windows SDK。首次构建需要获取依赖。在源码根目录运行：

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
.\tools\publish.ps1 -Version 1.3.0-rc.2 -RuntimeVersion 8.0.34
```

公开发布产物位于 `artifacts/public-1.3.0-rc.2/`：`player/BT-Haptics.exe` 是单文件玩家包，同目录还包含玩家 ZIP、源码 ZIP 和 `SHA256SUMS.txt`。构建会自动编译 `engine` 下的 Rust 引擎，并嵌入网页与运行组件。无需 Node.js；Node.js 24 仅用于前端测试。

## 项目文档

- [架构说明](docs/architecture.md)：C# / Rust / WebUI 分层、关键不变量与前端模块
- [测试指南](docs/testing.md)：自动化命令、CI 与手工验收清单
- [兼容性](docs/compatibility.md)：系统、设备、音源与验证范围
- [发布流程](docs/release.md)：构建、检查与标签
- [二进制库存](docs/binary-inventory.md)：随包组件版本、哈希与授权状态
- [参与贡献](CONTRIBUTING.md)
- [安全策略](SECURITY.md)

## 组件声明

BT-Haptics 是非官方社区项目。产品名称及图片用于识别兼容设备，相关权利归各自权利人。部分游戏方案使用北通 PC 方案的震动档位，《影之刃零》的音频调校借鉴了 Fusion-XHaptics。

`src/BT-Haptics.Core/Native` 包含兼容引擎、虚拟手柄桥接、libVIIPER、USB/IP 与 HidHide 安装程序、ONNX Runtime 和 Silero VAD 模型。ONNX Runtime 和 Silero VAD 的许可文本随组件提供。第三方组件与素材的授权各自独立，详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
