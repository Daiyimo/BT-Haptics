# BT-Haptics

**北通鲲鹏系列的 Windows 本地触觉控制台。** 在鲲鹏 70 6D 上，你可以把握把留给游戏原生震动，让左右肩键跟随短促的打击声，再给扳机加上反冲。

**[下载 Windows x64 完整版](https://github.com/Daiyimo/BT-Haptics/releases)**

[首次使用](docs/getting-started.md) · [机型支持](docs/compatibility.md) · [游戏预设](docs/haptics.md#减少配乐和对白误震) · [调试指南](docs/diagnostics.md)

![CI](https://github.com/Daiyimo/BT-Haptics/actions/workflows/ci.yml/badge.svg)
![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue)

![BT-Haptics 控制台同时接入鲲鹏 70 6D 和鲲鹏 50，右侧显示音频输入及左右肩键、握把、扳机的六路输出](docs/images/dashboard.png)

*截图取自 v1.3.0-rc.10 完整版，设备和会话数据为模拟示例。多台手柄可分别保存配置，同一时间向一台输出。*

## 开始使用

在 Windows 11 x64 上双击下载的 EXE，浏览器会打开本地控制台。选中手柄后，直接进入[手柄测试](docs/diagnostics.md#按键与摇杆测试)确认输入。想先看看效果？没接手柄也能[用自己的 WAV 试算六路反馈](docs/haptics.md#用声音试算六路反馈)。

- **游戏已有震动**　支持独立通道的型号可用[混合震动](docs/haptics.md#保留游戏原生震动)，握把交给游戏，其他部位跟随音效。
- **配乐或对白引起误震**　试试[音效优先与人声过滤](docs/haptics.md#减少配乐和对白误震)。游戏中可以直接换预设，沿用当前音源。
- **想用 DualSense 模式**　完整版支持[虚拟手柄与实体输入隔离](docs/getting-started.md#启用-dualsense-兼容)，可对照[摇杆曲线和实时输入](docs/diagnostics.md#摇杆和扳机调校)。

## 六路输出诊断

启动音频触觉，在「实时触觉状态」展开诊断面板。图中右扳机已触发 11 次反冲，左扳机仍在「等待按下」。这时可以先按住 LT 复测，无需调高所有通道的强度。

![六路输出诊断分别显示左右肩键、握把和扳机的趋势、峰值、触发原因与次数](docs/images/channel-diagnostics.png)

[输出排查](docs/diagnostics.md#六路输出诊断) · [背键映射](docs/diagnostics.md#按键与摇杆测试) · [刷新率说明](docs/diagnostics.md#运行诊断) · [独立调节](docs/haptics.md#把冲击和余震分开调)

## 项目文档

[架构](docs/architecture.md) · [测试](docs/testing.md) · [发布](docs/release.md) · [组件](docs/binary-inventory.md) · [贡献](CONTRIBUTING.md) · [安全](SECURITY.md)

<details>
<summary>从源码构建</summary>

在 Windows 11 x64 上安装 .NET 10 SDK（10.0.405，版本由 `global.json` 指定）、Rust 1.100.0（MSVC，支持 Rust 2024）、Node.js 24（仅前端测试）、Visual Studio C++ 构建工具和 Windows SDK。重建桥接 DLL 另需 Go 1.26.12 与 LLVM-MinGW 20260826。首次构建需要获取依赖。在源码根目录运行以下命令。

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
.\tools\publish.ps1 -ViiperDll .\.tools\libviiper-out\libVIIPER.dll -InstallRoot
```

先按[桥接 DLL 构建说明](third_party/libviiper/README.md)生成 libVIIPER.dll。脚本默认查找上面示例中的路径，缺少组件会停止构建。完整版输出到 `artifacts/local-<版本>/player/BT-Haptics.exe`。使用 PowerShell 7 的 `-InstallRoot` 选项会在构建成功后替换根目录 EXE，需要对仓库的父目录有写权限。受限目录下请按[桌面启动测试](docs/testing.md)验证托盘和浏览器。

如需单独构建纯音频 ZIP，使用 `./tools/publish.ps1 -AudioOnly`。该选项不会替换根目录 EXE。分发所需的源码、许可证、校验和与完整发布命令见[发布流程](docs/release.md)。

</details>

BT-Haptics 是非官方社区项目，自有代码采用 [GPL-3.0-only](LICENSE)。游戏预设参考玩家贡献，由维护者自行调校。随包组件、预设与图片说明见[第三方声明](THIRD_PARTY_NOTICES.md)。
