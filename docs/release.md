# 发布流程

## 构建

 前置条件：Windows x64、.NET 8 SDK、Rust 1.95.0 MSVC、VS C++ Build Tools、Windows SDK。

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
.\tools\publish.ps1
```

历史本机开发包产物为源码根目录的 `BT-Haptics.exe` 单文件发布，嵌入网页、Rust worker 与 `Native` 运行组件。该文件被 `.gitignore` 排除；需要分发时使用 Release 附件或 Git LFS，不要把构建产物误提交到源码历史。

## 发布前检查

- [ ] CI 全部通过。
- [ ] `docs/testing.md` 的手工验收项有记录，未执行项已说明。
- [ ] 产品版本以 Directory.Build.props 为准，普通版和桥接预览默认读取该值。Rust 组件在 engine/Cargo.toml 和 Cargo.lock 中独立维护。
- [ ] 核对普通版两个 ZIP 中的 BUILD-INFO.json，确认 commit 与候选提交相同且 dirty 为 false。解压后运行 tools/test-public-release.ps1 和无设备浏览器检查。
- [ ] 更新 `CHANGELOG.md` 与 README 的支持范围。
- [ ] 检查 `THIRD_PARTY_NOTICES.md` 与实际随包组件一致，确认 GPL 组件源码获取方式与专有组件授权。
- [ ] 在干净 Windows x64 环境解压玩家包，验证双击启动、本地页面、托盘退出与配置保存。

## 标签

使用 `vX.Y.Z` 标签标记发布。重要历史改写必须先与维护者确认，并在强制推送前使用 `--force-with-lease`；标签删除或移动属于破坏性操作，需要单独授权。

### DualSense 桥接源码验收

`libVIIPER v0.7.0-asb14` 的源码与重建证据见 [构建说明](../third_party/libviiper/README.md)。正式发布时把该加载版本的对应源码、补丁、依赖源码、构建脚本与许可一同提供。不能仅以新建的 [KunpengBridge 预览源码](../src/KunpengBridge.Preview/README.md) 对应旧桥接 EXE。替换旧桥接之前必须验证当前 Web 启停协议、USB 与接收器真机上的按键/体感/扳机/触觉路由、失联归零、隔离与恢复。独立候选不能作为完整玩家包分发。

## 公开发行候选

默认构建不嵌入 Native 目录下的旧二进制。tools/publish.ps1 生成独立玩家 ZIP、对应源码 ZIP、包含实际内嵌资源的核验记录和 SHA256SUMS.txt，放在 artifacts/public-<版本>；不改根目录 EXE。不要用本机实验包或仓库历史压缩包替代配套发行源码。功能范围和真机验收条件见 [公开版说明](public-release.md)。
