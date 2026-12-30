# 飞智 DS 标准输入 mock-only 软件桥

本阶段仅验证 **mock producer → Windows 共享内存 → PadLink DsInput/Pad → 33B ASB → VIIPER 软件 loopback**。不读真实 HID/raw、不挂载 USB/IP 设备、不使用 XInput 或 HidHide、不输出握把/机械扳机，不更改桌面端真实飞智 DS gate。

## 共享 ABI 与进程边界

engine 与 PadLink 共用 `engine/src/flydigi_ds_ipc.rs`。128 字节，固定 magic/version、32 位状态/序号/host 与 arrival tick、64 位 token、父进程 PID/birth、32 字节合成 EF frame；映射名限定独立 `Local\BTHaptics.FlydigiDsMock.v1.` + 32 位 hex。使用全字宽 u32 SeqCst 原子访问：odd seq → payload → 非零 even seq，消费者在读前后及内部副本核对序号。单 writer，无裸设备句柄、命令队列或路径；不重开/复活终态。

同一真实父进程 PID/birth（保留可同步等待的句柄）与 per-run token；仅允许创建新映射。Reader 只读 map，拒绝错身份、非法 schema、重放、重复及逆序序号，处理 u32 回绕；仅 host heartbeat 不续期输入。Windows 粗粒度 tick 为 120ms 输入、1000ms host 上限预留 20ms，过期输入中性，断开/不合法身份/host 过期终止且不可重新激活。

## 实际 driverless 软件回环

生产者仅接受固定模拟入口与脚本，不允许指定 HID 或任意真实帧：

```powershell
bt-haptics-engine --flydigi-ds-mock-v1 <mock-map-name> <parent-pid> <parent-birth> <token-hex> --confirm-mock-only
padlink --flydigi-ds-mock-loopback <verified-libVIIPER.dll> <bt-haptics-engine.exe> --confirm-driverless-software-loopback
```

固定校验 DLL SHA256 `6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3`，明确 `Viiper::start(..., false)`（服务仅本地动态端口，auto-attach disabled），发送 `send_gated(..., false)` 并丢弃反馈，不经过北通原生设备输出。

固定脚本的九个独立 **33 字节** ASB oracle：中性 → 标准按键/方向（同时注入 M/Home/传感器位，确认不映射）→ LT37 单侧 → RT211 单侧 → 四轴极值及 LT255/RT1 → B+LT119 保持 → 停发直到实际非零状态过期中性 → View+RT173 恢复 → 在仍新鲜时断开并中性、终态连续检查三次。结束前再次提交中性，检查软件 bridge 与 producer 正常结束。

独立验收：engine 197 单元、PadLink 67 单元 + 5 集成；真实本机 driverless 回环输出 `exact_asb=9 held_stale=true fresh_disconnect=true terminal_polls=3` 和 PASS。该结果只证明合成输入至软件桥，**不等同真机 DS5 识别或游戏反馈**。

## 后续实际验证

- 正式 DirectHidOwner 连续 raw 尚未接入。固定 6 秒 raw-only 真机 probe 需用户单独授权并确认占用，拒绝第三方接管；必须同一原始 owner 还原 transport flags 与读回。硬断线时恢复可能不确定，禁止自动重试或重绑。
- 机械扳机仍仅纯编码与 fake lifecycle，不存在真实 force 测试入口。机械 effect 可持续，Normal 只能清除，不能保证还原未知原效果；需要前置验证与用户明确同意。
- 真实虚拟 DS 仍需用户正常安装 USB/IP UDE/驱动，且物理输入与设备绑定需单独验证。未安装驱动、未改隔离规则。当前飞智 DS gate 继续关闭。

## D：可恢复 raw 会话与原生反馈分离（仅软件验证）

原有固定 raw observation probe 不扩展真机权限，不运行。增加独立泛型 RawSession：原有同一 transport handle、精确 INFO 与旗标、可能写过即记账，明确 competing holder 时不修改它；恢复前查询同一设备/所有权与其他旗标，原状态已恢复则不重复写，未知/失败标 restore-uncertain，终态/Drop 最多一次恢复。新的完整 EF32 及当地 seq/arrival，120ms stale，即使不停收到非EF报也不能续时；断开终止不重新绑定。只有 fake lifecycle 测试，不让真实 Web DS 模式解除闸门。

实际 ASB type1 传统HID、type2 native energy、type3/4 后置感应PCM（speaker尾部排除）分别保留独立 freshness/sequence；Flydigi 预览 native-first，PCM新鲜零也是权威，过期才选energy/HID；明确同epoch补充最多20%幅值，取max非叠加，切来源先50ms软件零屏障且必须新帧，所有输出0..64；同epoch PCM反向/重复过期后也拒绝。静态wall仅提取独立有限机械意图（stroke≤192/resistance≤64），无强制、复杂pulse/触发振动映射，120ms失效，真实机械正常/有限Race仍未验证；已有fake机械生命周期≤400ms清已管理侧，不把预览当硬件。

DSH请求 f9c3e9a9-00ac-4fd3-8746-325eb512a75a 部分软件后，Astra 补齐同owner恢复一次、stale非EF、独立力反馈与源世代，以及实际ASB帧的driverless loopback自测。原北通Feedback::grips/default不变。没有真实raw/0x51/设备、驱动/USBIP attach动作。实际飞智DS输入（独立LT/RT）、虚拟物理设备/游戏回传、机械、体感触摸仍需用户后续单独授权和验收。
