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
- 本轮没有运行真实 CLI、ignored 探针、真实 HID 或任何马达输出；`direct_vendor` 的 15 个单测全部使用 fake transport，真实输出必须记为 **NO**。

## 后续整合边界

- 当前没有正式连续音频 session 入口；`GripPacer` 仅提供纯离线的 50 ms 节流、重复值合并、零优先、单待发槽和 200 ms watchdog 语义，供后续 session 接入。
- DS 兼容与机械扳机不在本轮实写范围。后续可先做纯离线协议 fixtures：SDL V2 32 字节 raw `04 5A A5 EF`（独立 LT/RT 原始偏移 16/17，axes 4/6/8/10，buttons 12/13/14/15，gyro 18/20/22，accel 24/26/28）和机械 `0x51` 的 Normal0/Race1 typed encoder/单侧归零。它们不会自动启用 raw/takeover，不尝试 mode 4/5 或 `0x52`，也不会把 IG 合并 Z 猜成独立 LT/RT；机械效果具有持久性，必须另行授权、回归和人工确认。
- 正式 session 接入前仍需验证真实物理手感、断电/拔线后的停止时间、长期 watchdog、与桌面 host 的生命周期和用户手动恢复流程；本轮不声称这些已经验证。
