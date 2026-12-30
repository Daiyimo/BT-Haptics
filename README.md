# BT-Haptics

**北通鲲鹏系列与飞智 APEX 5 的 Windows 本地触觉控制台。** 接上手柄，播放游戏声音或音乐，一键启动音频震动。喜欢跟着节拍玩，或想突出游戏里的打击与余震，都能自己调。

**[下载 Windows x64 完整版](https://github.com/Daiyimo/BT-Haptics/releases)**

[首次使用](docs/getting-started.md) · [机型支持](docs/compatibility.md) · [游戏预设](docs/haptics.md#减少配乐和对白误震) · [调试指南](docs/diagnostics.md)

![CI](https://github.com/Daiyimo/BT-Haptics/actions/workflows/ci.yml/badge.svg)
![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue)

![rc.12 触觉调节首页，基础配置和专业配置都可切换音频触觉与 DualSense 兼容](docs/images/dashboard.png)

*截图来自 v1.3.0-rc.12 完整版，使用模拟手柄。多台手柄可分别保存配置，同一时间向一台输出。*

## 当前开发分支（rc.17 本地软件候选）

- 北通既有六/四位置与 DualSense 路径保留；飞智 APEX 5 自动识别和有线/无线输入观察独立。已验证型号/固件的**有线**双握把可主动开启本机音频、指定进程音频或经用户明确授权的独立来源；最新分层动态仅完成软件回归，仍需玩家实际验收。
- 清晰/丰富/对白抑制属于原创通用握把模板。纯净为游戏直通；全感在无同一执行器所有权仲裁时不伪装成叠加。独立 PCM 提供者必须有明确授权与真实轨道，外部提供者不是自动游戏适配；四声道后置 PCM 不自动等同游戏原生触觉。
- 飞智有线双握与北通原生路径可明确选择 FH5/FH6/Motorsport 公开本机 UDP 格式（软件验证）。明确授权的独立分轨/后置PCM也可作为两品牌专用输入。95 条本机目录仅允许安全元数据与严格可执行文件basename作进程匹配候选，绝非95款已适配。机械力反馈扳机、无线马达、真实飞智虚拟 DS5 与独立 raw 完整输入仍未开放。详见[兼容矩阵](docs/compatibility.md)与[来源模式](docs/haptics-source-modes.md)。

## 开始使用

1. 在 Windows 11 x64 上双击 EXE，首次打开会进入三步「新手教程」。用 USB 或接收器连接手柄并按 Home 唤醒。支持单独测试的机型可在教程里试两次左握把短震。之后随时点顶部「新手教程」回看。
2. **基础配置**默认打开。选「音频触觉」，播放游戏声音或音乐，明确选相应进程或主动选「全电脑声音」后启动。拖动握把强度后点「保存配置」。支持 DualSense 的游戏也可以在首页直接选「DualSense 兼容」。
**音源说明（rc.17 本地候选）：** 默认只等待明确选择的游戏/播放器进程；若要让所有电脑声音随音律震动，请主动选「全电脑声音」并启动。无游戏、来源失效或外部适配器断流不会偷偷切到系统音频。

3. **专业配置**保留游戏进程选择、分通道调节、扳机、效果编辑和诊断。切换配置视图会保留运行模式和未保存的参数。没接手柄时也能[用 WAV 试算反馈](docs/haptics.md#用声音试算六路反馈)。

完整版的两个配置视图都有运行模式切换。要换模式，先点右上角「新手教程」旁的白色停止按钮。关闭网页后会话仍会运行。

控制台使用 Windows 默认浏览器打开。Firefox 支持整体震动测试，分通道测试请使用北通原生马达测试。更换默认浏览器后，请从托盘重新打开配置页面以获取授权。

鲲鹏 70 6D 升级款使用 2.4G 接收器时，托盘默认开启[手柄防休眠（实验）](docs/getting-started.md#手柄防休眠实验)。可在「环境与设置」关闭，退出程序后停止。效果取决于手柄固件。

### 同一音源，两种触感

在「专业配置 → 响应方式」开启[音频混合](docs/haptics.md#音频混合)，默认节奏脉冲和自适应触觉各占一半。向左拖更跟拍，向右拖更突出冲击与余震。保存后生效。

![音频混合滑杆同时显示节奏和自适应触觉的百分比](docs/images/audio-blend.png)

- **游戏已有震动**　支持独立通道的型号可用[分区输出](docs/haptics.md#保留游戏原生震动)，让游戏控制握把，其他部位跟随音效。
- **配乐或对白引起误震**　试试[音效优先与人声过滤](docs/haptics.md#减少配乐和对白误震)。游戏中可以直接换预设，沿用当前音源。

### DualSense 兼容与实体手柄隔离

在首页选「DualSense 兼容」，基础配置和专业配置都能看到**实体手柄隔离**开关。检测到 HidHide 驱动和命令行工具后，打开开关，再点「启动 DualSense 兼容」即可。无需添加启动参数。启动前请先退出游戏和 Steam。

从 rc.13 起，完整版可以同时运行 DualSense 兼容和系统音频震动。rc.16 本地候选要求明确勾选并保存「全电脑声音」授权才会启动该附加音频；纯 DS 游戏原生反馈不受影响。游戏接管自适应扳机后，握把和肩键仍会随音频震动。

从 rc.14 起，DualSense 兼容按型号自动选择六通道路由或四通道握把/扳机策略；KP70C 可在「环境与设置」切换 500Hz / 1000Hz 回报率。

![基础配置里的实体手柄隔离开关，启动后会暂时隐藏实体手柄](docs/images/basic-ds.png)

- 开关默认关闭，浏览器会记住这台手柄的选择。开启后，程序在启动兼容时临时隐藏实体手柄，停止兼容时恢复。查看[鲲鹏 70 6D 升级款接收器实测](docs/open-bridge.md#rc12-接收器实测)。
- 关闭隔离时，网页会提醒游戏可能收到重复输入。可点「继续启动」，也可取消后开启隔离。详见[驱动和双输入说明](docs/getting-started.md#启用-dualsense-兼容)。
- 想调摇杆曲线，可在专业配置中[对照实时输入调节](docs/diagnostics.md#摇杆和扳机调校)。

## 六路输出诊断

启动音频触觉，切换到专业配置，在「实时触觉状态」展开诊断面板。图中右扳机已触发 11 次反冲，左扳机仍在「等待按下」。这时可以先按住 LT 复测，无需调高所有通道的强度。

![六路输出诊断分别显示左右肩键、握把和扳机的趋势、峰值、触发原因与次数](docs/images/channel-diagnostics.png)

[输出排查](docs/diagnostics.md#六路输出诊断) · [背键映射](docs/diagnostics.md#按键与摇杆测试) · [刷新率说明](docs/diagnostics.md#运行诊断) · [独立调节](docs/haptics.md#把冲击和余震分开调)

## 项目文档

[架构](docs/architecture.md) · [测试](docs/testing.md) · [发布](docs/release.md) · [组件](docs/binary-inventory.md) · [贡献](CONTRIBUTING.md) · [安全](SECURITY.md)

<details>
<summary>从源码构建</summary>

在 Windows 11 x64 上安装 PowerShell 7、Python 3.12、Rust 1.100.0（MSVC，支持 Rust 2024）、Node.js 24（仅前端测试）、Visual Studio C++ 构建工具和 Windows SDK。重建桥接 DLL 另需 Go 1.26.12 与 LLVM-MinGW 20260826。首次构建需要获取依赖。在源码根目录运行以下命令。

```powershell
./tools/build-engine.ps1
cargo test --locked --manifest-path desktop/Cargo.toml
cargo test --locked --manifest-path padlink/Cargo.toml
.\tools\publish.ps1 -ViiperDll .\.tools\libviiper-out\libVIIPER.dll -InstallRoot
```

先按[桥接 DLL 构建说明](third_party/libviiper/README.md)生成 libVIIPER.dll。脚本默认查找上面示例中的路径，缺少组件会停止构建。完整版输出到 `artifacts/local-<版本>/player/BT-Haptics.exe`。使用 PowerShell 7 的 `-InstallRoot` 选项会在构建成功后替换根目录 EXE，先在目标目录暂存并核对哈希及 Windows 本机区域。若目录继承低完整性标签，脚本会尝试同盘可写的上级目录，不修改系统或仓库权限。可按[桌面启动测试](docs/testing.md)验证托盘和浏览器。

如需单独构建纯音频 ZIP，使用 `./tools/publish.ps1 -AudioOnly`。该选项不会替换根目录 EXE。分发所需的源码、许可证、校验和与完整发布命令见[发布流程](docs/release.md)。

</details>

BT-Haptics 是非官方社区项目，自有代码采用 [GPL-3.0-only](LICENSE)。游戏预设参考玩家贡献，由维护者自行调校。随包组件、预设与图片说明见[第三方声明](THIRD_PARTY_NOTICES.md)。
