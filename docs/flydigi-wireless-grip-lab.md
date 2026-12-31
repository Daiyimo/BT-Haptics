# APEX5 2.4G 无线握把独立验证链（不开放生产输出）

## 为什么原版只读

- 同一 37D7:2501、REV_0800 的有线与无线复合 USB 设备曾真实观测；无线 IG_00/有线 IG_02 的按键报告仅能证明映射输入，并非无线马达控制。现有 Desktop 的 direct_chain_valid、direct_grip_ready 与 Web 的 wiredHidGripV1 和引擎严格有线 INFO 都只允许已经验收的有线握把候选。
- 本机安装空间站的 Configs/Controller/k5/default 确实包含标准型 128 及各款 k5 配置。它不是无线成功应答/自动停止的实测证据；不读取私有配置内容、不复制驱动和效果。
- [OpenFlydigi 固定提交 94cb58e docs/research/devices.md](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/docs/research/devices.md) 记录无线设备返回 type128/connection2/FW7.0.4.5，MAC 全零，不能用于物理绑定。[同版本协议 §7/11](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/PROTOCOL.md) 记录有线握把命令和 UID（单帧第6字节起 13B）。[SDL 3.4.0](https://github.com/libsdl-org/SDL/blob/release-3.4.0/src/joystick/hidapi/SDL_hidapi_flydigi.c) V2 握把写使用同一命令、没有有线专属分支。[Windows ASB #47](https://github.com/ReynArts/ApexSenseBridge/issues/47) 的独立用户实际报告无线 test-rumble 有效；[ASB-Linux V2 协议](https://github.com/Qazerh/ApexSenseBridge-Linux/blob/main/docs/wiki/Controller-Protocol.md) 给出相同双握把帧格式。第三方实感不能作为 BT-Haptics 自身实感验收。参考中没有无歧义的无线握把完整应答抓包。
- 本模块独立实现公开协议事实，无厂商二进制、第三方源代码或游戏资源复制；不使用/切换 raw 路由，不涉及力反馈扳机、DS、配置、驱动和固件。

## 实验边界

默认引擎（包括正式播放器）没有真实无线写入口。独立编译 engine feature lab-receiver-grip 才包含限定验证 CLI；不会被 Web 普通启动调用。受控测试须另行取得用户授权，且先准备好明确的真实 FFA0 vendor 路径、同一接收器的 IG 映射路径及非零容器。实验只允许选择单侧、固定低幅值 26/255、一轮最多 200ms 目标时长，完成间隔不低于 50ms；复合故障时 Windows I/O 有界取消/排空、零帧提交可能额外消耗时间，不能宣称 RF 物理停止时长。

1. 唯一真实接收器精确 PnP 三层 FFA0 及四层 IG_0x 链同容器；精确 vendor 32B caps、IG 15B input-only caps。接收器名称及型号、连接类型、固件严格校验。原 vendor 句柄独占，和已有有线探针/连续输出使用同一把锁；IG 仅只读、无强制抢占。
2. 原句柄已排空回复队列的 INFO 和 UID 读，用户短时间内移动左摇杆（真实 IG report 新读取并有足够幅度变化，非旧缓存、非仅枚举）。UID 不输出、不持久化。
3. 真机阶段先单独选择 zero / --confirm-wireless-zero-check，仅提交零帧，在实际接收器上记录 0x12 回复的帧数、索引和 payload 第0字节；绝无非零。2026-12-31 本机经用户明确授权的单次无线零电平检查，精确同一 k5/type128/connection2/FW7.0.4.5、UID 复核和真实 IG 移动通过，得到匹配的单帧 reply_count=1、index=0、payload_byte0=0。旧严格门因非 1 退出，未发送非零。该字节尚不具有确定的无线握把成功/失败语义，不能把 0 当成成功。OpenFlydigi 94cb58e 的 effects.py::rumble 和 ApexSenseBridge 的 Apex5Device.cpp::setRumble/stopRumble 不检查此握把回复语义，SDL 同样如此。新的 zero-only 返回“匹配回包可见、实际执行未知、物理停止未验证”，仍不发送第二次零或任何非零。旧 left/right 严格模式不变，依然要求当前握把回复首 payload=1，拒绝未知值 0。
   - 独立的 experimental-left 或 experimental-right 模式必须在另行取得用户真实低幅试验许可后，显式同时提供 --acknowledge-unknown-reply 与 --confirm-wireless-experimental-low-pulse。只接受已观察过的单帧 count=1/index=0 且首 payload 为 0 或通用 ACK 值 1 的匹配回包作为实验链路线索；拒绝任何其他帧形、字节或超时，不把任何匹配形式当作执行成功。随后再次 INFO/UID 一致、读取新鲜映射输入；由有效期 250ms 的会话租约及最终身份/取消守卫控制唯一非零写。非零输入与物理归零始终未知，匹配回包仅证明收到。没有自动重试、没有把实验结果当成生产无线兼容能力。
4. 只发送一个低幅单侧握把脉冲。在发送完成、发送失败、回包不符合当前实验模式、取消或中断的情况下尝试以原句柄归零；不重新打开其他路径，清零仅尝试一次。返回“协议应答可见”从不等同电机实际执行，尤其命令帧没有序列号、无线传递/强度/物理归零回执，延迟重复应答无法被通用帧形完全排除。若应答格式不同或归零不确定，原句柄仅尝试零一次，并提示手动断开/关机，不能解锁。即便返回匹配的零电平回复，也不能证明物理停止。
5. 无自动恢复。失效/超时/更换 UID 后旧租约不能重启。软件测试复用已有 GripPacer 验证最新值、50ms 节流、停止优先、过期归零、重新连接时旧序列不可恢复；不是无线持续音频 worker 的实际接入。

## 持续低幅音频：单独授权验证候选

[实机证据记录](flydigi-wireless-evidence.md)：用户另行批准左右各一次，接收器同一 UID；左单侧 26 时匹配回包首 payload=0，右单侧 26 时首 payload=26，两次零帧回复 0，用户分别确认震动及实际完全停止。观察支持首字节可能是右握把电平回显，但不证明所有值、其它固件、无线交付确认或持续音频。实验回包解析只另接受该确切右单侧 26 的观测候选，不把回显当 ACK 通用成功。旧严格模式仍拒绝非 1。

- 独立 engine 命令 --flydigi-receiver-grip-v1（仅 lab-receiver-grip），配套 Desktop 实验 feature 必须按会话显式确认 --confirm-wireless-continuous-validation，明确系统音频或选定进程二选一。默认引擎明确拒绝入口，不自动启用、不后台重连、不使用全感/分轨宿主/遥测/扳机/DS。
- 与现有有线使用同一 Rust FlydigiLayers DSP、DirectGripSession 最新值/完成间隔至少 50ms、内部单 owner 及专属 host lease。无线会话物理硬件同时上限为每握把 26/255，READY 后最多 30 秒；规定的物理验收前不纳入普通生产输出。最终非零授权在可能阻塞的物理身份检查后进行，同时校验主进程、host lease、配置、最老音频来源新鲜度及30秒时限。
- 初始身份和唤醒采用上述实测 INFO/UID + IG 移动，预零匹配回复仅作链路线索，再核对 UID。启用独立只读同句柄复制的 IG 监视线程，清队列后读取真实新报告，250ms 输入证明；持续阶段不要求持续人为移动摇杆。监视失败、过期或停止永久撤销本会话；每轮检查廉价新鲜度（稳定输出也检查），周期性至多约 125/250ms 扫描精确节点/查询 UID/INFO，500ms 身份 TTL。输入等待/厂商查询/I/O 等均有界失败，不为过时数据恢复输出。
- 连续 0x12 使用公开协议的 write-only 方式，不阻塞等待每帧 ACK。单个非零写之前再次检查实体所有权和 host/source 许可；初始零帧可观测回包结构，持续阶段零帧提交完成仅表示 Windows HID 写入完成，绝非无线传递或物理停止回执。断连/UID 不同/主进程停止/音频失效/最后时限，对可能输出过的同一原句柄零帧清除；不打开其他句柄、不自动重连。程序退出前一个失败的清零不会自动重试；必要时请人工断开/关机。接收器可能在射频断开后重复缓存输入或身份响应，其终端真实行为尚未实证，故持续候选必须保持独立受控实验，不能宣传为稳定生产模式。
- 仅实际验证控件中另行授权并确认实际效果，才可评估进一步放开持续支持。此前左右短脉冲授权已结束，不能复用该授权运行30秒会话。

## 可重复无硬件验收

    cargo test --locked --manifest-path engine/Cargo.toml receiver_grip::tests
    cargo test --locked --manifest-path engine/Cargo.toml --features lab-receiver-grip receiver_grip::tests
    cargo build --locked --release --manifest-path engine/Cargo.toml --features lab-receiver-grip
    # 只执行隔离模拟入口；不会打开任何真实 HID:
    engine/target/release/bt-haptics-engine.exe --flydigi-receiver-grip-probe-v1 --software-self-test
    engine/target/release/bt-haptics-engine.exe --flydigi-receiver-grip-v1 --software-self-test

实机要另验：唤醒、无回复/迟到应答、断开/睡眠、单侧低幅、明确物理停止、同型号重新配对、长时间连续输出和各种声音质量。通过实机前无生产无线输出、无机械扳机、无 DS 模式开启；已验证有线不受影响。
