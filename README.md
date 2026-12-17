# BT-Haptics

北通鲲鹏 70 6D 的 Windows 本地网页驱动。可同时连接多台手柄，在左侧「设备接入」选择当前输出目标。完整版在同一个 EXE 中提供六通道触觉调节、预设管理、原生与 DS 手柄测试，以及 DualSense 模拟。虚拟手柄仅在你点击启动后创建。

**[GitHub Releases](https://github.com/Daiyimo/BT-Haptics/releases)** 提供下载。请核对版本说明，选择含 DualSense 桥接的单文件版。单独生成的纯音频 ZIP 不含桥接。

![CI](https://github.com/Daiyimo/BT-Haptics/actions/workflows/ci.yml/badge.svg)
![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue)

非官方社区项目，按 GPL-3.0 许可证发布；随包第三方组件另有许可，详见 [第三方声明](THIRD_PARTY_NOTICES.md)。

## 开始使用

1. 在 Windows 11 x64 上双击 BT-Haptics.exe，托盘会出现手柄图标，默认浏览器自动打开本地控制台。再次双击同一版本或从托盘选择“打开配置页面”可重新进入。切换版本前请先停止会话，从托盘退出旧实例。
2. 尚未连接手柄时可使用首页的预览模式。接入后选择设备和音源，优先使用节奏脉冲。自适应游戏触觉需要先选择有声音的游戏进程。
3. 配置存放在 %LOCALAPPDATA%\BT-Haptics-Public。触觉参数的“恢复备份”只载入上一版，保存后生效。预设管理中的“恢复备份”会在确认后替换列表。
4. 要模拟 DS，请选择需要映射的鲲鹏 70 6D，切换到 XInput，打开「触觉调节 → DualSense 兼容」。在「环境与设置」检查 usbip-win2 UDE，确认只有一个 USB/IP 控制器已启用。点击「启动 DualSense 兼容」，就绪后前往「手柄测试 → DS 兼容测试」按键确认。默认保留实体手柄，部分游戏可能收到双份输入。程序不会自动安装驱动。
5. 关闭网页后服务仍在托盘运行。从托盘选择「退出」时，程序会先请求停止 DS 会话并等候清理。隔离模式与恢复步骤见[桥接说明](docs/open-bridge.md)。

### 触觉与手柄测试

- 星闪接收器或 USB 接入后，每张设备卡片独立显示 Windows 实收的 HID 输入回报率（Hz）。静止时上报可能减少。输入接口不可读时会标明「暂不可测」。测试页的页面采样率（FPS）取自浏览器画面刷新，和设备回报率分开统计。
- 节奏模式按左右声道分配肩键、握把和扳机。肩键响应短音，握把保留低频余震，扳机轻量回弹。旧参数保留，可通过「恢复默认」试用新的六路配置，保存后生效。机械马达的细节和响应速度受硬件限制。
- 原生测试图显示 M1–M6 物理输入，「按键检查」显示映射后游戏收到的按键。浏览器只显示通用 Xbox 名称时，请从「测试设备」手动选择并按键核对。
- 同时只运行一个输出会话。DS 兼容与连续握把模式需要唯一匹配的 XInput 输入。多台设备使用相同 PID 时，可按设备分别做原生测试，启动 DS 前需断开相同 PID 的其他设备。DS 兼容面向 Windows 游戏，不提供 PS5 主机连接。

本地服务每次启动都会生成访问令牌，只有启动器打开的页面才能调用配置接口。请勿分享带 `#bth-token=` 的地址；令牌保存在配置目录的 `api-token.txt`，详见[安全策略](SECURITY.md)。

### 高级调节与预览

- 在「自适应游戏触觉 → 效果混合与方向」独立调节冲击、低频余震、反冲、阻力和左右分离，可启用随力度变化的反冲频率。六路输出诊断显示门控后的指令、短时峰值和触发次数。
- 「预览模式 → 自适应引擎」用合成声音运行自适应算法。可选当前参数或游戏方案，试用背景声中快速换侧、连续短击、渐强及突然静音。计算使用 0 dB，视为已按住相关按键，不打开设备。显示的是硬件扳机力度缩放前的指令。
- 实验性赛车遥测需要在同一台电脑的《极限竞速：地平线 5》开启 Data Out，目标设为 `127.0.0.1`，UDP 端口设为 `5300`。在响应方式中选择「地平线 5 · 本机遥测」并启动。仅在此模式运行时监听。原有地平线游戏方案继续使用音频。
- 完整版「DualSense 兼容 → 摇杆响应曲线」可设置内外死区、反死区、输出上限、平滑和三控制点曲线。默认关闭，仅在下一次启动桥接时应用。静态试算不含时间平滑，原生输入不会改变。

## 从源码构建

在 Windows 11 x64 上安装 .NET 10 SDK（10.0.405，版本由 `global.json` 指定）、Rust 1.100.0（MSVC，支持 Rust 2024）、Node.js 24（仅前端测试）、Visual Studio C++ 构建工具和 Windows SDK。重建桥接 DLL 另需 Go 1.26.12 与 LLVM-MinGW 20260826。首次构建需要获取依赖。在源码根目录运行：

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
.\tools\publish.ps1 -ViiperDll .\.tools\libviiper-out\libVIIPER.dll -InstallRoot
```

先按[桥接 DLL 构建说明](third_party/libviiper/README.md)生成 libVIIPER.dll。脚本默认查找上面示例中的路径，缺少组件会停止构建。完整版输出到 `artifacts/local-<版本>/player/BT-Haptics.exe`。使用 PowerShell 7 的 `-InstallRoot` 选项会在构建成功后替换根目录 EXE，需要对仓库的父目录有写权限。受限目录下请按[桌面启动测试](docs/testing.md)验证托盘和浏览器。

如需单独构建纯音频 ZIP，使用 `./tools/publish.ps1 -AudioOnly`。该选项不会替换根目录 EXE。分发所需的源码、许可证、校验和与完整发布命令见[发布流程](docs/release.md)。

## 项目文档

- [架构说明](docs/architecture.md)：C# / Rust / WebUI 分层、关键不变量与前端模块
- [测试指南](docs/testing.md)：自动化命令、CI 与手工验收清单
- [兼容性](docs/compatibility.md)：系统、设备、音源与验证范围
- [发布流程](docs/release.md)：构建、检查与标签
- [二进制库存](docs/binary-inventory.md)：随包组件版本、哈希与授权状态
- [参与贡献](CONTRIBUTING.md)
- [安全策略](SECURITY.md)

## 组件声明

候选包使用社区预设和维护者确认可分发的两张测试图。首页沿用 706D 测试图，程序、托盘和网页共用 main 的手柄图标 tray.ico。原有 JPG 和旧 favicon.svg 未随包分发。普通版和桥接预览都不含旧引擎、驱动安装程序和厂商档位。范围见[第三方声明](THIRD_PARTY_NOTICES.md)。
