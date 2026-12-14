# Native 运行组件

本目录存放随程序分发的原生二进制与第三方许可文本，不是本项目原创源码。

| 文件 | 用途 | 许可 |
|---|---|---|
| `KP70HapticsEngine.exe` | 设备扫描与兼容音频引擎 | 自编译，源码缺失 |
| `KunpengBridge.exe` | DualSense USB/IP 桥接 | 自编译，源码缺失 |
| `libVIIPER.dll` | USB/IP 虚拟设备库 | GPL-3.0，对应源码待补 |
| `onnxruntime.dll` | ONNX 推理运行时 | MIT |
| `silero_vad.onnx` | 语音活动检测模型 | MIT |
| `HidHideSetup.exe` | HidHide 安装程序 | MIT |
| `UsbIpSetup.exe` | USB/IP 安装程序 | BSD-2-Clause |

完整版本、来源、SHA-256 与 GPL 源码提供要求见 [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) 与 [二进制库存](../../../docs/binary-inventory.md)。

`EngineResources.Initialize()` 会按 SHA-256 将这些资源释放到用户本地应用数据目录；发布前不要用未知来源的二进制替换本目录文件。
