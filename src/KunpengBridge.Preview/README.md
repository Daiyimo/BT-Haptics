# KunpengBridge 重建预览

这是新的试验实现，**不是**旧 `KunpengBridge.exe` 的对应源码，也不得作为旧 EXE 的发布授权依据。当前只覆盖 XInput 按键、摇杆、模拟扳机输入，以及兼容震动和虚拟音频能量到双握把的回传；尚未实现 6D 原生波形、两肩两扳机、力反馈扳机、体感/触摸、现有 Web 进程控制协议、HidHide 隔离及恢复。旧桥接和 Web 发布入口保持不变。

`Protocol` 依据 [ASB asb14 补丁](../../third_party/libviiper/viiper-v0.7.0-asb14.patch) 和 [ASB 协议定义](https://github.com/ReynArts/ApexSenseBridge/tree/35a2537619dfb385b04c3fcc4bba538c71308718/src/dualsense) 实现。物理手柄匹配沿用本仓库 XInput 的北通 VID/PID 检查；不猜测 XInput 槽，没有唯一匹配时停止。物理握把回传失效 120ms 后清零。仅独立试验使用，不安装驱动且不会修改 HidHide 配置。

```powershell
dotnet run --project src/KunpengBridge.Preview -- --self-test
dotnet run --project src/KunpengBridge.Preview -- --probe-library C:/build/bth-libviiper/libVIIPER.dll
dotnet run --project src/KunpengBridge.Preview -- --loopback-test C:/build/bth-libviiper/libVIIPER.dll
```

`--self-test` 不连接设备；`--probe-library` 只加载 DLL、检查 ABI 版本及导出，不附加虚拟设备。`--loopback-test` 在禁用 USB 自动附加的情况下创建测试虚拟设备、写入中立输入并清理。三项均不证明真机可替换。只有显式指定 `--preview --pid <十六进制 PID> --library <本地 DLL 绝对路径>` 才尝试在已安装并可用的 usbip-win2 UDE 上建立本机回环虚拟设备。请先退出其它桥接，避免重复输入；用 Ctrl+C 退出并检查物理控制器。此项目不加入主程序的默认构建和打包。
