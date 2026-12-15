# BT-Haptics

> [开源桥接实验与反编译核对记录](docs/open-bridge.md) · 当前分支已禁用旧二进制打包。实验功能需单独构建。

> **公开候选请看 [公开版说明](docs/public-release.md)。** 默认构建不含旧兼容引擎、旧 DualSense 桥接或驱动。公开版与桥接预览分别构建。

面向北通鲲鹏 70 6D 系列的 Windows 本地触觉控制台。通过浏览器调节左右肩部、握把和扳机，支持音频触觉、游戏方案和手柄检测。DualSense 兼容仅在独立桥接预览中开放。可用通道取决于手柄型号和连接方式。

![CI](https://github.com/Daiyimo/BT-Haptics/actions/workflows/ci.yml/badge.svg)
![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue)

非官方社区项目，按 GPL-3.0 许可证发布；随包第三方组件另有许可，详见 [第三方声明](THIRD_PARTY_NOTICES.md)。

## 开始使用

1. 解压 Windows x64 玩家包，双击 BT-Haptics.exe，打开[本地控制台](http://127.0.0.1:18821/release/)。已有托盘实例时请先退出。
2. 尚未连接手柄时可使用首页的预览模式。接入后选择设备和音源，优先使用节奏脉冲。自适应游戏触觉需要先选择有声音的游戏进程。
3. 配置存放在 %LOCALAPPDATA%\BT-Haptics-Public。触觉参数的“恢复备份”只载入上一版，保存后生效。预设管理中的“恢复备份”会在确认后替换列表。
4. 关闭网页后服务仍在托盘运行。实验版虚拟手柄入口、驱动前提和退出恢复见[桥接实验](docs/open-bridge.md)。

## 从源码构建

在 Windows x64 上安装 .NET 8 SDK、Rust 1.95.0（MSVC，支持 Rust 2024）、Visual Studio C++ 构建工具和 Windows SDK。首次构建需要获取依赖。在源码根目录运行：

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
.\tools\publish.ps1
```

公开发布产物位于 `artifacts/public-1.3.0-rc.4/`：`player/BT-Haptics.exe` 是单文件玩家包，同目录还包含玩家 ZIP、源码 ZIP 和 `SHA256SUMS.txt`。构建会自动编译 `engine` 下的 Rust 引擎，并嵌入网页与运行组件。无需 Node.js；Node.js 24 仅用于前端测试。

## 项目文档

- [架构说明](docs/architecture.md)：C# / Rust / WebUI 分层、关键不变量与前端模块
- [测试指南](docs/testing.md)：自动化命令、CI 与手工验收清单
- [兼容性](docs/compatibility.md)：系统、设备、音源与验证范围
- [发布流程](docs/release.md)：构建、检查与标签
- [二进制库存](docs/binary-inventory.md)：随包组件版本、哈希与授权状态
- [参与贡献](CONTRIBUTING.md)
- [安全策略](SECURITY.md)

## 组件声明

候选包使用社区预设和维护者确认可分发的两张测试图。首页沿用 706D 测试图，图标使用仓库中的通用手柄 SVG。原有 JPG 和旧 favicon 未随包分发。普通版和桥接预览都不含旧引擎、驱动安装程序和厂商档位。范围见[第三方声明](THIRD_PARTY_NOTICES.md)。
