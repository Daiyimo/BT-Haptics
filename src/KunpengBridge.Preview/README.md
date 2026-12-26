# KunpengBridge 重建预览

这是独立实现。Rust 引擎的 `engine/src/win/ds_usb.rs` 负责 USB/IP 回环、挂接与清理。`engine/src/ds_bridge.rs` 提供输入映射库 `bt_haptics_bridge.dll`。Rust 宿主负责会话、反馈处理、体感与隔离。Web 实验支持软件回环和原生六路输出预览，实体效果尚未验收。旧桥接缺失原始源码和分发授权。构建方式、已知差异和反编译核对结果见[开源桥接记录](../../docs/open-bridge.md)。

以下为独立 CLI 功能，仅提供 XInput 双握把反馈。六路输出需要从 Web 实验入口启动。

`Protocol` 依据 [ASB asb14 补丁](../../third_party/libviiper/viiper-v0.7.0-asb14.patch) 和 [ASB 协议定义](https://github.com/ReynArts/ApexSenseBridge/tree/35a2537619dfb385b04c3fcc4bba538c71308718/src/dualsense) 实现。物理手柄匹配沿用本仓库 XInput 的北通 VID/PID 检查；不猜测 XInput 槽，没有唯一匹配时停止。物理握把回传失效 120ms 后清零。仅独立试验使用，不安装驱动且不会修改 HidHide 配置。

```powershell
./tools/build-engine.ps1
$engine = (Resolve-Path engine/target/release/bt-haptics-engine.exe).ProviderPath
cargo run --locked --manifest-path padlink/Cargo.toml -- --self-test
cargo run --locked --manifest-path padlink/Cargo.toml -- --probe-library C:/build/bth-libviiper/libVIIPER.dll --engine $engine
cargo run --locked --manifest-path padlink/Cargo.toml -- --loopback-test C:/build/bth-libviiper/libVIIPER.dll --engine $engine
cargo run --locked --manifest-path padlink/Cargo.toml -- --test-output C:/build/bt-haptics-engine.exe
cargo run --locked --manifest-path padlink/Cargo.toml -- --bench-feedback C:/build/bt-haptics-engine.exe
```

`--self-test` 不连接设备；`--probe-library` 只加载 DLL、检查 ASB14 版本及带长度的日志接口等导出，不附加虚拟设备。`--loopback-test` 在禁用 USB 自动附加的情况下创建测试虚拟设备、写入中立输入并清理。`--test-output` 用 dry-run Rust worker 验证 IPC、挂起 worker 的 ack 超时与清理；`--bench-feedback` 打印 3 秒串行 ack 往返与节拍分位数（不含 HID）。这些均不证明真机可替换。只有显式指定 `--preview --pid <十六进制 PID> --library <本地 DLL 绝对路径> --engine <引擎绝对路径>` 才尝试在已安装并可用的 usbip-win2 UDE 上建立本机回环虚拟设备。请先退出其它桥接，避免重复输入；用 Ctrl+C 退出并检查物理控制器。公开完整版内嵌此会话进程，纯音频包不包含它。
