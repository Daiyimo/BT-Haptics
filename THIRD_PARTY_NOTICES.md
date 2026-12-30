# 第三方组件声明

BT-Haptics 自有代码按 GPL-3.0-only 发布，全文见随包 LICENSE。第三方组件及素材保留各自的版权和许可。源码、构建脚本和许可与对应 EXE 在同一版本的发布页提供，下载源码无需额外费用。软件按现状提供，不提供任何担保，详见 LICENSE 第 15、16 节。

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

## Windows x64 完整版

随同一个版本的 EXE 提供 `source.zip`、`runtime-licenses.zip`、`BUILD-INFO.json` 和 `SHA256SUMS.txt`。文件名带产品版本前缀。构建清单记录源码提交、工作树状态、成品和以下三个嵌入资源的 SHA-256。项目源码使用 GPL-3.0-only，第三方组件各自保留原许可。

| 随包资源 | 对应源码与版本依据 |
|---|---|
| `bt-haptics-engine.exe` | `engine/src/main.rs`、`engine/src/win/` 等，Rust 音频、实体输出、ASB14 绑定和 USB/IP 设备生命周期 |
| `KunpengBridge.Preview.exe` | `padlink/src/` 和 `desktop/src/config/sticks.rs`，Rust 输入和触摸映射、会话、反馈、体感、隔离守护和清理 |
| `libVIIPER.dll` | [VIIPER v0.7.0、ASB14 补丁及构建说明](third_party/libviiper/README.md)，随源码提供上游文件、原补丁、Go 模块和构建脚本 |

前两项共用产品版本和提交。独立的 `-AudioOnly` 构建只嵌入表中第一项。公开完整版包含 libVIIPER。HidHide 和 usbip-win2 由用户另行安装，程序只提供项目链接和本机检测。

### VIIPER 修改与上游许可

BT-Haptics 于 2026-12-16 纳入并应用 [ApexSenseBridge 的 ASB14 补丁](https://github.com/ReynArts/ApexSenseBridge/tree/35a2537619dfb385b04c3fcc4bba538c71308718/third_party/viiper-patches)（本仓库提交 `086468c`），修改 VIIPER v0.7.0 的 DualSense 描述符、输入与反馈、回环限制和 Windows 自动挂接等。上游差异见 `viiper-v0.7.0-asb14.patch`。2026-12-21，BT-Haptics 在 Rust 调用端限定 IPv4 回环，并在原补丁之后应用 `bth-sized-log.patch`，为 `lib/viiper/server.go` 增加携带缓冲区字节数的日志回调入口 `NewUSBServerBTHLoopbackV1`。保留原始 ASB14 接口和上游补丁。

VIIPER © 2025–2026 Peter Repukat。VIIPER 和 [ApexSenseBridge](https://github.com/ReynArts/ApexSenseBridge/blob/35a2537619dfb385b04c3fcc4bba538c71308718/LICENSE) 上游均声明 GPL-3.0-or-later，本次采用 GPL 第 3 版。上游原文 `VIIPER-NOTICE.txt`、`ApexSenseBridge-LICENSE.txt` 在源码包的 `third_party/libviiper/licenses/` 和许可包的 `libviiper/` 中。项目自有代码的许可选择不改变上游文件的许可范围。

### 运行库

- Rust 标准库声明来自锁定工具链的 `share/doc/rust/COPYRIGHT-library.html` 与 `licenses/`，crates 许可来自 Cargo 锁定依赖，完整源码位于源码包 `engine/vendor/`。
- Go 1.26.12 运行时和标准库随 libVIIPER 链接。[Go 许可原文](https://go.dev/LICENSE) 随两个 ZIP 提供，文件名为 `Go-LICENSE.txt`。Go 模块清单和许可分别位于源码中的 `viiper-go-sources.zip` 和许可包中的 `libviiper/vendor/`。
- Go c-shared 使用 LLVM-MinGW 20260826 UCRT x64 构建。工具链的 LLVM 许可、LLVM 例外及 MinGW-w64 CRT 声明来自原始压缩包 `LICENSE.TXT` 和 `x86_64-w64-mingw32/share/mingw32/COPYING*`，在源码中位于 `third_party/libviiper/licenses/`，在许可包中位于 `libviiper/`。工具链压缩包摘要见构建说明。
- Windows x64 导入表中 Rust 引擎和桥接程序使用 Microsoft Visual C++ 运行库 `VCRUNTIME140.dll` 与 Windows Universal CRT（`api-ms-win-crt-*`），libVIIPER 使用 UCRT。Windows 的 HID、XInput、WASAPI、配置管理器等由系统提供。没有另行打包 VC++ 运行库安装程序。

### 已排除的历史文件

`KP70HapticsEngine.exe` 和 `KunpengBridge.exe` 的原始源码、版本归属与分发依据仍未确认。两个旧文件均已移除，禁止用旧文件补齐构建。上述源码只对应本次构建的新组件，不能证明旧文件归属，也不追溯授权以前的附件。历史摘要见[二进制库存](docs/binary-inventory.md)。旧 ONNX Runtime、ONNX 模型和驱动安装包均不随包提供。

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

## 随包图像与本机图像

随包保留原有的网络图片 `kunpeng706d.png`、`ds5.png` 和项目沿用的 `tray.ico`。第三方图像的权利归各自权利人。其他型号按需读取玩家本机 BetopGame 安装目录的图片，这些本机图片不写入 EXE 或源码包。兼容路由 `/favicon.svg` 使用项目的 `public-pad.svg`。

## 预设与标识

- 内置游戏预设参考玩家贡献的调参经验和数值，由项目维护者自行调校。`game-presets.js` 的 `source` 记录参考方案或项目自调标识。六路起始档位由 `public-game-levels.js` 提供统一基线。
- `BT-Haptics` 标记项目自调方案。KP20D、KP40D、KP70、PG01A 和 Fusion-XHaptics 等标记供追溯参考设备或方案，不表示获得相关品牌授权。现有记录未逐项列明玩家贡献者和原始投稿许可。
- 随包预设不含原样复制的厂商配置文件、曲线文件、音轨或 Fusion 工程。玩家主动导入本机 .cfg 时只提取震动档位。游戏、品牌和设备名称用于标识兼容目标，相关权利归各权利人。

## 飞智公开协议与本机目录边界

- [OpenFlydigi](https://github.com/mkaliaha/openflydigi/tree/94cb58e984a0718632a04d5b818b7b251edb47ca)（CC0）为 37D7:2501 报告布局来源；[SDL HIDAPI Flydigi](https://github.com/libsdl-org/SDL/blob/release-3.4.0/src/joystick/hidapi/SDL_hidapi_flydigi.c) 是交叉核对的公开协议说明（zlib 许可证）。本项目的所有权、DSP、验证和设备侧控制是独立 Rust 实现。
- [ApexAudio V1](https://github.com/gray-raven-star/ApexAudio/blob/fc6a7af89fc12e351514d465b4c392ee9bbdc022/docs/reference/adapter-protocol.md)，© gray-raven-star 2026，[MIT](https://github.com/gray-raven-star/ApexAudio/blob/fc6a7af89fc12e351514d465b4c392ee9bbdc022/LICENSE)。BT 依据公开接口独立实现消费者和本机受信管道，而非分发或运行其游戏采集器。第三方游戏的媒体、专有适配器、运行时和厂商权限不由该协议授权。
- 飞智厂商图仅允许用户在本机从已安装客户端读取并以可选私有 sidecar 使用；未嵌入公开构建。目录导入仅白名单游戏基本元数据，不含厂商可执行模块、效果参数、私有地址或素材。Forza 解析依据官方 Data Out 公开字段（FH6、FM2023），独立实现。
