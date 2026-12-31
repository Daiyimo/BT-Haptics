# 飞智 DS 标准输入 mock-only 软件桥

本阶段仅验证 **mock producer → Windows 共享内存 → PadLink DsInput/Pad → 33B ASB → VIIPER 软件 loopback**。不读真实 HID/raw、不挂载 USB/IP 设备、不使用 XInput 或 HidHide、不输出握把/机械扳机，不更改桌面端真实飞智 DS gate。

## 共享 ABI 与进程边界

engine 与 PadLink 共用 `engine/src/flydigi_ds_ipc.rs`。128 字节，固定 magic/version、32 位状态/序号/host 与 arrival tick、64 位 token、父进程 PID/birth、32 字节合成 EF frame、保留区内 64 位单调撤鲜代次（offset 80）；映射名限定独立 `Local\BTHaptics.FlydigiDsMock.v2.` + 32 位 hex。使用全字宽 u32 SeqCst 原子访问：odd seq → payload → 非零 even seq，消费者在读前后及内部副本核对序号。单 writer，无裸设备句柄、命令队列或路径；不重开/复活终态。

同一真实父进程 PID/birth（保留可同步等待的句柄）与 per-run token；仅允许创建新映射。Reader 只读 map，拒绝错身份、非法 schema、重放、重复及逆序序号，处理 u32 回绕；仅 host heartbeat 不续期输入。Windows 粗粒度 tick 为 120ms 输入、1000ms host 上限预留 20ms，过期输入中性，断开/不合法身份/host 过期终止且不可重新激活。

## 实际 driverless 软件回环

生产者仅接受固定模拟入口与脚本，不允许指定 HID 或任意真实帧：

```powershell
bt-haptics-engine --flydigi-ds-mock-v1 <mock-map-name> <parent-pid> <parent-birth> <token-hex> --confirm-mock-only
padlink --flydigi-ds-mock-loopback <verified-libVIIPER.dll> <bt-haptics-engine.exe> --confirm-driverless-software-loopback
```

固定校验 DLL SHA256 `6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3`，明确 `Viiper::start(..., false)`（服务仅本地动态端口，auto-attach disabled），不经过北通原生设备输出。早期输入回环仅 `send_gated(..., false)` 并丢弃反馈；下述 E 阶段在同一 attach=false 会话加入受限反馈预览，不授权任何真实机械控制。

固定脚本的九个独立 **33 字节** ASB oracle：中性 → 标准按键/方向（同时注入 M/Home/传感器位，确认不映射）→ LT37 单侧 → RT211 单侧 → 四轴极值及 LT255/RT1 → B+LT119 保持 → 停发直到实际非零状态过期中性 → View+RT173 恢复 → 在仍新鲜时断开并中性、终态连续检查三次。结束前再次提交中性，检查软件 bridge 与 producer 正常结束。

早期独立验收：engine 197 单元、PadLink 67 单元 + 5 集成；真实本机 driverless 回环输出 `exact_asb=9 held_stale=true fresh_disconnect=true terminal_polls=3` 和 PASS。该结果只证明合成输入至软件桥，**不等同真机 DS5 识别或游戏反馈**。

## 后续实际验证

- 正式 DirectHidOwner 连续 raw 尚未接入。固定 6 秒 raw-only 真机 probe 需用户单独授权并确认占用，拒绝第三方接管；必须同一原始 owner 还原 transport flags 与读回。硬断线时恢复可能不确定，禁止自动重试或重绑。
- 机械扳机仍仅纯编码与 fake lifecycle，不存在真实 force 测试入口。机械 effect 可持续，Normal 只能清除，不能保证还原未知原效果；需要前置验证与用户明确同意。
- 真实虚拟 DS 仍需用户正常安装 USB/IP UDE/驱动，且物理输入与设备绑定需单独验证。未安装驱动、未改隔离规则。当前飞智 DS gate 继续关闭。

## D：可恢复 raw 会话与原生反馈分离（仅软件验证）

原有固定 raw observation probe 不扩展真机权限，不运行。增加独立泛型 RawSession：原有同一 transport handle、精确 INFO 与旗标、可能写过即记账，明确 competing holder 时不修改它；恢复前查询同一设备/所有权与其他旗标，原状态已恢复则不重复写，未知/失败标 restore-uncertain，终态/Drop 最多一次恢复。新的完整 EF32 及当地 seq/arrival，120ms stale，即使不停收到非EF报也不能续时；断开终止不重新绑定。只有 fake lifecycle 测试，不让真实 Web DS 模式解除闸门。

实际 ASB type1 传统HID、type2 native energy、type3/4 后置感应PCM（speaker尾部排除）分别保留独立 freshness/sequence；Flydigi 预览 native-first，PCM新鲜零也是权威，过期才选energy/HID；明确同epoch补充最多20%幅值，取max非叠加，切来源先50ms软件零屏障且必须新帧，所有输出0..64；同epoch PCM反向/重复过期后也拒绝。静态wall仅提取独立有限机械意图（stroke≤192/resistance≤64），无强制、复杂pulse/触发振动映射，120ms失效，真实机械正常/有限Race仍未验证；已有fake机械生命周期≤400ms清已管理侧，不把预览当硬件。

DSH请求 f9c3e9a9-00ac-4fd3-8746-325eb512a75a 部分软件后，Astra 补齐同owner恢复一次、stale非EF、独立力反馈与源世代，以及实际ASB帧的driverless loopback自测。原北通Feedback::grips/default不变。没有真实raw/0x51/设备、驱动/USBIP attach动作。实际飞智DS输入（独立LT/RT）、虚拟物理设备/游戏回传、机械、体感触摸仍需用户后续单独授权和验收。

## E：同一 owner 的输入、反馈和关闭（仅软件）

复用原 `RawSession<SyntheticRawTransport>`、`DsInput`、ASB14 解析器、`FlydigiNativeFusion` 和原 VIIPER 交换。不是单独运行另一套假反馈 owner：标准输入仍通过实际 33B ASB 软件交换，固定合成 ASB 反馈直接进入这次 bridge 的实际 `Feedback::accept`。该输入和预览共享 `FlydigiPreviewSession` 的单一 epoch。不执行第三方游戏、真实反馈或物理 sink。

- Rear PCM（包含有效零）优先于 native energy，再到传统 HID；每侧独立、握把预览峰值 64/255，显式同 epoch 补充仍独立≤20%，绝不把扳机意图映射到握把。
- 只有原始 0x01/0x11 明确简单静态阻力请求可显示受限 wall preview。0x21 稀疏/变力 zones、0x22（即使北通 decoder 可近似为 wall）、其他复杂/动态/未知原类型均标为不支持；Off 清除。北通原 Effect 解码和物理输出策略不变。RGB、有效黑色和 release 是虚拟颜色预览，**不发物理灯色/NVM/力反馈报告**。
- 输入过期 120ms 时中性并撤销所有角色。恢复要有新的有效输入，原 bridge 的 pre-arm flush 使用此前中性输入；首个完整交换全部反馈角色丢弃。之后仍要求新的独立时间戳与 50ms 屏障。来源切换的新握把样本不能续期旧机械、旧灯色或旧补充；同一 owner 的 PCM 序号高水位保留，不重放此前已经接受的帧。断联终态不可恢复，关闭先撤销输入和预览、再次提交中性，再收回原软件 owner；合成 producer 发布断联后才进行同一 RawSession 的 flags 还原，恢复失败仍为错误。
- ASB14 为 ABI 版本，并非固定 14B 数据包。反馈 envelope 仅含类型/长度及对应 payload（例如 type1 HID 30B）；PCM 有序号但无可信游戏 PID/原始游戏采集时钟。此处只按实际软件交换的接收边界和已验证输入 owner 管理新鲜度；**不能据此证明实际游戏来源身份、USB/无线硬实时归零或真实虚拟 DS 驱动闭环**。后续实际接入需独立验证，保持现有 gate。

RC27 后本阶段真实 release driverless 回环连续 3/3 通过（已固定 DLL SHA256）；九阶段原 oracle 和三次终态检查全部保留，新增 marker：

```text
FLYDIGI_DS_INTEGRATED_PREVIEW input_owner=true rear_zero=true stereo=true complex_force_rejected=true lightbar_rgb_black_release=true stale_feedback_revoked=true fresh_recovery=true terminal_no_rearm=true hardware_output=false
```

PadLink 76 单元 + 5 CLI 集成全部通过，另覆盖输入/角色撤销、旧批次与 PCM 重放、实际原始复杂类型拒绝。仍然没有真实 HID/raw 观测、飞智 DS 真机挂载、游戏触觉/灯光、扳机机械力或无线 DS 验证。不能替代这些独立验收。


### 原生输入软件 owner / typed snapshot 衔接

本阶段仍只用 `RawSession<SyntheticRawTransport>`，没有真实连续 raw provider 或真实 DS attach。连续 owner 在复验、查询/清队列、读前后核对取消/单调时间/已确认 identity 窗口，迟到成功不能增加 frame sequence 或刷新到达时间；原 raw 已开也须由原 owner 只读确认终态，未知不可重试/清除。此前独立物理6秒 probe 与普通北通、日用路径不变。

固定软件脚本现消费真正的 `RawPoll::Frame { seq, arrived, wire, decoded }`，不将轮询时刻重新赋给旧 sample。私有128B mock snapshot 的 ACTIVE commit seq 取已校验 raw session seq×4（保留中间撤鲜/终态槽，checked 上限），绑定原 token/parent PID+birth，拒绝错 owner、畸形/未来/倒退/无可信时钟余量；使用 monotonic host completion 的向上取整 age 换算共享 GetTickCount 时刻，沿用20ms保守余量。它不是设备采集时间或扫描率。NoFrame不发布/续鲜；新 `STATE_STALE` 仅明确撤鲜并保留旧到达时间，旧reader保守断开，新reader提交原有明确中性ACK，才允许本 epoch 真正新鲜且晚于撤权的输入，错误/停止发布终态后同原 owner 清理。终态不能重新激活；软件 IPC 即使生产者阻塞，也由独立120ms输入时效撤销，不能把这个模型冒称物理硬实时保证。

保留实际已审计 libVIIPER 的 attach=false 九项 ASB oracle 和中性/全部反馈角色/终态证据；现在同一真实 driverless 软件回环还必须观察明确 STALE marker 已撤销输入。未开放实体 raw、虚拟设备/驱动、HidHide、机械/灯/震动。历史真实输入观测及上述软件证明仍按各自候选和边界独立解释。

Web 的现成软件自检仍只执行本构建内嵌且校验一致的 bridge/engine、被固定哈希校验的 DLL、原 driverless CLI。Desktop 要求子进程成功退出后收到实际四条完整唯一 stdout：neutral ACK（至少3次）、integrated 角色与 hardware_output=false、exact_asb=9/terminal polls≥3/三 fake 证据、最终 attach=false/no HID/XInput/device cleanup；旧关键字子串、重复/冲突/乱序/缺失、非法计数或实际 attach 标记均不返回 softwareValidated=true。UI DTO及真实能力门禁不变。


### 软件输入撤鲜时序（私有 mock V2）

合成 transport 复验时清空待取样本；仅在新 owner 复验及队列清理完成后，按该时刻的固定脚本生成下一帧。原 `RawPoll` 的 seq/完成时间不可被重新打戳。STALE 事件每次失鲜递增撤鲜代次，随后每个 ACTIVE 都携带相同代次；若共享单槽覆盖 STALE，reader 看到跨代 ACTIVE 时只撤鲜、不交付该帧。必须先完成 disarmed neutral ACK，再有更晚的 fresh arrival 才可恢复；低代、未知版本、代次耗尽、owner 变化均终止。V1 与 V2 私有 map 名与 schema 不互通；命令行 mock-only 入口名称保持兼容，ASB ABI 不变。

`typed_stale=verified_fake` 由实际 attach=false 九阶段回环观察到显式撤鲜后输出，仅是软件证据；漏读单槽及多代跳跃另由同一 tracker→preview-session 合成回归验证。不开放实际飞智 DS / raw / 输出，不是设备采样时钟或物理时延证明。
