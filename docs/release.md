# 发布流程

## 构建

 前置条件：Windows 11 x64、.NET 10 SDK（10.0.405）、Rust 1.100.0 MSVC、VS C++ Build Tools、Windows SDK。重建 libVIIPER 另需 Go 1.26.12 与 LLVM-MinGW 20260826 UCRT。

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
.\tools\publish.ps1 -ViiperDll .\.tools\libviiper-out\libVIIPER.dll -InstallRoot
```

上面的 PowerShell 7 命令构建包含音频触觉、DS 模拟和两套测试的本机完整版。先按 [libVIIPER 构建说明](../third_party/libviiper/README.md) 准备 DLL。省略 `-InstallRoot` 时仅生成 `artifacts/local-<版本>/player/BT-Haptics.exe`。安装到根目录时在仓库旁创建临时文件并核对哈希，再在同一卷内替换。运行 `python tests/e2e/desktop_launcher.py` 和 `python tests/e2e/webui_e2e.py --bundled --candidate . --out artifacts/e2e-desktop` 验证成品。

仓库只维护源码、资源、测试和构建说明。不要把 EXE、发行 ZIP、测试缓存或日志提交进 Git。Windows 用户从 GitHub Releases 下载单文件启动器。

用 third_party/libviiper/README.md 所列工具链重建 ASB14 DLL，然后运行：

~~~powershell
.\tools\publish-github-exe.ps1 -ViiperDll <源码重建的DLL路径>
~~~

默认输出到源码目录旁边的 BT-Haptics-release。附件目录按版本命名，主下载项是 BT-Haptics-<版本>-win-x64.exe，双击运行即可看到音频触觉和 DS5 兼容预览。DS5 需要已安装的 usbip-win2；HidHide 仅用于显式隔离模式。没有内置驱动安装包，不会自动安装。

一起提供该 EXE 的对应源码、运行时许可证和 SHA256SUMS.txt。GitHub 自动生成的标签源码归档不可用来替代未提交工作区的对应源码。候选工作区可以构建和验证，但打标签前要先审查干净提交，并从该提交重建。

## 发布前检查

- [ ] CI 全部通过。
- [ ] `docs/testing.md` 的手工验收项有记录，未执行项已说明。
- [ ] 产品版本以 Directory.Build.props 为准，普通版和桥接预览默认读取该值。Rust 组件在 engine/Cargo.toml 和 Cargo.lock 中独立维护。
- [ ] 给 Git 标签发布时，核对普通版两个 ZIP 中的 BUILD-INFO.json：commit 必须是候选提交，dirty 必须为 false。工作区候选可供独立 ZIP 评审，但不得冒充标签构建。解压后运行 tools/test-public-release.ps1 和无设备浏览器检查。
- [ ] 更新 `CHANGELOG.md` 与 README 的支持范围。
- [ ] 检查 `THIRD_PARTY_NOTICES.md` 与实际随包组件一致，确认 GPL 组件源码获取方式与专有组件授权。
- [ ] 在干净 Windows 11 x64 环境解压玩家包，通过启动器打开页面（URL 片段携带本次令牌），验证双击启动、本地页面、托盘退出与配置保存；确认直接访问不带令牌的 `/api/*` 返回 401。

## 标签

使用 `vX.Y.Z` 标签标记发布。重要历史改写必须先与维护者确认，并在强制推送前使用 `--force-with-lease`；标签删除或移动属于破坏性操作，需要单独授权。

### DualSense 桥接源码验收

`libVIIPER v0.7.0-asb14` 的源码与重建证据见 [构建说明](../third_party/libviiper/README.md)。正式发布时把该加载版本的对应源码、补丁、依赖源码、构建脚本与许可一同提供。不能仅以新建的 [KunpengBridge 预览源码](../src/KunpengBridge.Preview/README.md) 对应旧桥接 EXE。替换旧桥接之前必须验证当前 Web 启停协议、USB 与接收器真机上的按键/体感/扳机/触觉路由、失联归零、隔离与恢复。独立候选不能作为完整玩家包分发。

## 单独构建纯音频候选

`./tools/publish.ps1 -AudioOnly` 在 `artifacts/public-<版本>` 生成纯音频玩家 ZIP、对应源码 ZIP、内嵌资源核验记录和 SHA256SUMS.txt。该版本不提供 DS 模拟和 DS 测试，不可用来更新根目录启动器。功能范围和真机验收条件见[纯音频版说明](public-release.md)。
