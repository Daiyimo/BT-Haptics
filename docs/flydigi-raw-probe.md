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
- 初态 `controller_data` 必须为 on、`third_party` off、holder 为空，否则 fail closed。raw 已经 on 时绝不修改；raw off 时只开启 raw，随后在同 owner 用 0x10 读回，确认除 raw 外 flags 不变；失败立即恢复自己修改的 raw 原值并再次 0x10 验证。
- 成功启用后固定 6 秒绝对观察窗口（READY 后单调时钟）；身份复验后、每次读取前及完成后重验期限，达到期限不开始新读或统计迟到帧。Windows I/O 取消、身份复验和随后恢复仍可能耗时，elapsed_ms 如实记录观测循环实际耗时，不能据此宣称硬实时 6 秒退出。仅接受 `04 5A A5 EF` 并复用 `flydigi_ds` 严格解码；报告只含有效帧数、新鲜率、基本按键出现、LT/RT 是否分别变化、独立变化样本数、中性样本数和各轴活动帧数，不保存/输出用户详细原始输入。
- 只有原 handle 的当前传输状态再次核验、非 raw flags 不变且 holder 为空，才允许最多一次恢复写；已与原状态完全一致时仅确认读回、免写。已见其他 holder/非 raw flags 变化、读回不明或设备丢失时保守停止，绝不追抢或自动重绑。原 raw 已开启则不改 flags，观察结束也仅查询原状态。取消不会取消必要的同句柄有界最终核验；恢复未知明确报告 `restore_uncertain`，无法确定原状态就不宣称成功。报告区分 `restore_attempted`、`restore_write_attempted`、`restore_write_ok`、`restore_readback_ok` 和 `final_state_verified`；未尝试写与写失败不是一回事。第三方权限开启、holder 非空或 controller_data 关闭时绝不尝试启用。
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
