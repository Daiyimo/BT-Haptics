# 第三方组件声明

BT-Haptics 的整体源码按 GPL-3.0（项目根目录 LICENSE，桥接实验包 BT-Haptics-LICENSE.txt） 发布。以下历史组件保留各自的版权与许可；仓库根目录的 GPL 许可证不会覆盖第三方权利人的专有权利。

## 六通道本地语音检测

使用 [silero-vad-crs 0.4.0](https://crates.io/crates/silero-vad-crs/0.4.0) 提供的静态 C 实现、内嵌权重和 Rust 接口，构建依赖为 cc、find-msvc-tools 和 shlex。版本见 engine/Cargo.lock。以下许可来自依赖包的 native/SILERO_VAD_C_LICENSE。

MIT License

Copyright (c) 2020-present Silero Team
Copyright (c) 2026 github.com/nipponjo

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## 1.3.0-rc.7 随包范围

GitHub 发布的 Windows 单文件完整版包含 BT-Haptics、Rust 音频引擎、.NET 10 运行时、DualSense 桥接及 libVIIPER。运行时与 Rust 依赖许可见同版本 runtime-licenses.zip。项目许可证见对应源码包的 LICENSE，Rust 依赖源码位于 engine/vendor/，libVIIPER 源码、补丁、Go 依赖和许可位于 third_party/libviiper/。单独构建的纯音频包不含桥接。发布附件 BUILD-INFO.json 记录产品版本和构建提交。

## 历史组件与当前使用范围

旧版 Native 运行文件已于 2026-12-15 从全部分支历史移除（见[历史清理记录](docs/history-cleanup-2026-12-15.md)）。公开包不包含下表中的运行组件。仅本机桥接实验另用 libVIIPER，来源和测试限制见[开源桥接记录](docs/open-bridge.md)。

| 组件 | 随包版本 | 许可 | 来源 / 说明 |
|---|---|---|---|
| libVIIPER | v0.7.0-asb14 | GPL-3.0 | [上游源码、ASB 补丁与可复现构建](third_party/libviiper/README.md)；保留 GPL 和第三方版权声明 |
| KunpengBridge.exe | 未标注 | 原始源码缺失 | 与 KunpengHaptics 2.8.6 参考包内嵌资源逐字节一致；参见二进制库存。重建预览不替代旧二进制的对应源码 |
| KP70HapticsEngine.exe | 未标注 | 原始源码缺失 | 与 KunpengHaptics 2.8.6 参考包内嵌资源逐字节一致；公开发布前单独解决源码与分发依据 |
| HidHideSetup.exe | 1.5.230 | MIT | [nefarius/HidHide](https://github.com/nefarius/HidHide) |
| UsbIpSetup.exe | 0.9.8.1 | BSD-2-Clause | [vadimgrn/usbip-win2](https://github.com/vadimgrn/usbip-win2) |
| onnxruntime.dll | 1.30.0 | MIT | Microsoft ONNX Runtime；许可文本见 `src/BT-Haptics.Core/Native/ONNX-Runtime-LICENSE.txt` |
| silero_vad.onnx | 未标注 | MIT | Silero Team；许可文本见 `src/BT-Haptics.Core/Native/Silero-VAD-LICENSE.txt` |

## GPL 组件义务

如果计划分发采用 libVIIPER 的新桥接，请核对以下事项。

1. 随包提供 GPL-3.0 完整许可证文本（本仓库 `LICENSE` 已包含）。
2. 提供对应组件的确切版本、构建脚本与完整源码，或通过 GitHub Releases 提供明确的源码获取方式。
3. 标明修改过的文件与修改日期。
4. 不附加额外限制或数字版权管理措施阻止用户行使 GPL 权利。

**发布前待办**：libVIIPER 的对应源码和构建方式见上方链接，正式发布时仍需随二进制提供源码获取入口。旧 KunpengBridge 与 KP70HapticsEngine 仍缺对应源码；新增 KunpengBridge 预览为独立重建，不替代旧二进制的对应源码。完整哈希与依赖关系见 [二进制库存](docs/binary-inventory.md)。未完成这些确认前，不应把当前玩家包描述为“已完成开源合规发布”。

## BSD-2-Clause（usbip-win2）

```text
BSD 2-Clause License

Copyright (c) 2021-2026, Vadym Hrynchyshyn <vadimgrn@gmail.com>

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice,
   this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## 产品图片与 favicon

RC.3 起，普通版与桥接预览的构建清单及源码包均排除下列 JPG 和原 favicon.svg 文件。首页复用 kunpeng706d.png。程序、托盘与网页图标沿用本项目 main 分支的 tray.ico，旧的 /favicon.svg 路由继续提供 public-pad.svg。

设备图（`device-*.jpg`）与 `favicon.svg` 于 2026-12-15 按维护者要求从 `main` 恢复。本仓库未记录这两类素材的原始授权依据，不能把恢复视为已完成授权确认；公开分发前需单独核对。

其他型号的正面产品图可由用户本机的 BetopGame 安装目录按需提供。程序仅在本机读取对应 PNG，不启动第三方程序，不将这些 PNG 写入源码、EXE 或分发包。未找到匹配图片时使用项目自绘 SVG。

原生测试图 `kunpeng706d.png` 与 DualSense 图 `ds5.png` 是维护者从公共网络下载的素材。维护者已确认这两张图的分发不需要额外授权，因此不再列为授权待核对项。旧文件名 `controller-kp70c.png` 与 `controller-dualsense.png` 已移除，页面路由和 SVG 引用同步使用新文件名。

## 其他依赖

- .NET、Rust 标准库及其 crates 使用各自包内许可证；Rust crates 常见为 MIT OR Apache-2.0。
- 产品名称、手柄图片与游戏方案素材的权利归各自权利人，仅用于识别兼容设备。
- 《影之刃零》音频调校借鉴 Fusion-XHaptics；北通 PC 方案使用部分既有震动档位。
