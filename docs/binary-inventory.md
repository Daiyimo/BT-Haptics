# 历史随包二进制库存与授权状态

> 下文记录历史版本。2026-12-15 已从全部分支历史与对象库清除表中 7 个运行文件；本仓库不再包含这些二进制，但这不等于取得原权利人的授权或证明源码归属。清理过程见[历史清理记录](history-cleanup-2026-12-15.md)，最新实现见[开源桥接记录](open-bridge.md)。
>
> 当前 `third_party/libviiper` 的重建与桥接打包只接受 Go 1.26.12（MSVC Clang、LLVM-MinGW 20260826 UCRT、vendor 离线模式）构建的未签名 `libVIIPER.dll`，SHA-256 为 `6bbb42ad59d633ec48744dbf373dcbfab323c9a338921bc0ca3d6c92332fb8b3`。该 DLL 是本地构建产物，不提交进仓库；下表与哈希仅用于追溯已移除的历史文件。

记录日期：2026-12-14
范围：`src/BT-Haptics.Core/Native`

本文件用于追踪随包二进制的版本、来源与授权闭环状态，不改变任何二进制或代码行为。

## 总览

| 文件 | 大小 | 版本 | 来源 | 许可状态 |
|---|---:|---|---|---|
| `KP70HapticsEngine.exe` | 583,168 B | 未标注 | 与 KunpengHaptics 2.8.6 参考包内嵌资源逐字节一致 | **原始源码缺失，未闭环** |
| `KunpengBridge.exe` | 1,144,320 B | 未标注 | 与 KunpengHaptics 2.8.6 参考包内嵌资源逐字节一致 | **原始源码缺失，未闭环** |
| `libVIIPER.dll` | 3,868,888 B | v0.7.0-asb14 | 上游 [Alia5/VIIPER](https://github.com/Alia5/VIIPER)，本地有修改 | GPL-3.0，[对应源码、补丁与构建已复核](../third_party/libviiper/README.md) |
| `HidHideSetup.exe` | 8,078,016 B | 1.5.230 | [nefarius/HidHide](https://github.com/nefarius/HidHide) | MIT，已识别 |
| `UsbIpSetup.exe` | 26,083,632 B | 0.9.8.1 | [vadimgrn/usbip-win2](https://github.com/vadimgrn/usbip-win2) | BSD-2-Clause，已识别 |
| `onnxruntime.dll` | 16,462,648 B | 1.30.0 | Microsoft ONNX Runtime | MIT，许可文本随包 |
| `silero_vad.onnx` | 2,327,524 B | 未标注 | Silero Team | MIT，许可文本随包 |

## SHA-256

```text
8ea0714335bf1d3f903fbe6a5567d5888e478437c00c61c18ee588aff3ff9f50  KP70HapticsEngine.exe
cd82b88dd841d87eba3babc5b12213ab7ea4fee216b0604791ead4c26fa5cd2c  KunpengBridge.exe
1ff0953da79a03b17d4be47d2f1b7e709ff2f9202f243ef1af2bb88034a07776  libVIIPER.dll
f4bbbcb82e6258641b887c74bc81c4c5f66e4aa811808dfc304347687b7605f6  HidHideSetup.exe
38cad6d4432b52d5bb9409d9ad03b72fdffc4ada4cd3a48fbeca1a2752a8518a  UsbIpSetup.exe
7e39e2bdbba836d98071ef28620735ba36a47c554cf794585269aecc50fab0da  onnxruntime.dll
1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3  silero_vad.onnx
```

## 依赖关系

```text
DeviceScanner ──> KP70HapticsEngine.exe --devices
HapticSession（连续音量兼容回退）──> KP70HapticsEngine.exe
HapticSession（DualSense）──> KunpengBridge.exe ──> libVIIPER.dll
EngineResources ──> 释放以上二进制到用户本地应用数据目录
```

## 已确认信息

- 实查 KunpengHaptics 2.8.6 参考样本的 `AudioRumble.dll` 内完整包含本仓库的 `KP70HapticsEngine.exe`、`KunpengBridge.exe` 和 `libVIIPER.dll`（字节匹配）；暂未能定位前两个二进制的原始源码或确认其版权归属。
- 下表旧 `libVIIPER.dll` 的 Go 构建信息为 `github.com/Alia5/VIIPER/lib/viiper (devel)`，编译工具链为 `go1.26.5`；内部字符串标记 `libVIIPER v0.7.0` 与 ASB 补丁。2026-12-15 以 Go 1.26.12 重建的 DLL 使用同一 ASB 14 源码与补丁（vendor 模式，NotSigned），大小为 3,861,504 B，SHA-256 为 `4456b6a5154cd237e1d82868d1eba947147c2076f1479ffddaeb5788cb40932f`。
- `KunpengBridge.exe` 明确集成 `libVIIPER`，因此其分发同样受 GPL-3.0 义务约束。
- `UsbIpSetup.exe` 是 BSD-2-Clause，不是 GPL；早前“usbip-win 为 GPL”的判断不适用于当前随包版本。

## 未闭环项

1. `KP70HapticsEngine.exe`：缺少源码、构建脚本、版权声明与对应提交/版本。
2. `KunpengBridge.exe`：缺少源码、构建脚本、版权声明与本地修改记录。
3. `libVIIPER.dll`：对应源码和补丁已落库，旧构建与原签名 DLL 的非签名 PE 内容曾逐字节复核一致；当前打包脚本只接受 Go 1.26.12 重建的未签名 DLL（见上）。发布时仍需提供源码获取入口。
4. 上述二进制已在 2026-12-15 从全部分支历史移除；在取得授权或对应源码前不得重新引入或公开分发。

## 当前结论

仓库根目录的 GPL-3.0 许可证覆盖项目原创源码，但**不能替代第三方二进制权利人的授权或 GPL 对应源码义务**。在剩余组件的源码和发布问题解决前，当前完整玩家包不应被描述为“已完成开源合规发布”。
