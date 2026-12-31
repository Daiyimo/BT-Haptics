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

## RC21 首次持续验证失败及改进

2026-12-31 用户明确批准一次仅网易云音乐进程音频的无线持续实验，实体移动摇杆。会话日志只记录：129ms 匹配初始零回包 payload0=0，157ms 音频端点绑定、READY；约1.089s NO_OUTPUT，1.099s “receiver input or UID proof expired”；用户未感受到任何震动。没有证据说马达持续输出已成功，旧统一错误也不能确定具体输入/UID 哪个首先过期。当前机器只读的 CM USB/HID/HID 枚举加对应祖先、状态和 ContainerId/BusDesc 属性查读近似同一扫描，5轮约1.03–1.57ms；不包含 HID 句柄/报告和当时的 I/O，不能证明故障时延或原厂行为。旧引擎实际使用 10ms wait timeout，但将身份刷新挂在音频线程；若首音频循环、PCM、OS/设备查询被阻塞约950ms，哪怕实际新按键输入仍在，500ms身份证明会在刷新前过期。新软件回归明确复现该逻辑，不把假设当作真机定论。

- 独立后台只在已独占原 vendor 句柄的副本做 INFO/UID 只读查询，原主线程保留实例锁、处理唯一0x12输出。元数据扫描与描述检查在 vendor 事务锁外，正常不受音频停顿影响。保持原输入250ms/UID500ms窗口，PnP 获得独立250ms到期检查，后台分别约100/200ms复核，未响应永久撤销；输入100ms且确认取消的短读超时仅可在旧250ms窗口内继续读，不更新任何证明，无重开。
- 每个 INFO 与 UID 事务独占短预算（写30ms、读65ms、取消宽限15ms）；音频抢不到事务锁时只延后最新值，最终权限检查前获取锁，之后仅尝试非阻塞新鲜度快照。输入的迟到样本本身也无法复活已经超过250ms的旧证明。独占跨进程锁仍在主线程，后台仅复制原 vendor/IG 文件对象；stop 后禁止启动新的查询事务，可能已有一个非电机 INFO/UID 事务在退出中，绝无后台马达写。若慢线程暂时分离，复制的独占 vendor 文件对象仍阻止另一进程开同一实体句柄直至关闭；拔插后旧对象不能转向新设备。不因超时或缓冲旧PCM重新获得非零权限。终止先停后台，不等待慢PnP或 join；原句柄清零优先，等待事务释放最多130ms，若取消/零提交不确定则报告需人工断开或关机，绝不并发重开或宣称物理停止。
- 无线 READY 现在晚于 DSP 初始化、音频时间水位与实际 owner/host 复查；保持30秒和26/255低幅实验限制。日志新增精确 INPUT_STALE、UID_STALE、PNP_STALE、MONITOR_STOP、第一PCM时间戳/包数量和首次新鲜PCM及低频看门狗计数，不保存任何原音频与UID。软件模拟真实 DSP 的原创 92Hz 合成PCM、大于900ms无音频期间独立证据刷新、过期源拒绝、下一个新鲜输出、稳定输入、PnP长阻塞、事务忙最新值覆盖以及仅同句柄一次归零。仍需用户再行明确授权一次持续真机回归，不能用左右短脉冲或这次故障代替持续输出验收。普通生产仍不开启，未重复发送任何设备命令。

## 连续输出所有者隔离（仅实验构建）

在独立身份看门狗之外，进一步检查出另一个软件停止风险：已有非零帧时，音频主线程若在 COM/WASAPI/DSP 或系统调度内停住，旧实现仍只能等音频线程返回才能执行归零。已将**唯一原物理输出所有者**（包括跨进程独占锁、原 vendor File、DirectGripSession、完成节拍与同一原句柄归零）放在单独的 receiver output 线程内创建、使用及释放；音频线程不再拥有或写入该句柄，仅复用同一 DSP 并覆盖一个有限、带原始时间戳的最新 PCM 许可槽。后台身份监测仍只有 INFO/UID 交易，与唯一写入者串行，不能产生 0x12 输出。

- 输出所有者每约 5ms 检查独立打开的同名只读 host settings/lease、stop/父进程及其创建时间；进程模式独立核对所选 PID+创建时间和进程退出，不调用 COM。系统/进程音频端点成功复核的绝对时戳仍由采集端提供，原 1s 有效期不延长（实验端约 750ms 提前刷新）；已退出来源/变更 endpoint generation、设置不可用且非短暂忙锁、或主机租约失效立即停止，设置变化拒绝旧 PCM，不使用缓存设置许可实际写入。正常宿主短暂持有 settings mutex（例如发布初次端点增益）时，原 owner 只可归零/等待，忙锁严格小于100ms且仍检查原 producer、端点、设备证据、host租约与绝对30s截止，恢复必须使用忙锁后的真实新鲜音频；abandoned 由 PCM 和输出线程共享不可恢复 latch，任何一方读取到都永久拒绝本次验证。
- READY 在 DSP、源时序屏障、端点复核及独立物理所有者启动握手都完成后发布；30s 绝对硬截止在对应 READY 起点设置且不可再次设置。已处理 PCM 超过 50ms 无新样本，则清零；原始源样本年龄必须始终 <100ms，不能用新生产时间刷新旧样本。READY 后 producer 的最新提交超过100ms无更新（包括首 PCM），或端点证明过期，独立所有者永久结束而不是等待恢复后再次振动。活跃 producer 的正常静音则只清除旧输出，可由真实新 PCM 恢复同一仍有效的会话。额外的 mailbox 写入、复位、暂停/控制事件既不算实际帧提交，也不更新原样本时钟。
- mailbox 读取只用 try_lock，不等待 suspended producer；实际非零写入前在设备交易锁内验证当前 slot 序号、屏障、源时戳、设置/端点/父进程、租约和终止标记，旧值或锁忙只拒绝/延期，最后不会补发积压。仍使用 26/255 双握把上限、完成节拍最少50ms，输入250ms、UID500ms、PnP250ms 等原有证明有效期，禁止自动重连。
- 终止先撤销新帧许可、停只读后台，然后唯一原句柄尽力安全归零一次，无需等待 COM/元数据扫描或 producer；如果 Windows I/O 取消不确定，交易锁释放前标记 stop/poison，不叠加不确定的零交易。如果零提交或有限等待接收 owner 终态（2s）不确定，只报告 CLEAR_UNCONFIRMED 并要求断开/关机；正常 CLEAR_OK 仅是 Windows 同句柄 USB 写完，另有 physical_rf_verified=no 诊断。实际无线 RF、Windows 调度、系统挂起或进程被强杀无法由程序保证硬实时物理归零。
- 软件回归覆盖：真实 Windows 自建互斥锁区分 WAIT_TIMEOUT 与 WAIT_ABANDONED；10ms 新 PCM 发布/5ms 调度/50ms 完成间隔、读事务短忙与最终槽被替换均有反例，证明旧槽不重放且新槽可继续；真实独立线程 fake transport 在已提交非零后 producer 持 mailbox 锁冻结950ms，原 owner 不等其恢复即单次归零并结束；同一调度器虚拟绝对时钟跨30s截止、host/lease/process 与身份/端点过期、单槽覆盖、旧PCM/设置重放、独立授权拒绝、取消不确认和不重复归零。实验 Release 软件自检也执行上述调度器测试；这些是**软件**验收，不是实机电机或 RF 持续反馈证据。此前网易云第一次连续实机实验未产生震动，首 PCM、超时及实际效果仍需新的明确授权才能再次真机验收。普通发行保持连续无线控制禁止，不改变有线/北通、扳机或DS链路。

## RC22 首启租约故障：正常启动诊断误进入错误流

2026-12-31 用户独立授权的网易云进程音频无线实验在 READY 前退出。实际日志：137.8588ms 初始零帧匹配、165.2898ms FLYDIGI_RECEIVER_WATCHDOG_STARTED、165.5127ms AUDIO_ENDPOINT、165.6679ms AUDIO_WAKE、165.7852ms FLYDIGI_GRIP_NO_OUTPUT、165.8578ms RECEIVER_STOP physical_rf_verified=no、170.0614ms FLYDIGI_DIRECT_LEASE。本次没有非零输出。不同于 RC21 首帧后约1秒的证明过期，此故障是宿主/工作进程 IPC 启动契约错误：正常的看门狗启动标记原使用 eprintln!，Desktop monitor 将子进程 stderr 的任意非 cleanup 行记录为首个错误，并在同轮 Run::tick 依据 error 非空终止真实 host lease（STATE_INVALID）；工作进程看到撤销后按设计 fail-closed。这不说明无线硬件、UID 或音频数据失效。

修复仅把健康 STARTED 标记通过既有有序 stdout control 上报；真正的 WATCHDOG_STOP、MONITOR_STOP、归零失败等错误仍走 stderr，保持宿主终态撤销。lease 的原有1s时效、token/父进程出生时间、状态和 endpoint generation 均不放宽，不重新激活或重试；可明确区分 REVOKED/STALE/SCHEMA/TOKEN/PARENT_BIRTH/NAME 等原因，不再把所有启动失败混为一谈。

为避免再次只靠纯 fake host 验收，实验构建另提供严格软件入口 --self-test-wireless-host-monitor-v1（要求真实测试宿主自身创建的精确命名映射，且没有任何 HID/音频捕获/物理设备参数；普通发行明确拒绝）。Desktop 的真实子进程 monitor、32位原子租约、settings 互斥锁、父进程出生时间、实际 stdout/stderr 流和 AUDIO_ENDPOINT→playback generation 发布都参加验收；子进程复用同一健康标记 emitter、两份独立实际 IPC reader、HostAuthority、Scheduler 和原 Rust DSP，合成样本仅驱动内存 fake transport。正常模式必须观察 generation 1 和真实 host tick 更新及 fake 非零→零后成功退出；故障模式仅注入明确 fatal stderr，必须由真正宿主撤销 lease，经实际只读映射验证 INVALID，同 fake owner 清零后非零退出。软件 fixture 报告 hardware=false，不能当作真实无线振动/停止或射频确认。此前所有实机许可已耗尽，此轮不再进行任何硬件测试，持续输出效果仍未验证。

独立验收：实验 Release 引擎 SHA-256 50FEC47A6E4A804A104DDC2FB482667C56A496D5185A0A2F9F9D73823B1F4AC3 由真实 Desktop monitor 启动，正常路径约618.9ms（generation=1、真实 heartbeat、fake 非零8次/零1次、lease 未撤销、stopped）；故障路径约570.49ms（真实 stderr、实际 INVALID、fake 非零8次/零1次、error），两者均 hardware=false。旧版 STARTED 的文本不符合 Desktop cleanup 规则，故 record_error 会设置首个错误，monitor 同轮 tick 就撤销 lease；真正 stderr 的跨进程测试验证了这条故障通路，修正后的同一 STARTED emitter 则在正常实际IPC测试中通过。未运行旧版物理硬件入口。

## RC23 首次真实PCM与短暂震动：捕获故障、空队列竞态及动态软件验收

2026-12-31 用户批准一次网易云选定进程的30s无线实验。真实日志 176.8871ms READY；205.6575ms 首批新鲜441帧、处理441帧、源龄约10ms、双握把请求13/13；第1秒 OUTPUT_RATE 2.0，随后四秒均0.0。同期身份看门狗输入报告89→451、无超时、UID复核4→21轮、PnP约1ms；5.5854851s CLEAR_OK（原 USB 零提交，非RF物理证明），5.5909474s FLYDIGI_DIRECT_CAPTURE。用户确实感到一瞬震动但不足够持久，期望至少5–10秒持续随新鲜音乐变化。该日志不证明持续震动，也不能从0Hz推断实际电机停转：旧 OUTPUT_RATE 是成功变化帧及常规零提交计数，稳定同值会被去重；异常紧急归零不一定计入。

静态审核发现一处确定可复现的 WASAPI 空队列竞态：旧 drain 已观察 GetNextPacketSize=0 退出循环，仍无条件二次查询；下一正常周期的包恰在两次查询间到达就错误抛出 backlog，外层又抹掉实际错误/HRESULT，仅剩 FLYDIGI_DIRECT_CAPTURE。此缺陷与本次表现吻合，但旧日志不能证明这就是实际终止原因。修正为已经观察空队列即结束当轮，下一包由下次 drain 接收；仅确实耗尽16包预算才查询剩余队列，仍有包则维持原终止策略。仍保持50ms单批/源年龄、100ms授权、严格位置/QPC连续性、高水、各类采集flags、身份/主机门禁和独立原句柄归零。微软 [GetBuffer](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer) 定义设备位置为流相对帧位置、QPC单位100ns，flags 标记数据/时序质量；[GetNextPacketSize](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getnextpacketsize) 和 [官方进程环回样例](https://github.com/microsoft/Windows-classic-samples/blob/main/Samples/ApplicationLoopback/cpp/LoopbackCapture.cpp#L1590) 读到观察空队列为止，一周期内包数量不固定。没有依据忽略 process loopback 的设备位置或放宽时序门，保留原校验并由真实诊断确认。

- 实际 drain、软件脚本包及后续 capture-only 诊断复用同一有限算法：记录操作名与准确 HRESULT、包/帧数、SILENT/零位置/零帧/peek帧数差异、discontinuity/timestamp error、高水/position gap/overflow/oversize/stale及丢弃批数、最大源龄/包龄/排空耗时；不记录PCM内容、绝对QPC或原始输入。新增每秒 PCM_STATUS / OUTPUT_STATUS 汇总；OUTPUT_FINAL 区分非零/零成功提交、相同值抑制、50ms节拍等待、vendor交易忙、最后权限丢失及当前是否有非零。不把模拟或USB提交作物理确认。
- 软件验证：同一 drain 脚本序列441、0、441、0证明旧竞态（第3次查询会把合法后续包误当积压），修复后两批分别正常接收；17包真实积压终止、16包后空允许、50ms批超限丢弃，位置/QPC/flags和HRESULT路径均通过，成功GetBuffer即使时钟/数据失败也释放。10.5秒44.1kHz独立合成双声道信号→原 checked drain→原 FlydigiFront/FlydigiLayers DSP→实际 Scheduler+内存fake owner：1051批新鲜/463491处理帧、207次不同非零提交、79种左右组合、持续变化跨度10460ms、最大间隔80ms（模拟200ms周期的20ms身份查询争用），≤26/255、非零间隔≥50ms、同fake owner终止只归零一次、无重放。实验 Release 软件自检也执行此测试。它是软件模型，不是实际网易云或无线RF的验收。
- 实验构建另提供严格30秒、仅指定进程树、精确 PID+创建时间的只读捕获诊断入口：--flydigi-process-capture-diagnostic-v1 PID:BIRTH --confirm-process-metadata-only。只能经用户对此次真实进程音频的单独授权后启动，不接受 system、其他源或设备路径；不创建任何 HID/物理输出/模仿的设备owner、不录制/导出/打印PCM，仅瞬时内存原DSP及包元数据/模拟变化次数、第一新鲜延迟、连续时间跨度/末尾无样本时长与终态。普通发行拒绝。代码30s到时停止，Windows COM调用不承诺硬实时，外部进程须有独立壁钟监督以限制潜在阻塞。若真实诊断未通过连续捕获且有新数据的动态计数，不再请求无线物理重试；先看具体位置/时间戳/积压/HRESULT证据。本轮未运行任何真实捕获或硬件操作，先验收软件，再单独取得捕获诊断和实机授权。

独立实验 Release SHA-256 4FE17F866EAD9A371165A7546FDD26834D5DD9C00919CF48889D49EE26B4F470（2,681,856 bytes）已完成真实编译；两条实验软件自检均通过，新动态测试输出上述1051批/207变化/79组合/10.46秒结果；缺少明确捕获确认、非法PID:出生时间均被拒绝，非法身份在打开音频前拒绝。普通引擎262项通过/3忽略，实验274项通过/3忽略，两套严格Clippy与fmt通过。真实30秒进程捕获结果仍待新的明确许可。

## 第一次30秒只读进程诊断：实测虚拟环回 DevicePosition 恒为0

用户另行明确授权一次选定播放器进程的 metadata-only 诊断（软件候选 4FE17F866EAD9A371165A7546FDD26834D5DD9C00919CF48889D49EE26B4F470）。固定30秒完成、进程壁钟30.17秒、exit 0、hardware=false、recording=false。聚合证据：2995个包、1320795帧、全部2995包的 DevicePosition=0，2994包被旧连续 frame position 判定拒绝，只接受441帧/1批，真实新鲜 PCM 尾部断供约29.949秒；包长最大441帧（44.1kHz的10ms），最大源龄11.89ms、排空耗时27.07ms，discontinuity/timestamp error/QPC零值、未来、倒序、过期、真实积压和peek帧数不匹配均为0。此前 RC23 实机用户只感到一瞬震动的持续输入饥饿根因因此明确：当前实测虚拟 process loopback 的 cursor 恒0，旧规则将第二包之后全部拒绝。此前通用 FLYDIGI_DIRECT_CAPTURE 终止仍不能反推为唯一某个HRESULT；独立空队列竞态已通过软件修正，第一次只读诊断没有真实积压或捕获错误。

微软官方 GetBuffer 文档一般定义 frame position 与100ns QPC，但并没有保证当前虚拟进程环回实现提供有效递增 cursor。以上恒0是本机选定进程的一次**实测**，不是 Windows 所有实现的规范；11.89ms是采样到读取的最大**源龄**，不是 QPC 包间抖动。为只修这一问题，不移除原硬件/系统/后置位置校验：

- 只有确实通过 VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK 成功创建的 Capture 实例可选择进程专用 timeline；物理渲染端点、全系统和后置仍使用原有精确位置规则，不通过字符串/任意0值识别。本次仅 Flydigi direct 与实验诊断主动使用 process 专用 timeline；北通原生节奏及旧 drain 仍可按原既有精确策略运行，不引入调用兼容回归。身份仍是所选 PID+创建时间，绝无系统 fallback。
- 未知进程 cursor 的单个初始0仅锚定；若随后真实非零恰为前包连续 frame position，且时间步进可信，则锁定原精确位置模式。若持续可信零位，必须连续3个新包验证通过，资格3包全部丢弃不入DSP，后续第4个新包才可入；一旦重复零证据/zero-position模式成立，任何可信非零或真实精确位置模式回退到可信0均终态 ProcessPositionModeChanged，不自动切换/重连。无效flags/未可信metadata本身不能冒充模式证据。
- 零位模式不伪造 position，也不使用程序收到包的 wall clock 代替源 QPC。每次严格校验真正递增的原始QPC，依据前包 frame 数与原始采样率计算100ns期望时间步进；局部误差容忍度为 min(1ms, 前包时长1/8)，仅保留100ns换算最小2tick；另外对齐约250ms的累计 frame 时长，累计偏差≤1ms且必须已验证当前新包后才重新锚定。丢整包、交叠、累计逸出、重复/倒序、过期、超长、无效flags、future、barrier旧包均拒绝；可信但非连续的metadata可推进只增原高水，旧PCM绝不输出，重新建立真实新包的3包资格窗口后才恢复同一有效会话。新QPC差分/期待范围/局部和累计误差计数、位置模式与各拒绝原因可复核实际抖动；阈值为保守算法界，不冒充第一次诊断已测得QPC差分。
- 保留原有50ms采样/批预算、16包、100ms输出许可、独立身份/主机/30秒硬截止/26双握把cap/50ms完成节拍和同一原句柄安全归零。真实30秒只读诊断须取得新的单独授权才能再验证，不因本次修复软件结果自动触发手柄。输出仍区分实际USB提交、纯DSP模拟与RF物理确认，时间证据只能检出超出固定时序容差的缺失/交迭（本机实测441帧的整包缺失会明确拒绝），不能保证检测任意亚容差的微缺口，也不能证明Windows不会把底层旧PCM重新错误标注，不承诺硬实时物理停止。

软件验收：3000个真实递增QPC的441帧零位置合成包（独立±0.32ms时间抖动，最大源龄设11.89ms；合成不是本机实测抖动），前3资格丢弃，其余2997批/1321677帧均通过，无QPC时间步进/累计/位置拒绝；真实drain模拟模式改变时释放两个成功 GetBuffer 并清已经暂存数据，以终态故障结束。另验证真实缺包/重叠、累计0.2ms逐步漂移超限、旧样本/重复/倒序/过期/future/flags/oversize/可变220和221帧、严格位置初始0→连续与后续回退、物理端点默认零位不fallback。完整动态模型以独立连续合成帧序生成相位（不从恒0 cursor重复波形）→真实checked drain→原FlydigiFront/FlydigiLayers→实际无线Scheduler+内存fake owner，直到实际软件30s硬截止前：2997批/1321677新鲜处理帧、592次不同非零提交、89种左右组合、跨度29960ms、最大变化间隔80ms（模型200ms周期20ms身份查询争用），节拍≥50ms、每通道≤26、30s硬截止时原fake owner零一次。原10.46s精确位置动态模型仍通过。两者是在同一实现上的合成虚拟时钟验证，不是真机音乐或RF验收；本轮未打开真实音频/控制器。

最终独立实验 Release SHA-256 76F93AE7AC20195541F8A9F46E39E997C39EC6D55BBF2E029C72D28BA25AB7F1（2695168 bytes）。两个实验软件自检和两个动态模型（零位30s及精确位10s）真实 Release 运行通过；缺确认与非法进程身份均在音频访问前拒绝。普通引擎269项通过/3忽略，实验282项通过/3忽略，双方严格Clippy/fmt通过。新的真实30秒捕获仍须取得第二次只读授权。

## 第二次30秒只读进程诊断：新零位时序策略实测通过

另一次得到用户独立许可的同类 metadata-only 诊断，使用同一独立实验引擎 SHA-256 76F93AE7AC20195541F8A9F46E39E997C39EC6D55BBF2E029C72D28BA25AB7F1。仅限所选播放器进程；退出码0、壁钟30.197秒、complete=true、hardware=false、recording=false。没有设备写入、音频存盘、PCM输出或进程身份发布。

- 2996包全部 DevicePosition=0；前三个资格包按设计丢弃，其余2993包/1,319,913帧被接纳。30个窗口均有新鲜PCM，首次新鲜延迟75ms、新鲜跨度29920ms、尾部无PCM 3ms，最大新鲜间隔11.28ms。除了3次资格拒绝，无位置/QPC漂移/重叠/丢包或断流重置（gap_resets=0）。
- 2995组真实QPC差分的步进及期望均为10ms，本次实测无漂移、重叠或缺口；最大源龄11.30ms、最大 drain 21.30ms。二者都是捕获时序观测，不是端到端控制器/触觉延迟。
- 内存DSP共1416批非零请求；50ms软件节拍下模拟209次不同非零值、47次零值变化；28个窗口有变化，跨度29789ms，尾部无变化34ms，最大不同非零值间隔1829.95ms。音乐安静、持续同值等会影响变化计数，不能凭此判定具体原因或手感。
- 这次独立、真实的捕获数据证实此前资格过滤饥饿已解决，但它没有真实握把输出所有者与无线RF传输。不可据此把 RC24 说成已实际持续30秒震动；实物回归仍需另行明确授权、限定同一候选 SHA/设备/连接/音源，观察实际持续触感、左右差异和按停/到期完全停止。

## RC24 无线持续实物验收与固化回归

已由用户独立许可并实际完成一次限时30秒真实选定音乐进程的低幅26/255无线双握把验证，用户确认震动良好且结束完全停止。具体实验播放器与引擎 SHA-256、匿名时序/输出/身份监测统计、USB清零日志和实际用户感知范围见 [RC24 实物证据](flydigi-wireless-evidence.md#rc24-单次30秒无线音乐持续物理验收)。这不等价于RF执行回执、其他设备、长期或异常场景验收，也没有改变普通版实验入口限制。

本轮强制保持既有精确位置10秒与零位30秒动态模型，在同一合成模型新增2秒真实 SILENT 标记的连续新鲜PCM窗口。必须解析为零样本且计入持续新鲜源；安静段归零一次、会话持续、恢复后250ms内仅新鲜动态PCM重新产生输出、后段21秒至30秒仍有真实模拟变化与独立左右组合、 active gap不超过250ms、每次非零节拍≥50ms且每边≤26，30秒硬截止同一 owner 再归零一次后不能重启。该模型仍是纯软件，严格锚定普通和实验的时序资格、不回放、身份与停止守卫；没有任何真实音乐录音被加入测试。

## 可重复无硬件验收

    cargo test --locked --manifest-path engine/Cargo.toml receiver_grip::tests
    cargo test --locked --manifest-path engine/Cargo.toml --features lab-receiver-grip receiver_grip::tests
    cargo build --locked --release --manifest-path engine/Cargo.toml --features lab-receiver-grip
    # 只执行隔离模拟入口；不会打开任何真实 HID:
    engine/target/release/bt-haptics-engine.exe --flydigi-receiver-grip-probe-v1 --software-self-test
    engine/target/release/bt-haptics-engine.exe --flydigi-receiver-grip-v1 --software-self-test

实机要另验：唤醒、无回复/迟到应答、断开/睡眠、单侧低幅、明确物理停止、同型号重新配对、长时间连续输出和各种声音质量。通过实机前无生产无线输出、无机械扳机、无 DS 模式开启；已验证有线不受影响。
