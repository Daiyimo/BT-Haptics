# 飞智 APEX 5 原始输入观察探针与离线机械/DS 映射

本页记录 `engine/src/win/flydigi_raw.rs`、`engine/src/win/flydigi_force.rs` 与 PadLink 标准 DS 输入映射的离线范围。**前述离线修订没有运行实体设备；末节另记录两次经用户明确单独授权的有线 raw-only 观察，不涉及真实虚拟设备、驱动或 launcher。**

## Raw observation 探针（仅显式确认）

真实入口仅在 Astra 另行取得用户单独授权后执行一次：

```powershell
bt-haptics-engine --flydigi-raw-observation-probe-v1 `
  '<exact MI_02&COL01 HID path>' <32-hex nonzero container> `
  --confirm-raw-observation
```

- 复用 `DirectHidOwner` 的精确独占原 handle、同一跨进程锁、三层 PnP/容器/wired bus 守卫、严格 INFO `0x01` 与 type 128 / 固件 7.0.4.5 校验；不重开、不重绑、不切换设备。
- 0x10 查询为 `03 5A A5 10 02 12`；0x11 修改为 `03 5A A5 11 07 FF raw FF FF FF checksum`，只允许 raw flag 0/1，其他 flags 始终 `0xFF`，checksum 为字节 3..9 之和。
- 严格解析 32B `04 5A A5 10` 回复：五个 flag 只能为 0/1；20B holder tag 必须为可打印 ASCII、NUL 填充且无隐藏后缀；不猜测 ACK 成功字节。
- 同一 owner 有 raw 命令归属栅栏：0x10 仅在真实 WriteFile 提交前标记 Pending，只有该次查询在绝对500ms内收到完整、严格解析的匹配回复才确认。身份/OVERLAPPED 准备后、紧邻 WriteFile 重验剩余期限及取消标志；等待不超过剩余预算，迟到回复不授予权限。若已提交但缺回复、畸形、取消、短写或I/O未知，永久撤销该 owner 的后续0x10/0x11，不能用刷新队列或重新发同型查询消除未知归属。仅恢复阶段允许正常取消后继续原有权限的有界核验；若开启0x11已完整写而取消在首次确认前/过程中到达，仍仅用同owner有界500ms确认该次开启，严格raw-on/原非raw flags/空holder通过才执行原恢复守卫；保持取消结果，不发READY、不观察。确认迟到/畸形/失配/掉线或未决命令仍锁死，绝不复投。非raw命令路径不变。
- 初态 `controller_data` 必须为 on、`third_party` off、holder 为空，否则 fail closed。raw 已经 on 时绝不修改；raw off 时，在再次核验身份后重查原五 flags/holder，要求全部与初态一致，再用单次新鲜确认（实际 0x11 提交时不足 500ms）只开启 raw。只有完整写并收到匹配的 raw=on、其他 flags 不变的回复才开始观察；否则终止、不冒认自己已拥有 raw 变化。
- 成功启用后固定 6 秒绝对观察窗口（READY 后单调时钟）；身份复验后、每次读取前及完成后重验期限，达到期限不开始新读或统计迟到帧。Windows I/O 取消、身份复验和随后恢复仍可能耗时，elapsed_ms 如实记录观测循环实际耗时，不能据此宣称硬实时 6 秒退出。仅接受 `04 5A A5 EF` 并复用 `flydigi_ds` 严格解码；报告只含有效帧数、新鲜率、基本按键出现、LT/RT 是否分别变化、独立变化样本数、中性样本数和各轴活动帧数，不保存/输出用户详细原始输入。
- 只有已确认本次开启成功且之后原 handle 的当前传输状态再核验、非 raw flags 不变且 holder 为空，才允许最多一次恢复写；回到原状态则免写。0x11 从未提交、完整传输写、已提交而应用未知是不同结论。已提交后失败或完整开启写却未证实 raw=on，皆不重查、不清、不复投，报告 `restore_uncertain`，因为即时原态不能证明失败命令以后不生效。原 raw 已开启则不改 flags，观察结束只在未失归属时查询原状态。报告 `raw_changed` 意为 set 已提交、可能改变（不证明应用）；区分 `set_write_submitted`、`set_write_uncertain`、`set_write_ok`，以及 `restore_attempted`、`restore_write_attempted`、`restore_write_submitted`、`restore_write_uncertain`、`restore_write_ok`、`restore_readback_ok`、`final_state_verified`。已见其他 holder/非 raw flags 变化、读回不明或设备丢失时保守停止，绝不追抢或自动重绑。第三方权限开启、holder 非空或 controller_data 关闭时不启用。
- 仅存在 typed 0x10/0x11 方法；没有 0x12 震动、0x51 机械、0x1C takeover、USB/driver/NVM 或任意 packet 入口。公开 Linux 研究不代表 Windows 当前实机已通过；真机所有 flag/回包仍需授权验证。

## 机械 0x51 纯离线编码

`flydigi_force.rs` 仅提供 typed encoder 与 fake lifecycle，**没有真实路由或 CLI**：

- 帧为 `03 5A A5 51 0A applyFlag side mode stroke resistance matchStroke(0)`，无 checksum；side 仅 Left=1 / Right=2，拒绝 Both=3；mode 仅 Normal=0 / Race=1，拒绝 Lock/强压/0x52/其他型号。
- Race 仅接受 `stroke 0..=192`、`resistance 1..=64`、`matchStroke=false`；Normal 只用于清除本 fake 已申请的侧。`applyFlag=1` 与参考 `preview=0` 分离。
- 机械效果可能跨主机结束持续，Normal 只是清除，不保证恢复用户事先未知状态且无 watchdog；fake lifecycle 需要显式低阻确认并只清理自己启用的侧。本轮未发送任何真实机械指令。

## PadLink 标准 DS 输入映射（未接真实虚拟设备）

`padlink/src/input.rs` 新增纯 `Pad::from_ds` / `from_ds_v2` 与 `DsInput` provider 缓冲：

- 映射标准 ABXY、LB/RB、View/Menu、Dpad、LS/RS、两独立 LT/RT；Y/RY 使用派生 i32 取反并夹紧 i16，避免 `i16::MIN` 溢出。
- M1–M4、M5/M6、Home、触摸、gyro/accel 不擅自映射为 PS 按键/体感/触摸；不依赖 XInput slot 绑定或北通 `20BC` 路径。
- 模拟 provider 缺样本、stale 或 disconnect 时返回中性 33B ASB 报告；不创建虚拟设备、不打开 HidHide、不启用正式 DS 桥。真实 raw 探针与后续驱动安装前不进入正式虚拟 DS。


## 独立安全复核与真机边界

- 只有同一独占 owner 的严格 INFO type128/7.0.4.5 及原始描述符通过，才允许 typed raw 查询/设置；启动后周期核验唯一身份。取消不能取消已尝试修改的单次原句柄恢复和回读；若出现其他 holder/第三方接管冲突，不擅自抢回，报告恢复不确定。拔线/进程强制结束可能无法恢复，真机先取得明确授权，避免观察窗口内拔线或强制关闭，必要时按用户操作恢复空间站。
- 6 秒开始标记为 FLYDIGI_RAW_READY；输出只记录报告计数及基本状态摘要。fresh_hz 是有效报告接收速率，不是物理扫描率。distinct_state_samples 不是独立通道数。left_only_frames/right_only_frames/both_trigger_frames 采用 >8 原始幅度阈值计数；必须结合用户分别按 LT/RT 验证。无有效 EF 报告则探针失败，不能把 transport 回读成功冒充输入成功。
- DS provider 的输入时间来自实际收包而非轮询时间；重复旧时间不延期，未来时间拒绝，断连前的队列样本不能重新激活，<=120ms 上限后中性。机械假生命周期独立每侧固定期限，不因重复apply延长。全部仍为离线，不开放真实机械或虚拟DS。
- 95cab29 有线握把产品候选已获得用户真实连续音频可感确认，0dB削顶及-6dB降低增益后动态更明显；这是后续音频调校反馈，不等同独立raw或机械/DS真机验收。

协议研究文档的许可详见固定版本 [REUSE.toml](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/REUSE.toml)：PROTOCOL.md、docs/research/ 属 CC0-1.0；motion.py/effects.py 具 MIT 文件头。实现使用公开协议事实并独立编写 Rust，没有复制厂商二进制或专有素材。

RC28 后 raw-only 安全修订覆盖 Bounded CLI 与 RawSession 同一恢复核验：合成故障注入验证 500ms 查询到期不发送/不采用迟到回复，实际观察 5999ms 样本接受、6000ms 等于截止和 6005ms 迟到样本拒绝，长身份核验后不再读；已知其他 flag/holder 改变、畸形查询及设备消失均不清 raw。原 raw 已开、开启未真正应用时不发送恢复写。**软件回归不等同真实设备验证，独立 lab-raw-probe 候选仍需单独构建、查证来源及用户许可；普通/daily/receiver-lab 不增加此特性。**

后续命令栅栏回归还覆盖真实 WriteFile 前软件 guard（499ms 尚余1ms，500/501ms及不足1ms不提交）、一个已提交0x10的迟到/畸形/短写/未确认取消导致同owner永久禁止重发、0x11失败迟到应用、完整写但无确认效果、启用前完整flags变化、单次新鲜授权及RawSession析构无复投。协议没有 nonce 或原子 compare-and-set；软件只允许一个明确未决查询，不假称能识别固件未声明的重复回包，也不能保证设备在USB事务之间不改变状态。任何不确定结果均不能作为真机功能验证；保持原设备状态并请用户按正常官方流程恢复，不自动执行修复写。


## 独立构建与验收（无硬件操作）

先冻结精确提交并使用独立本地源码工作树；在其根执行 `tools/build-raw-probe.ps1 -ExpectedCommit <40位提交SHA> -OutputRoot <独立全新普通本地目录>`。脚本严格离线/locked，唯一 `--no-default-features --features lab-raw-probe`；串行软件测试和strict Clippy，两个独立release target的x64 PE、互斥静态标记及SHA完全相同才生成raw-engine-build-info.json。清单绑定唯一特性、来源commit/clean、锁文件、实际文件名/哈希/大小和无硬件日志证明。构建脚本本身绝不执行所构建的探针（包括空参数），不复制到任何玩家构建、根EXE、GitHub Release或用户设备记录目录。普通、日用、接收器实验的实际引擎还必须以静态PE门禁验证raw-disabled标记且没有raw独占READY/确认/报告字段。


## 2026-12-31 独立有线 raw-only 历史实物验收

仅 **APEX5 type 128 / 7.0.4.5 / 37D7:2501 / 唯一 USB 有线**；MI_02 COL01、FFA0:0001、输入/输出/Feature 长度 32/32/0。固件证据来自真实 INFO 守卫通过后才发出的 READY，并非将 Windows 描述符版本当固件。原生探针均使用同一独立 clean 源码 `46671aecd04f8647ff7d557592fa27b041411f85`（1.3.0-rc.28，唯一 `lab-raw-probe`，无默认特性、离线锁定双构建二进制相同）；引擎 2,243,072 bytes，SHA-256 `B309638254B1FF3DF36009C2E4CB41BDFB255EFAF683A84B7A7C302A01913763`。两次分别取得明确单次授权，从独立可见窗口等待 READY；不将第一次前的脚本只读预检故障算作设备尝试。

| 聚合指标 | 第一次：仅原生输入流 | 第二次：独立扳机输入 |
| --- | --- | --- |
| 实际启动 → 完成（UTC，包含预检/恢复的进程生命周期） | 09:19:19.1658184 → 09:19:25.5006610 | 09:23:05.6265620 → 09:23:11.9319938 |
| READY 观察时长 / 有效帧 / 主机报告速率 | 6000ms / 3288 / 548.0 reports/s | 6001ms / 3194 / 532.2 reports/s |
| 基本键掩码 / 不同状态数 / 中立样本 | 0 / 7 / 1167 | 0 / 177 / 208 |
| 轴活动帧摘要（不是各轴映射或方向确认） | [2121,2121,1906,441] | [0,0,2029,2942] |
| LT/RT 各自最小、最大 | 均 0..0 未变 | 均 0..255 变化 |
| 左 LT 独立 / 右 RT 独立 / 双扳机帧 | 0 / 0 / 0 | 827 / 779 / 525（原始幅度 >8） |
| 真实用户操作 | 用户说明 READY 后没来得及操作；不判扳机失败 | 用户确认确实依次按下左、右及双扳机 |
| 终态 / 实际进程退出码 | OK / 未取得退出码，不能写 0 | OK / 实际 exit 0 |
| 原 raw 未启用、临时启用、读回、恢复、读回 | 全部确认；restore_uncertain=no、final_state_verified=yes | 全部确认；restore_uncertain=no、final_state_verified=yes |
| 次后复核 | 原枚举同一设备正常 started，无残留引擎进程 | 原枚举同一设备正常 started，无残留引擎进程 |

完整脱敏聚合及确切报告 SHA-256：`tests/fixtures/rc28-wired-raw-evidence.json`。第一次 report 为 `937278C8C940E9D1C9B2BC3F331BB10F76821CA802D032865286B497645F33D2`；第二次 report 为 `49B3A891F443CADDDE9BFA6E64E0A91E4E08D6C48C33F0AAC53D623F595EA42C`、completion 为 `33BD86547C7FCB663946323EABA4FEEA82935027A1CC7DCACDAA4F6F4A296EA1`。两轮 stderr 空。未保存原始输入、单帧数据或设备/用户标识。记录只证明该有线候选读取原生输入报告、独立 LT/RT 0..255、同原 owner 恢复核验成功；不把报告速率当物理扫描率，也不将程序OK当全部按键/轴映射通过。两次均只发必要查询/恢复 raw flag，不发马达、机械、灯光、USB/IP、HidHide 或音频操作，之后原始普通 EXE 未改。本历史证据不会自动开放任何功能或授权重跑。

下一步应先在软件中复用严格 raw 解码和现有 driverless `attach=false` 的 DS 预览：验证合成逐键/逐轴方向、LT/RT 独立、缺帧和断开中性、120ms 到期/新代际拒绝与已确认 neutral barrier；无需再接真设备。实际全键、摇杆各轴与方向的验证需要另一明确单次用户授权，按有限观测窗口分步骤，不将零活动误判功能缺失，预检/恢复原安全合同保持。真实 DS attach、HidHide、无线 raw、机械扳机输出或灯光仍未验证/未开放，各需要独立证据与用户授权；软件 DS 预览和此处真实 raw 输入不是已实现 DS 物理兼容。


## 后续完整输入映射的软件验收与有限实物验证计划

本轮从 [SDL release-3.4.0 V2 input decoder](https://github.com/libsdl-org/SDL/blob/release-3.4.0/src/joystick/hidapi/SDL_hidapi_flydigi.c#L3418) 核对报告去掉 ID 后的标准键、D-pad、四根 i16 轴及两根 u8 扳机偏移；独立测试按 EF 单 bit 和**字面 33B ASB 报告 oracle**逐项验证 ABXY、LB/RB、L3/R3、View/Menu、八向 D-pad（冲突方向中立）、每根摇杆独立正负/中点/量化边界、每侧扳机 0..255 及数字阈值 30/31、组合输入与未知扩展键/PS/触摸/体感隔离。保留旧北通 XInput 映射、既有 attach=false integrated preview、120ms 新鲜度、断开终止、确认中性后才能恢复等合同；不重写实际输入/输出或扩大生产权限。此前真实 LT/RT 的观察仍只绑定原候选。

为有限的下一轮原生输入实物验收，独立 lab 的同一既有 CLI 额外报告两个**聚合字段**，不修改命令、时间窗口、校验、恢复或真实输入处理，不记录原始报告、轴样本、时序或事件序列：

- `basic_buttons_single_seen`：仅恰好一个解码后的标准数字键时才把该位加入并集。原 `basic_buttons_seen` 并集不变。位0..9分别 A/B/X/Y/View/Menu/LB/RB/L3/R3，位10..13分别 D-pad 上/右/下/左；斜向和组合不作单键命中。数字键摘要独立于模拟扳机。
- `axis_direction_frames_neg_center_pos`：原始 EF 四轴 LX/LY/RX/RY 每轴三个累计帧数 [负, 中心, 正]，边界为 <= -8192、(-8192,8192)、>=8192。小幅漂移不占正/负；每轴三计数之和等于有效帧数。原轴活动帧计数和其他报告字段不变，所有计数仅在原 6 秒绝对观测窗口接受的有效 EF 内更新。

若之后用户明确单独授权真实测试，先重新由 CI 独立构建、验明源码/产物与单一有线设备、固件、服务占用，仍用现有 `--flydigi-raw-observation-probe-v1 <exact path> <container> --confirm-raw-observation`、独立单次锁、可见 READY 后操作，最多固定6秒。建议分组而非在一次窗口催用户完成全部：

1. 数字键覆盖按需要分成 A/B/X/Y（单键期望并集 0x000f）、LB/RB/L3/R3（0x03c0）、View/Menu（0x0030）、D-pad 四个单方向（0x3c00）；组内依次按下并松开，不按组合。各组只证明预期单键均曾出现，不能把无时间序列的聚合并集冒充用户动作与每个物理标签的一一对应；若实际疑似串键，须另行针对单个键验证。
2. 摇杆每个窗口只操作**一根**且两个不对称方向（左、下；或右、上），另一根不动，中间松回中心。若确需双轴两符号完整确认，分别左摇杆及右摇杆各两窗口：按原 EF/ASB 方向约定，左为 X 负/右为 X 正，上为 Y 负/下为 Y 正。正负计数与未操作轴的中心计数用于发现符号、轴或摇杆串扰，不能证明精密校准/死区或采样率。不凭一次全摇杆活动认定方向正确。

每次显示清晰的当前分组及动作，得到用户事后确认，验证原状态恢复；若无授权、占用/身份改变、输出未知或恢复未知就停止，不重试。上述方案制定时尚未执行，以下另记实际已获授权的数字键组，不授权马达/机械/灯/音频、无线 raw、虚拟 DS/USBIP/HidHide。离线与历史真机输入不能自动开放生产 DS。


## 2026-12-31 六次有线数字键分组历史观察（不再继续实体测试）

本轮仍仅 APEX5 type128 / 7.0.4.5 / 37D7:2501 有线同原 owner，独立 clean 源码 `926d03d7fece0bcb399c98809fcf28e3a20113a5`、版本1.3.0-rc.28、唯一 `lab-raw-probe`、离线锁定双构建匹配；2,245,120 bytes，SHA-256 `C103170C1D41FECED1CF8EAC3D5AAF5A010689660974D4423CF0DB6D4F227982`。它包含新增聚合字段，与前述 LT/RT 真实证据的候选 B309... 不同；不改写其历史或用软件回归代替新候选真机结果。

| 单次授权组 | 实际开始/结束 UTC（同日） | 有效帧 / reports/s | 单键并集 | 用户回执与结论 |
| --- | --- | --- | --- | --- |
| ABXY | 10:01:05.0055641 / 10:01:11.2834673 | 3284 / 547.3 | 0x0007（目标0x000f） | 用户说 Y 很可能未赶上6秒，不判故障，也不记四键全通过 |
| 单独 Y 补测 | 10:02:53.0445567 / 10:02:59.2597701 | 3292 / 548.5 | 0x0008 | 用户单独授权并报告完成；并集仅Y位，未记录动作时序 |
| D-pad 首轮 | 10:08:41.9558302 / 10:08:48.2124138 | 3282 / 547.0 | 0x3c00 | 用户报告按错，不冒称正确顺序 |
| D-pad 补测 | 10:09:57.7645005 / 10:10:03.9886176 | 3285 / 547.4 | 0x3c00 | 用户明确确认按上、右、下、左，四单键位出现 |
| LB/RB/L3/R3 | 10:12:40.3813332 / 10:12:46.5682609 | 3291 / 548.5 | 0x00c0（目标0x03c0） | 用户确认未按下L3/R3、此前按错，不将缺失位判硬件故障 |
| 单独 L3/R3 补测 | 10:17:39.0303595 / 10:17:45.2669920 | 3261 / 543.5 | 0x0300 | 用户另授权并报告完成，左右摇杆点击位均出现 |

六次实际退出码都是0、stderr空、原raw未启用且本次设置/读回及同原 owner 恢复/读回完整确认，`restore_uncertain=no`、`final_state_verified=yes`；之后原始PnP/容器仍一致且started、0残留引擎。每次接受窗口仍为固定6秒；Y组实报循环6001ms不扩展接受边界。普通根EXE和各历史报告未改。全部 UTC、原始聚合报告及completion的 SHA-256、单键并集、四轴活动和三个方向累计帧、用户回执摘要及恢复证据统一记录在既有 `tests/fixtures/rc28-wired-raw-evidence.json` 的 `digitalCoverage` 节点，由同一CI历史合同校验（不触真实设备）。

合计标准数字单键独立出现位掩码 **0x3fcf**（ABXY、四方向、LB/RB/L3/R3），没有观测 View/Menu 的0x0030。组内无序并集不是每个物理标签与 bit 的一一真机对照；单独Y组仅Y位出现，其他组按用户确认分级。所有六次每轴均100%位于±8192中心区间；末组严格原始全零中立数为0，但所有轴仍落在中心区间，不能据此判未松键、摇杆故障或精密校准。新候选六次LT/RT为0..0且未测试行程，不继承旧候选0..255真机接受结论。四轴方向、精密死区/幅值、View/Menu、扩展键、真实DS attach、机械、灯、无线等均未证实，不开放。用户已明确结束本轮实体操作并表示已经拔掉手柄，下一阶段仅软件。

未来若用户主动要求且独立授权方向验证，不需一次测试全部方向：两组各三次按压并回中，可设计左X/左Y/右X/右Y的跨组有符号签名分别 `(-,0),(0,-),(+,+),(+,-)`：组1左杆向左、右杆向右、右杆向下；组2左杆向上、右杆向右、右杆向上。每轴预期符号计数应非零，未操轴仅中心，不出现反向/跨轴明显活动（raw X向右正、Y向下正）。两组签名即使整体反号也不互同，可检出轴交换及符号反转；但三轴未观察双方向，不能假装完整真机双端/校准。只做完全互补的两轮则最多两个签名，无法区分同号轴交换。无需为此现在通知用户或启动任何实体操作。
