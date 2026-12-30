# 飞智八爪鱼 5（APEX 5）Phase 2 只读真机候选

**当前版本只提供检测、候选输入观察和诊断。物理 XInput 槽位绑定未经真机确认，因此应用主动马达输出保持关闭。** APEX 5 的传统游戏 XInput 震动不由本应用控制，纯净模式不会创建音频或输出 worker。测试中的双握把 DSP、模拟 16 位输出和归零只代表软件路径，不代表真机通过。力反馈扳机、原生 M 键、体感、配置写入、四路 VCM、DS 兼容、UDP 触觉均未开放。

> **后续阶段更新：** Phase 4 已在严格实体验证后新增 IG_00..IG_0F HID 固件映射只读输入（历史 wire `source=ig00-hid-mapped`，实际组见 `interfaceGroup`），详见 [APEX 5 Phase 4](flydigi-apex5-phase4.md)。下文“不读取真实 HID/不扩大为 Phase 3/4”是 Phase 2 的历史范围说明；当前版本仍不开放真实飞智输出、XInput slot 绑定、厂商写入或原生反馈。

## 公开证据与边界

- [飞智官方 PC 连接说明](https://help.flydigi.com/docs/tggqkqa75afq8qfo)：有线和 2.4G PC XInput；非 DInput。
- [SDL 固定提交](https://github.com/libsdl-org/SDL/blob/1edd62c75c12cbcac6479a52cf8a15284dfa8d7c/src/joystick/usb_ids.h)（Zlib）：37D7:2501 与 FFA0。
- [OpenFlydigi 固定提交设备研究](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/docs/research/devices.md)（CC0）：APEX 5 与 APEX 6、Vader 型号及力反馈扳机的区别；相关源文件需逐文件检查 MIT/GPL 等许可证，本轮未复制协议实现。
- [Linux HID 驱动提案](https://lkml.iu.edu/2612.1/14207.html)（提案，不是 Windows 驱动保证）：37D7:2501 USB/接收器，MI00 XInput、MI01 键鼠、MI02 vendor FFA0；蓝牙可能呈现 045E:02E0。
- 本地 APEXtoDS 与飞智 5.1.0.12 官方引擎仅作为产品能力研究，不将其专有代码、二进制或素材纳入项目源码或公开发行物；可选本机 sidecar 见下。APEX 5 的力反馈扳机不等于 APEX 6 Pro 的四个独立 VCM。

## 只读检测与身份边界

检测精确 37D7:2501 USB 父容器及同容器 MI_00 PnP 设备。MI02 支持真实 Windows COLxx 复合 HID 路径，读取 HidD_GetAttributes/HidP_GetCaps，只有真实 UsagePage=0xFFA0 的采集表面是候选识别证据；其他 TLC 不当作控制接口。MI01 键鼠记录但不打开。拒绝 20BC:2501、37D7:2502、37D7:2401、045E:02E0 及伪 MI_FFA0。

页面可显示候选卡、USB 父/MI00/FFA0、全部四个 XInput 槽位在线及 VID/PID、各 HID 描述符和报告长度。没有唯一完整证据时，不关联候选输入；即使观察到唯一精确槽位，也仅是共存相关性，不能证明物理绑定。candidate=true、verified=false、outputVerified=false，读取到的输入标为未绑定观察；GUI 及 host/API/真实 engine CLI 恒拒绝应用主动震动。浏览器禁止飞智自动绑定和震动。连接是 USB 或 2.4G 未区分，不能按共享 PID 猜测。

独立每物理容器设置键：SHA-256("37D7:2501" + NUL + 容器 ID)，文件 flydigi-37D7-2501-<id>.json，不读取北通全局 legacy/PID-only/profile 及其备份。北通原有路径不变。双握把连续模式的配置与 fake DSP 可测试，但实际输出被冻结，包括深感/自定义；全感、虚拟 DS、扳机协议不可用。通过用户明确选择的纯净模式，始终不启动任何应用音频/马达 worker。

## 页面选择与共享型号图

- 后台扫描始终更新权威物理清单，不因脏草稿或活动会话跳过，也不附带 `activity=1` 电量读取。默认优先 `ready+input`、`grip+input`、候选输入观察、待机；首次打开活动会话优先会话 owner。用户显式选择、脏草稿和会话 owner 不被自动切换覆盖，改选其他设备仍走原有确认。
- 选中设备暂离或失联时，实际列表不保留幽灵项，物理目标为 `null`，仅以独立快照展示并保留草稿，不进入演示模式。保存、重置、预设应用、会话启动、马达测试、序列号/配置档位与浏览器输出等入口由真实 handler 再次守卫；停止会话按真实 owner/sessionId 执行。同一 ID 重连恢复草稿，不自动写入。
- 首页、侧栏和原生测试共用 `gamepad-model.js` 的型号与图形选择。APEX 5 使用项目自绘的中性矢量图 `flydigi-apex5-generic.svg`：中部显示屏轮廓、A 下/Y 上/X 左/B 右的标准布局，右摇杆、左摇杆、十字键、肩键和扳机坐标与监测叠层一致。未知或未匹配型号使用中性 `public-pad.svg`；无物理目标且没有 browser-only 未知输入时，原生测试显示 `/kunpeng706d.png` 的“北通鲲鹏70 6D · 未连接预览／默认示意”，沿用原 706D 坐标与静态 M 区，但不显示连接、输入高亮或马达数据；出现未知/未绑定浏览器输入时切换为中性示意图和数字观察，输入列表变化与 `bth:device` 事件都会更新图。演示场景保持原鲲鹏 70 6D 图。已有北通 `pad/` 真图与仅 M 键的物理叠层、DS 兼容的独立 PS5 图和布局均不变。已明确型号的北通若没有可信 `art`（且不是 KP70C/明示 706D）使用中性示意图，不再借用 706D 外观；显式 KP70C 或 `kunpeng706d.png` 仍保持原 706D 图。`local-art` 可选包只把演示、显式 KP70C 或明示 706D 的首页与侧栏回退换为本地 `device-kp70c.jpg`；原生测试继续使用坐标校准过的 706D，缺失图与未知型号始终使用中性图。
- 可选本地 APEX5 sidecar：仅当 exe 同级的固定文件 `local-art/apex5.png` 存在且通过长度 146667、PNG 签名/IHDR 492×340 与 SHA-256 `923464E07DABE43A2FEB8B2606337B5A5968B4562B69F3A2730066E6FCF4F320` 校验时，启动器在 classes/identity 之前缓存该字节并添加 `local-apex5-art` class，固定路由 `/apex5-local.png` 才返回 `image/png`；缺失、非法、不可读或异常 reparse/symlink 均 404 并回退通用 SVG。该资源由用户本机 Flydigi Space Station v5.1.0.12 提供，已核验对应其正常静态资源 `resources/app.asar` 内 `/.vite/renderer/main_window/images/products/legacy/k5/128/main.png`（`k5/main.png` 同字节），标准 APEX5 而非 f5/VADER；放置 sidecar 后重新启动 BT-Haptics 生效；版权归原权利人，本项目不复制、不嵌入、不打包、不再分发，也不声称拥有再分发权或确认具体皮肤变体。本地照片使用独立 `APEX5_LOCAL_LAYOUT`：492×340 全帧均匀缩放到 900×650，x=0、y≈14.02439、宽 900、高≈621.95122；仅精确 APEX5 且 sidecar 可用时首页/侧栏/原生测试共用 `/apex5-local.png`。View/Menu 使用测量中心和 ±38° 斜置，LB/RB 为保守顶部近似，隐藏 LT/RT/Home 与 M；正面 logo 不推断为 Home。通用无 sidecar 仍使用基线 SVG 与 `APEX5_LAYOUT`。`/local-art/` 被 git 忽略，不参与构建或公共发布。
- APEX5 的已公开型号事实是双握把震动和双机械力反馈扳机，即 4 个物理反馈位置（不是 4 个 VCM，也不是 4 个可独立控制的音频通道）。能力 DTO 将双握把和双扳机 presence 标为 present，肩部 absent；`audio.maxChannels=0`、全部音频位置 unavailable、`physicalBinding=unverified`、原生全 false、机械阻力为 documentedIntent、扳机振动 unknown；`output.applicationEligible=false`、`hardwareVerified=false`。旧顶层 `channelCount=2` 仍只是双握把 DSP 候选名义值，不能解释为“手柄只有 2 马达/无力反馈”。有线 `transport=usb/receiver=absent`、无线 `receiver/receiver`、未知 `unknown/unknown`；连接证据不等于真实输出授权。参见官方飞智扳机设置说明：https://help.flydigi.com/docs/wh87ym595nggy2p4 。
- 飞智原生测试以严格绑定的 IG_00..IG_0F 固件映射只读输入为主；未绑定时显示未绑定 XInput 观察，可列出数字与映射表但不点亮物理图。若当前物理目标是精确 APEX5 且用户显式从测试设备下拉选择标准浏览器 Gamepad，则允许使用同一 APEX5 模型布局/照片作“浏览器 XInput 观察（非物理绑定）”的显示层：仅 ABXY、方向键、双摇杆、LB/RB、View/Menu、LS/RS 和摇杆可亮，LT/RT 仅作浏览器逻辑数值，Home/M/体感/独立原始扳机不可读取；不会自动绑定 generic Xbox 别名，不启用原生/浏览器震动，也不改变能力、访问、绑定、马达守卫或 DS 兼容路径。显式观察在来源、目标、浏览器选择、断开/重连或 DS 切换时清除旧样本/高亮；无识别型号或非标准映射保持中性/数字显示。`candidate=true` 与 `outputVerified=false` 保持 fail-closed。浏览器自动回退只接受无显式 VID/PID 或厂商冲突的 generic Xbox/XInput，并再次要求单输入、单当前物理设备、唯一选中、未 attached、非只读；不同 PID、同 PID 多实体、身份冲突和飞智继续禁止自动绑定及输出。本地照片只改变外观与热点几何，不改变能力、访问、绑定或输出限制。`physicalBinding()` 为后续 IG_0x 只读映射绑定预留判定接口；本轮不读取或写入真实 HID，不扩大为 Phase 3/4。

## 真机验证顺序

1. 仅连接一只 APEX 5，有线与接收器分别测试；记录型号、固件、容器、USB MI00/01/02、实际 FFA0 TLC、报告长度、XInput 四槽和 VID/PID，确认页面候选状态与只读输入。
2. 确认标准按键、摇杆和模拟扳机输入。再接普通 Xbox、北通、同型第二只，进行读-only 拔插/休眠唤醒、重复槽位测试；无确认绑定不输出。
3. 需要经过可靠物理绑定验证才能启用实际输出。研究受支持的较新 Windows GameInput 直接 device identity（v4 GetContainerId/GetPnpPath/GetXInputDeviceIndex），先核查运行时版本；本轮不安装或升级运行时，不根据候选共存推断绑定。
4. 只有完成可靠绑定及获得用户明确测试授权之后，才做短、低强度、左右握把单独测试，验证失联后不误写及正常停止清零；当前候选不能执行该步骤。

所有离线回归不调用真实 XInputSetState，不改板载配置、安装驱动、不打开厂商控制接口执行报文。真实硬件、打包浏览器 E2E 和远端 CI 的验证结果独立记录。
