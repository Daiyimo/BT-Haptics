# 飞智 APEX 5 原始输入观察探针与离线机械/DS 映射

本页记录 `engine/src/win/flydigi_raw.rs`、`engine/src/win/flydigi_force.rs` 与 PadLink 标准 DS 输入映射的离线范围。**本轮没有运行任何真实探针、虚拟设备、驱动或 launcher。**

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

先冻结精确提交并使用独立本地源码工作树；在其根执行 `tools/build-raw-probe.ps1 -ExpectedCommit <40位提交SHA> -OutputRoot <独立全新普通本地目录>`。脚本严格离线/locked，唯一 `--no-default-features --features lab-raw-probe`；串行软件测试和strict Clippy，两个独立release target的x64 PE、互斥静态标记及SHA完全相同才生成raw-engine-build-info.json。清单绑定唯一特性、来源commit/clean、锁文件、实际文件名/哈希/大小和无硬件日志证明。该程序本身绝不执行（包括空参数），不复制到任何玩家构建、根EXE、GitHub Release或用户设备记录目录。普通、日用、接收器实验的实际引擎还必须以静态PE门禁验证raw-disabled标记且没有raw独占READY/确认/报告字段。
