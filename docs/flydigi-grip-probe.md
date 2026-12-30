# 飞智 APEX 5 有线握把一次性探针（direct_vendor）

本页记录 `engine/src/win/direct_vendor.rs` 的独立、显式确认的有线握把诊断入口。它是后续正式会话输出之前的窄范围工具，不是应用启动路径，也不是连续音频输出实现。

## 授权与协议来源

实现只独立使用公开协议事实，不复制厂商二进制、资源或专有 APEXtoDS 代码：

- [OpenFlydigi PROTOCOL.md §2、§7](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/PROTOCOL.md)（CC0-1.0）：32 字节帧 `03 5A A5 <cmd> <len>`，info `0x01`，grip `0x12`，以及有线 Apex 5 的实测字段。
- [OpenFlydigi motion.py](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/flydigi/motion.py)（MIT）：command-1 回复的设备类型、连接类型和主固件字段位置；info 请求采用公开实现的 `len=2` 和 checksum `0x03`。
- [OpenFlydigi effects.py](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/flydigi/effects.py)（MIT）：`0x12` 握把帧 `len=6`、左右 u8 电平、无 checksum。
- [SDL release-3.4.0 SDL_hidapi_flydigi.c](https://github.com/libsdl-org/SDL/blob/release-3.4.0/src/joystick/hidapi/SDL_hidapi_flydigi.c)（zlib）：V2 haptic 帧形和 16 位到 8 位的高字节转换。该文件中的输入停顿限制属于 SDL 实现，不是本探针的连续输入入口。

## 真实 CLI 入口（本轮未执行）

仅在 Astra 获得用户单独确认本机测试后，使用精确枚举路径和容器手动执行一次：

```powershell
bt-haptics-engine --flydigi-grip-probe-v1 `
  '\\?\hid#vid_37d7&pid_2501&mi_02&col01#<instance>#{4d1e55b2-f16f-11cf-88cb-001111000030}' `
  <32位非零容器十六进制> --confirm-wired-low-pulse
```

- 参数必须严格匹配；缺少确认标志、额外参数或非 `MI_02&COL01` 路径都不会进入硬件路径。
- 公开 `PROTOCOL.md` §7 的 TX 摘要片段显示 `03 5A A5 01 00`，而同提交的 `flydigi/motion.py::request_info` 实际构造为 `len=2`、checksum `0x03`。本实现采用后者；本轮未在真机确认该差异，若 info 无回复会在发送任何非零输出前安全失败，不会试探第二种命令。
- 路径只允许精确 `VID_37D7&PID_2501&MI_02&COL01`，可带精确 HID 类 GUID 后缀；拒绝 `IG_*`、`MI_02&COL02`（FFEE）、其他 collection、错误 VID/PID 和恶意尾。
- 不调用 XInput，不按 PID-only 选择，不扫描/试探未知命令；本入口只存在 `0x01` info 和 `0x12` grip 两种 typed 帧。
- 探针先取得跨进程专用 mutex（`Local\BT-Haptics.FlydigiGripProbe.v1`），再以 `share_mode(0)` 独占打开原始 HID handle；打开失败会提示先退出旧 BT-Haptics、飞智空间站、Steam 等占用者，不会强占或修改权限。
- 持有同一个原始 handle，不重新打开；写前复验 Configuration Manager 的 HID FFA0 → USB `MI_02` → USB composite 三节点、同非零容器、present/started、精确 wired bus 描述、唯一同型号父设备/唯一 FFA0，以及原 handle 的 HID 属性、caps 和 Windows HidP_GetValueCaps 值描述。
- HID caps 必须为 `FFA0:0001`、输入/输出 32 字节、feature 0；Windows 公开 `HidP_GetValueCaps` 必须精确证明单一 input report `04` 和 output report `03`、各 31 个 8-bit signed value、无其他值或按钮 cap。该规则来自本机零访问元数据实测；Windows 的 hid.dll 不提供 `HidD_GetReportDescriptor`，不依赖不存在的入口。

### 无 I/O 的实体元数据预检

`bt-haptics-engine --flydigi-grip-preflight-v1 <exact-hid-path> <container-hex>` 仅使用零访问权限、共享元数据句柄，调用与实际探针相同的 PnP 父链和 HID caps 验证。此命令不读真实输入报告、不请求写权限、不清除输入队列、不发送设备指令。通过只证明目标身份与报告结构，不证明握把输出或固件协议。

## 固定低幅序列与归零

成功通过身份和严格 info（有线、Apex 5 SKU 128/129/133/134/135/136、主固件 BCD 7.0.3.1 或更高的 major 7（未知新版架构会拒绝））之后才发送非零输出：

1. 在原独占句柄清除旧输入队列后，只发送一次 info `0x01`。有界读取匹配 report `04`，跳过不相关原始输入和 ACK，严格解析；失败则停在此处，绝不发送非零或尝试第二种请求。
2. 写握把零帧（预归零）。
3. 等待至少 50 ms，写左握把 `26/255`（约 10%），请求保持 200 ms（操作系统与 HID 清理可能产生额外延迟）。
4. 写零帧，等待至少 100 ms。
5. 写右握把 `26/255`，请求保持 200 ms（操作系统与 HID 清理可能产生额外延迟）。
6. 写零帧并结束。

强度固定为 `LOW_LEVEL=26`，不提供 CLI 可调强度。所有读写使用有界 overlapped I/O；取消/超时后先 `CancelIoEx`、等待 completion，未确认完成时保留 buffer/OVERLAPPED/event 生命周期并将 I/O 标记为不可继续。Ctrl+C/Ctrl+Break 由探针捕获并检查，在等待周期内轮询取消。任何失败、取消或身份变化在已经尝试过非零写之后，只对同一个原始 handle 做一次尽力归零；不重试、不循环、不切换到其他设备。若归零也失败，报告 `zero_uncertain=yes`。

## 结果与风险

- `zero_ack_confirmed=no` 是本实现固定的保守结果：公开资料对 ACK 字段/成功标志存在歧义，本探针只报告传输写成功和零写成功，不凭 ACK 声称实际振动强度或用户手感；`user_feel_verified=no`。
- 正常结束时报告 `zero_write_success=yes`、`zero_uncertain=no`，仍需要用户目视/手感确认。失败时 `output_may_have_occurred=yes` 表示可能已经发出过非零脉冲；`zero_uncertain=yes` 表示最后一次归零写未被确认，存在马达仍转动的物理风险。
- **紧急处置：** 若探针异常退出、设备在非零脉冲期间失联、归零失败或无法确认停止，立即手动拔下 USB 数据线/接收器或让手柄断电；不要等待软件重试。正常低幅脉冲的强度很低，但不同固件/马达的物理停止时间未由本项目验证。
- 运行前关闭旧 BT-Haptics worker、飞智空间站、Steam 等可能占用同一 HID 的软件；探针不会强制关闭它们。不要在用户正在使用手柄或播放器时运行。
- 自动化单测全部使用 fake transport，不运行真实 CLI 或 HID。独立用户授权真机短脉冲见下。

## 正式连续握把音频路径（产品集成）

`engine/src/win/direct_grip.rs` 的 `DirectGripSession`/`OutputTransport`/`GripOwnerFactory` 已由新的产品 typed route `--flydigi-direct-grip-v1` 使用，worker 在 `engine/src/win/flydigi_direct.rs`。旧 `--flydigi-grip` XInput 槽位 worker 仍保持 `FLYDIGI_OUTPUT_UNVERIFIED` 硬拒绝，不自动启动，不依赖 XInput 槽位绑定。

- 正式 owner 复用 `direct_vendor::DirectHidOwner`：同一跨进程专用锁、独占原 handle、相同 PnP/容器/BusReportedDeviceDesc、HIDP typed caps、唯一性、严格 INFO `0x01` 校验；正式连续会话另外限制已真机验证的标准款 type 128、固件 `7.0.4.5`，不把可识别的其他SKU/版本直接开放。`verify_info` 成功前不创建任何 `0x12` 写入路径。
- `SessionGate` 要求音频已启动、握把设置开启、非纯净模式、正常 session name、父进程存活、host lease 有效；门控不通过时不会调用 `GripOwnerFactory::open`，也不会持续写零。正式入口需由 host 先建立正常 session name/parent lease/audio settings 生命周期，再调用 `start_with_factory`；本轮没有解除任何旧 gate。
- 音频值经 `grip_dsp_to_levels` 高字节映射并硬限制在 `64/255`（25%），配置不能抬高；最小写入间隔从实际完成时刻计算，硬限制为 50 ms（20 次/s），显式退振优先。只有单个最新 desired 槽，重复值合并、无积压；稳定音频靠 `last_audio_at`/`last_host_at` 的 freshness watchdog 保持，不会因 `last_sent` 超过 200 ms 而周期性归零。音频 stale 不超过250 ms、host stale 不超过1 s。任何稳定输出也每250ms复验物理身份。短暂无音频包不是会话结束；超过音频stale即归零并仅在同一owner上等待新鲜音频，不重新绑定。
- `last_confirmed_output` 只在写入返回成功后更新；`possible_dirty` 在任何非零写尝试之前置位（超时/错误也可能已输出）。stop、设置关闭、纯净模式、父进程/lease 失效、端点 generation 变化、音频断流/暂停、身份变化或写错误都只对原 owner 做一次归零；不确定时进入终态 `Faulted` 并报告 `zero_uncertain`，不静默重试、不重开、不选择其他 path。`zero_ack_confirmed` 与 `user_feel_verified` 固定为 false；新非零尝试清除过去的zero成功状态。显式停止为主，Drop仅对仍dirty的活跃原owner一次紧急零化。
- fake `OutputTransport` 测试覆盖：纯/无握把/未启动不打开 owner、INFO 失败无非零、高字节限幅、20 Hz 与最新值合并、稳定音频不误关、stop 零优先、写失败/超时后的单次归零、断连归零失败、owner/身份变化、端点切换和 host/audio freshness。所有单测均为 mock，不创建真实 HID 或输出。

### 产品启动、lease 与状态边界

- Desktop 扫描使用零权限 metadata 验证精确有线 `37D7:2501`、`MI_02&COL01` FFA0:0001、32/32/0、input report04/output report03 typed ValueCaps、同非零容器 USB composite/MI02 父链、present/started、精确 wired bus 描述、唯一物理父设备/唯一 FFA0；不发送 INFO、不读输入、不写设备。`directGripCandidate` 只是候选；启动时 `Session::start` 再调用 `hardware::direct_grip_ready` fresh metadata 复验，不信任客户端 JSON。
- Host 为 Flydigi 创建独立共享 lease mapping（`engine/src/flydigi_lease.rs`，64 字节，magic `FLGR`、version 1、state、u64 owner token、host `GetTickCount` u32、endpoint generation、u64 parent birth；名称固定前缀 `Local\BTHaptics.FlydigiDirectGripLease.`）。Host 在 active run 的后台监控 tick 刷新；stop、错误、纯净/非 direct route 立即 invalidate。engine 只读验证前缀、token、parent birth、state 和 `GetTickCount` wrapping 1 秒 freshness；不刷新 lease。启动还通过原 parent handle 与 `GetProcessTimes` 校验 parent birth。
- Host 新 typed route 参数为：`--flydigi-direct-grip-v1 NAME PARENT_PID PRODUCT_ID PATH CONTAINER LEASE_NAME TOKEN_HEX PARENT_BIRTH`；只有严格 profile/settings、正常 WASAPI capture、lease、parent、owner 身份与 INFO 全部通过后才发送 `READY` 或非零输出。worker 不自动重连或切换 path。
- 默认不自动运行；用户必须显式启动 custom/deep 双握把连续音频。Pure 仍是无应用输出的传统直通；肩键、扳机、机械阻力、适配器输入、全感、DS、浏览器 rumble、4 路马达和厂商 API 均未启用。UI 文案显示 4 个物理反馈位置，但可控握把 2 位置仅为已验证短脉冲候选，持续音频待验收，兼容硬上限 25%；只有真正 `READY` 后显示运行/owner verified。

## 后续整合边界

- 现已接入正式候选入口（仅用户主动启动、精确有线型号/固件复核）。旧 XInput route 仍拒绝真实输出。真实低幅左右单独短脉冲已验；持续音频、拔线停止、长时间 watchdog 及用户恢复流程仍需真机验收。
- DS 兼容与机械扳机仍不在实写范围。纯离线 V2 decoder 已见 [飞智 DS V2 纯解析](flydigi-ds-v2.md)；`0x10` transport flags、机械 `0x51` Normal0/Race1 typed encoder/单侧归零仍为后续计划，不发送 raw enable/takeover、不尝试 mode 4/5 或 `0x52`，不把 IG 合并 Z 猜成独立 LT/RT；机械效果具有持久性，必须另行授权、回归和人工确认。
- 正式 session 接入前仍需验证真实物理手感、断电/拔线后的停止时间、长期 watchdog、与桌面 host 的生命周期和用户手动恢复流程；本轮不声称这些已经验证。

## 独立真机短脉冲验收（2026-12-30）

实际唯一有线 APEX5 `37D7:2501`、固件 `7.0.4.5`、MI02 COL01/FFA0:0001 通过零权限 metadata 预检。用户独立授权各次10%/200ms试验，所有左/右及归零写成功，无误发或自动重试；短间隔初次感知不清，第三次确认实感，第四次确认完全停止。用户再授权仅增加间隔至2秒，隔离实验从 `057ee66` 构建，SHA-256 `73ACFF1EA6FA615E897CD4865C9414E045CD7DA489BC21C6E45A07CC79CD5555`，真实过程2507ms，16:02:53用户明确确认左右单侧分别震动。故已验证**当前有线/固件的独立左右短脉冲**；不宣称连续音频、无线、机械扳机、DS或此次具体物理停止延迟已验。没有读取握把ACK，因此归零发送成功与物理手感分别记录。自动化仍只用mock，不发真机指令。

## 产品候选独立回归（不接触实际设备）

Host lease 固定会话 UUID / token / parent birth，头部只发布一次、仅原子刷新 tick；撤销不可被刷新复活。Engine 实际通过 Win32 进程查询权限测试，启动前及 INFO 后重新读 lease，捕获后再确认，故障/停止优先回零，实际写入频率及归零结果分开记录。Web 只接受完整 typed 有线扫描证据；真实页面的显式 start/stop 在隔离 Chromium mock 验证，未调用实际服务或手柄。尚未宣告连续音频真机通过。
