# BT-Haptics | DualSense 桥接自动识别四通道与六通道

**交付状态**　设计评审稿 v1，供下一位实现 Agent 直接执行。本文及[配套 PID 测试数据](./dualsense-auto-routing.matrix.json)仅描述目标行为。未修改运行时代码，未连接手柄做实验，未确认游戏兼容性。除明确标为基线的描述，字段、阈值和交互均为拟议方案。

## 1. 决策和交付边界

**可以自动识别。** Windows 上先用已知 VID/PID 决定设备支持的输出协议，再用实时枚举确认可写 HID、唯一 XInput 输入、选中的物理实例以及驱动。将“可发送虚拟 DS 输入”“可写哪几种物理反馈”“能否隔离/读取体感”分开判定。同一安装包、同一入口，用户无需选 4D 或 6D。型号识别只读，不用试震、试扳机或写设置判断通道。

- **P0** 原有六通道行为不回退。鲲鹏 70 4D 支持输入、握把与真实力反馈。鲲鹏 20 精英 `5190/5191` 支持输入及握把，在单一会话内可叠加已有音频震动。无肩部马达仍要有 L1/R1。其他已知 KP 依证据走相应策略。未验证的扳机振动模拟默认关闭。
- **P1** 在 P0 的同一架构内实现可选的线性扳机振动模拟，单独验收、可单独撤回。缺少验证时保留在开发构建或测试开关内，不影响 P0。严禁宣称线性马达具有真实阻力、卡点或完整 DualSense 功能。
- **范围外** 未知 PID 的盲探、仅 XInput 的通用映射器、PG01A、蓝牙新协议、多只同 PID 配对、四通道 HidHide/USB 重枚举、四通道 IMU、固件/Flash、灯光、保活、托盘、替换驱动、发版。无须变更接收器重启白名单。不得合入第三方二进制或整体移植他人项目。
- **完成定义** 实现、自动化测试、兼容性文档及可复核的脱敏测试记录齐全。离线通过和真机通过分别记录。当前只交付 Spec，后续未经授权不启动游戏、不连真机验证、不安装驱动、不推送、不移动标签。

### 1.1 基板与存档

2026-12-28 UTC 核对 [指定提交](https://github.com/Daiyimo/BT-Haptics/commit/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f)、本地 HEAD、GitHub 默认分支与远端 `main` 以及 `v1.3.0-rc.13` 解引用结果相同，未找到其后的 main 提交。`codex-rust` 的 `4f981d9` 和 `codex/six-channel-upgrades` 的 `93da7e5` 均已是该提交祖先。以完整 SHA 固定本设计，执行前重新核对远端，若有新增提交先列差异及冲突，避免覆盖别人的更新。

```powershell
git ls-remote --symref origin HEAD refs/heads/main 'refs/tags/v1.3.0-rc.13^{}'
git worktree add -b feature/ds-auto-layout ../BT-Haptics-ds-auto f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f
Set-Location ../BT-Haptics-ds-auto
git rev-parse HEAD
git status --short
```

原目录有尚未提交的灯光等工作。已在原仓库 `artifacts/snapshots/20261228T064112Z-f9c1c53-before-ds-spec/` 存档。`worktree.zip` 和 `manifest.json` 覆盖当时的 10 个已跟踪改动和 32 个未跟踪非忽略文件，按 SHA-256 核对。`light-preview.patch` 仅含灯光相关 13 个路径，已在独立基板索引检查可应用性。此为增量备份，需搭配基板，不含被忽略的构建产物。只供本地恢复，不随 Spec 外发。新 worktree 中从交接包读取本文和 JSON。不要在原目录清理、重置、暂存或自动套用灯光补丁。未来整合重点复核 `native.rs`、`feedback.rs`、`loopback.rs`、WebUI 和 E2E 测试的重叠改动。

### 1.2 三种“通道”必须分清

|术语|本项目意义|不能推断的能力|
|---|---|---|
|物理 6 / 4|六槽顺序固定为 SL、SR、GL、GR、TL、TR，分别是左右肩、握把、扳机。四通道省略 SL、SR 的输出，槽号不前移|物理按键是否存在，实际支持的扳机协议|
|XInput 输入 / 输出|读取摇杆、扳机位置、按钮。标准 [XINPUT_VIBRATION](https://learn.microsoft.com/en-us/windows/win32/api/xinput/ns-xinput-xinput_vibration) 仅两个马达速度|存在厂商四马达写接口|
|[VIIPER DualSense Full](https://github.com/Alia5/VIIPER/blob/main/docs/devices/dualsense_full.md) 的四路 PCM|虚拟音频流，0/1 扬声器、2/3 触觉。与游戏的 DS 输出报告和本项目音频采集分层处理|接入手柄的马达数及扳机能力|

## 2. GitHub 调研与融合选择

检索覆盖 Beitong / BETOP / 北通、Kunpeng / 鲲鹏、DualSense、KP20EB、5190/5191、20BC、VIIPER 和 impulse triggers。以源码中 PID、输入来源、扳机解码、物理报文和启动条件为筛选依据。**找到了能识别特定四通道机型的项目。在以下已检查项目中，未找到同时验证 KP20EB、游戏 DS 回传、四马达分配和安全停机的可直接替换实现。** 下表固定到检查时的版本。

|项目与一手证据|可融合部分|明确边界|
|---|---|---|
|[KunpengHaptics 设备表](https://github.com/gray-raven-star/KunpengHaptics/blob/3e1c5386e8fac79860a31f7f5e9a0e3abd001841/app/DeviceSelection.cs#L15-L50) · [界面](https://github.com/gray-raven-star/KunpengHaptics/blob/3e1c5386e8fac79860a31f7f5e9a0e3abd001841/app/DualSense.cs#L62-L97) · [原生能力判定](https://github.com/gray-raven-star/KunpengHaptics/blob/3e1c5386e8fac79860a31f7f5e9a0e3abd001841/bridge/engine/KP70Engine.cpp#L82-L105) · [桥接入口和输出循环](https://github.com/gray-raven-star/KunpengHaptics/blob/3e1c5386e8fac79860a31f7f5e9a0e3abd001841/bridge/Bridge.cpp#L149-L349)|最接近的 Windows 参考。列出 20EB，但桥接要求力反馈能力。70 A/A1/B 与 C 分别判断力反馈和肩部，四通道省略肩部写入|可以证明 70 4D 有现成设计参考。若照搬其准入条件，20 精英仍被挡住。未确认整个项目的复用许可，不复制源码|
|[kp70-bridge 支持范围](https://github.com/RepoAltruist/kp70-bridge/blob/e23358169be602d5c0207ad92fb51f608450ed27/README.md#L10-L23) · [PID](https://github.com/RepoAltruist/kp70-bridge/blob/e23358169be602d5c0207ad92fb51f608450ed27/kp70_bridge.py#L411-L425) · [反馈处理](https://github.com/RepoAltruist/kp70-bridge/blob/e23358169be602d5c0207ad92fb51f608450ed27/kp70_bridge.py#L1191-L1239)|独立交叉印证 KP70B 的 515F/5160、握把输出及左右扳机有效位处理|Linux 单系列，GPL-3.0。仅对照数据流，不移植驱动和脚本|
|[PanguBridge 效果模型](https://github.com/AbbieDoobie/PanguBridge/blob/a157f8c1da12f671efecbad49cd99d3b2d15f162/PanguBridge/Controllers/AdaptiveTriggerEffect.cs#L101-L184) · [取样合成](https://github.com/AbbieDoobie/PanguBridge/blob/a157f8c1da12f671efecbad49cd99d3b2d15f162/PanguBridge/PanguEngine.cs#L574-L671) · [合包](https://github.com/AbbieDoobie/PanguBridge/blob/a157f8c1da12f671efecbad49cd99d3b2d15f162/PanguBridge/Controllers/HidReader.cs#L224-L259)|普通扳机马达可按实际行程采样效果，再与握把合成单包。参考其职责划分|盘古和鲲鹏报文不同。不得照搬盘古的 `0x62`、设备配置或强度曲线|
|[Petit Planet 的 20 精英识别](https://github.com/chixialiangkong/Petit_Planet_DualSense_Controller/blob/7ca52b881a012c666911f4ddbd81b49afb0351ff/gamepad/betop_kunpeng20.py#L5-L55) · [OpenController 型号表](https://github.com/Brunovncs/OpenController/blob/e04b9b7a97c7b4737a6025e021cb71fb2c79cd78/crates/open-controller-core/src/models.rs#L1128-L1139)|补充 5190/5191、待机与 XInput 区别的线索|型号表和未实测说明不足以证明四马达 DS 回写|
|[xbox-to-dualsense](https://github.com/reyjendiz/xbox-to-dualsense/blob/6bb2b3cf94667a0b24424fb02879c8c3b329dfe1/xbox2dualsense.py#L41-L83) · [另一款北通桥接](https://github.com/parsawhh/beitong-dualsense-bridge/blob/05852e7b48666d24f388b5f082c4d2ad2893a58c/ds2bt_engine.c)|用于识别通用 XInput、虚拟音频与特定设备方案的差异|前者只有两路 XInput 马达，后者本轮未核实 5190/5191 的完整写回路径|

**融合方案**　沿用本仓库的 Rust desktop → padlink → engine、libVIIPER 和 usbip-win2。借鉴前两个项目按能力控制真实力反馈和肩部，借鉴盘古的行程采样与单包合成。物理输出只走现有 Rust 引擎，用本项目自己的测试向量验证。无需新驱动、第三方 DLL、子进程或网络查询。必须独立实现，若将来确需引入代码，另查授权和声明。

### 2.1 北通客户端交叉核对

只读检查本地北通智控 BetopGame 2.6.2 的 `resources/app/20261202.asar`。以下是该版本脚本线索，行号按展开后的 JS 计，未附带厂商文件。不能由客户端发包代码推断用户固件一定执行了命令。

- `kp20eb.js` 第 24–25 行给出 USB 5190、接收器 5191。2161–2171 的 `_setVibrate` 将左右握把和左右扳机放在 `02 16 GL GR TL TR`，余位归零。4015–4023 对照 20BC、UsagePage 00FF、Usage 03、64 字节输出和 16 ms 写间隔线索。不开放 20DD 的备用/升级通道，也不把 16 ms 宣称为所有固件的硬性要求。
- `kp40e.js` 2435 同类四字段。`kp20.js` 1673、`kp40.js` 1671 只写握把。同属 5145/5146 的 `kp40b.js` 1801 与 `kp40v1r.js` 1671 不一致。对无可靠区分条件的 PID 取共同子集。70 系列也存在同名震动函数，不能据此将其真实力反馈路径改成线性振动。
- 证据权重依次区分同 PID 实测、同 PID 客户端字段、本项目已支持的音频布局、外部型号表。当前四通道 DS 尚未获同 PID 端到端实测。表中策略是实现及验证目标，型号名和图片均不得作为运行时匹配键。

## 3. 路由表与自动判定

### 3.1 穷举表

固定 VID `20BC`，PID 四位十六进制。每行两个独立匹配值，已排序，**顺序不表示有线或接收器**。脚本定位简写为文件主名及行号。`native.rs` 指基板 `engine/src/win/native.rs`。JSON 与本表互为校验，供测试读取，禁止生产代码运行时加载 docs 文件。

|型号代码|目录名称|PID|策略|依据|
|---|---|---|---|---|
|KP20A|北通鲲鹏20 智控游戏手柄|5126 / 5128|G4|`kp20:1673`|
|KP20D|北通鲲鹏20 绝尘白|5158 / 5159|R4|`kp20d:2007`|
|KP20DL|北通鲲鹏20 战双帕弥什联名款|516F / 5170|R4|`kp20dl:1999`|
|KP20EB|北通鲲鹏20 精英版 · 丁未|5190 / 5191|R4|`kp20eb:2161`|
|KP40A|北通鲲鹏40 智控游戏手柄|5125 / 5127|G4|`kp40:1671`|
|KP40|北通鲲鹏40|5145 / 5146|G4|`kp40b:1801 vs kp40v1r:1671`|
|KP40D|北通鲲鹏40 明末联动款|5154 / 5155|R4|`kp40b1:1797`|
|KP40D|北通鲲鹏40 御铠白|515B / 515C|R4|`kp40d:1989`|
|KP40F|北通鲲鹏40 风驰白|515D / 515E|R4|`kp40b1w:1691`|
|KP40F|北通鲲鹏40 电掣黑|5169 / 516A|R4|`kp40b2:1814`|
|KP40MCK|北通鲲鹏40 鸣潮联名款|5163 / 5164|R4|`kp40dk:1989`|
|KP40MCF|北通鲲鹏40 鸣潮联名款|5165 / 5166|R4|`kp40df:1989`|
|KP40E|北通鲲鹏40 精英版|5194 / 5195|R4|`kp40e:2435`|
|KP50B|北通鲲鹏50 云翼白|5133 / 5134|R4|`kp50p:1747`|
|KP50C|北通鲲鹏50 星穹紫|5149 / 514A|R4|`kp50c:1747`|
|KP50D|北通鲲鹏50 解限机联名款|5150 / 5151|R4|`kp50d1:1728`|
|KP50E|北通鲲鹏50 解限机联名款|5152 / 5153|R4|`kp50d2:1728`|
|KP70A|北通鲲鹏70 4D|512F / 5130|F4|`native.rs:35`|
|KP70A1|北通鲲鹏70 午马限定款|516D / 516E|F4|`native.rs:35`|
|KP70B|北通鲲鹏70 精英版 · 4D|515F / 5160|F4|`native.rs:35`|
|KP70C|北通鲲鹏70 6D升级款|5173 / 5174|S6|`native.rs:34`|
|KP70C1|北通鲲鹏70 异环联名款 · 薄荷|518A / 518B|S6|`native.rs:34`|
|KP70C2|北通鲲鹏70 异环联名款 · 安魂曲|518C / 518D|S6|`native.rs:34`|
|KP70C3|北通鲲鹏70 异环联名款 · 娜娜莉|519B / 519C|S6|`native.rs:34`|
|KP70C4|北通鲲鹏70 异环联名款 · 小吱|519D / 519E|S6|`native.rs:34`|

|策略|PID 数|原布局 / 标称通道|DS 允许的物理输出|扳机所有者可选值|体感 / 隔离|
|---|---:|---|---|---|---|
|S6|10|Six / 6|肩部、握把、独立力反馈|无、游戏力反馈、音频|按原能力和环境|
|F4|6|Force / 4|握把、独立力反馈|无、游戏力反馈、音频|均禁用|
|R4|28|Rumble / 4|握把、同包线性扳机振动|无、音频、可选游戏脉冲模拟|均禁用|
|G4|6|Rumble / 4|仅握把，同包 TL/TR 必为零|无|均禁用|
|拒绝|其余|无有效路由|零写入，不建桥|无|均禁用|

G4 保留目录标称值以兼容现有页面和音频 ABI，DS 页明确“当前仅支持握把反馈”。其风险策略只限定 DS 会话及其混音，不借本任务变更独立音频功能。所有准入策略都可用标准按键、摇杆、扳机位置和已有触摸模拟。体感、扩展键、物理隔离仍独立受限。

### 3.2 一份静态决策，三层独立校验

1. 建议在 `engine/src/` 新增纯 Rust 能力模块，通过现有跨 crate 路径引用方式供 desktop 和 padlink 复用。只依赖标准库，表项直接含 `pid、layout、policy`，用派生方法生成掩码、报告索引、扳机类型、是否支持 IMU 和隔离。能力表只含 50 个 KP PID，任意未知值返回 None。不再使用型号前缀、PID 连续区间猜新款或从 `channelCount == 4` 推测力反馈。
2. [目录](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/hardware/catalog.rs#L109-L173) 继续负责名称、图片、别名、已有 `direct/nativeButtons/nativeRhythm/linear/sharedTriggers/linearEffects` 的旧语义。`nativeButtons` 仍只代表对应的扩展输入能力。`--device-layouts` 格式和旧布局分类保持不变，增加独立一致性测试。核对 `tools/bridge_source.py`、`tools/public_release.py` 和源码包清单，新模块必须可从解包源码构建。若打包结构不允许共用模块，构建时从同一份表生成，CI 对三个消费者逐 PID 校验。
3. [枚举](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/hardware/discovery.rs#L180-L415) 在完成路径去重、同 PID 计数、容器关联、XInput 匹配之后计算动态状态。要求 VID=20BC、已知 PID、可读写控制接口、UsagePage=00FF、Usage=0003、输出长 64、`direct=true`、`access=ready`、`nativeRhythm=true`。`reportPath` 可用于监控，不得替代控制句柄。缺可写控制口而退为 `access=grip` 的设备仍可走现有独立音频路径，禁止本轮原生 DS。
4. 输入必须是唯一匹配物理 VID/PID 的实时 XInput 槽，不能选第一个空闲/活跃槽。沿用现有容器校验，发现关联冲突、多个同 PID 设备、输入已换槽或 PID 与目标不符，终止或拒绝。断开期间的 `sessionAttached` 合成项仅供展示。不同 PID 的两只设备可列出，单次仍只桥接一只。
5. padlink 和 engine 均独立解析四位 PID 并核对控制路径。沿用 [discovery 的边界检查](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/hardware/discovery.rs#L180-L196)，忽略 ASCII 大小写，PID 后仅允许 `&` 或 `#`，拒绝 `PID_51910`、错 VID、截断、非 HID、路径与参数不符。引擎打开句柄后再次用实际属性和 HID caps 验证，失败时禁止首次 silence。测试保留 `pid=0 AND path="-"` 的唯一 dry-run 特例，不放宽真实路径。
6. 切换设备、拔插、睡眠或重连都重新识别。禁止把上一次的 `id`、XInput 槽、布局、体感句柄、隔离状态或游戏效果迁到新设备。无可靠固件区分时 G4 绝不自动升级为 R4。

### 3.3 公共设备 DTO

在现有设备对象下追加 `dsBridge`，保持旧字段，禁止回传 HID 路径、容器 ID 和序列号。例为驱动检查之前、P0 已实现的 5191。

```json
{
  "pid": "5191",
  "modelCode": "KP20EB",
  "channelCount": 4,
  "access": "ready",
  "direct": true,
  "input": true,
  "nativeButtons": false,
  "shoulders": false,
  "forceTriggers": false,
  "dsBridge": {
    "version": 1,
    "policy": "R4",
    "eligible": true,
    "reason": null,
    "shoulders": false,
    "triggerKind": "rumble",
    "pulseEmulation": false,
    "motion": false,
    "isolation": false
  }
}
```

- `policy` 为表内值或 null。`triggerKind` 为 `force | rumble | none`。`pulseEmulation` 仅代表 R4 构建支持且该 PID 已开放 P1，和用户开关分离。`motion/isolation` 表示型号是否具备路径，不保证驱动可用。`eligible` 只代表设备条件，计算时不读取全局驱动、配置、互斥锁。非就绪仍可显示已知静态策略，禁止启动。无对象、版本异常或内部矛盾时前端阻断并提示更新/刷新，不能回退猜测。
- `reason` 成功为 null。设备判定优先级如下，若没有可展示设备，沿用全局扫描问题。消息应通过既有错误格式返回。对外附加原因码可复用，避免界面解析中文文本。

|条件，按先后|原因码|面向用户的建议|
|---|---|---|
|不在表中，或 VID 不匹配|unsupported_product|当前设备还没有可用的 DS 输出方案|
|会话占位|session_attached|先停止当前桥接，等待手柄重新出现|
|同一 PID 有多个物理候选或关联冲突|ambiguous_device|同型号请只连接一只，再刷新|
|没有合格控制接口或路径不匹配|control_unavailable|退出北通智控，检查 USB 或接收器，再刷新|
|没有唯一匹配的 XInput|input_unavailable|切至 XInput 模式并唤醒手柄|
|仅见 20DD 待机接口|standby|手动唤醒手柄后刷新，禁止试写|

### 3.4 启动事务与并发

[desktop/src/http.rs](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/http.rs#L542-L595) 的 `POST /api/session/start` 保留 `mode="dualsense"、pid、deviceId、isolatePhysical` 和现有参数验证。不得接收客户端指定的路径、通道、物理能力或降级许可。配置仍走 `/api/devices/{pid}/dualsense?deviceId=…`。保留令牌、Origin、If-Match、配置冲突、厂商进程检查和停止时的 sessionId 校验。

1. 检查服务、构建支持、无活动会话、厂商未占用，持现有设备锁并执行 `scan(false)`，重新按 pid + deviceId 精确匹配。统一使用上节判定替换 `nativeButtons == true` 限制。其余约束全部保留。旧页面缓存、伪造 DTO、设备热换不能跳过检查。
2. 计算 `isolate = app.opt.isolated || request.isolatePhysical`。若要求隔离且策略不支持，返回 `isolation_unsupported`，在创建 Guard、运行 HidHide、重枚举 USB 和启动虚拟设备前失败。显式请求不得静默改为非隔离启动。S6 继续用现有 [USB 严格白名单](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/isolation/usb.rs#L22-L46)。非隔离不强制安装 HidHide。
3. 执行 `preview_drivers(isolate)`，要求 `previewReady`。核对配置 ETag 并计算有效参数。保持单会话及 `Local\KunpengDS5.Control` 互斥。竞争的第二个请求不产生第二个写入者。异常回滚沿用原有关闭链。
4. 生命周期为待机 → 复核 → 启动 → 已就绪 → 停止/错误 → 空闲。就绪依赖虚拟端和实际输出端均启动成功。运行中按现有用户选择锁定设备，UI 刷新不覆盖正在停止的会话。停止操作始终可用。保留软件回环作为独立模式，不能用它代替物理桥接成功。

### 3.5 贯穿各层的正反例

**5191 正常接入**　选择 20 精英接收器，存在可写 20BC 控制口和一个匹配的 XInput。目录输出 `channelCount=4, nativeButtons=false, dsBridge.policy=R4`。完整版显示 DS 入口，用户选择不隔离，环境就绪后取得有效配置并启动。即使磁盘遗留 `motionEnabled=true, triggerEffects=true`，P0 控制区偏移 20 为 0，28 的 bit1 为 0。Padlink 不创建体感对象，按 Start 时报告下标 7、8 依次为 `00 20`。若游戏握把为十进制 30/40，只发 `02 16 1E 28 00 00` 的对应目标包。打开音频叠加且音频提供 60/10/12/24 时，最终目标为 `02 16 3C 28 0C 18`，停止后各字段归零。

**5191 只有标准接口**　同型号但没有可写控制集合。若符合原逻辑只保留双握把连续音频入口及故障提示。不能因 PID 已知而宣称当前有四路物理输出，不能创建虚拟手柄后再让用户猜原因。

**515F 与 5174 同时连接**　两只设备各自唯一时，选择 515F 仅开 F4，不能借 5174 的体感或隔离能力。停止后再选 5174 要重新计算有效增益、隔离要求与反馈所有权。两只 515F 同时出现则拒绝。

**协议风险**　盘古的 16 合包在部分实现中使用启停标记并依赖另一个命令预设强度，不能据此证明鲲鹏任一固件按连续幅值执行。20EB 的四字段只足以作为该模型的离线报文依据。后续若实体测试发现 1 和 96 均触发相同满幅、左右颠倒、松开不释放或需要额外配置，立即禁用该 PID 的 DS 扳机输出并降为 G4。不得自行补发 62 或尝试写持久设置。记录固件和复现条件后再单独评审。

## 4. 配置、会话与界面

### 4.1 配置保持兼容

[配置模型](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/config/mod.rs#L81-L89) 和 [归一化](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/config/mod.rs#L234-L258) 延续 `enabled/gains` 各四项，固定顺序 SL、SR、GL、GR，缺项或长度错误沿用基线默认四个 true 和四个 65，肩部上限 100、握把 200、下限 0。不得将前两个槽复用于扳机。四通道肩部有效增益始终 0，隐藏时不把原始偏好写成零。`touchEnabled`、`sticks` 继续支持。

新增 DS 配置布尔值 `triggerVibration`，缺省 false，仅用于 R4 的可选 P1。同步更新 serde、校验/存储/备份恢复、前端默认值、深拷贝、脏标记、重置及测试。禁止将旧 `triggerEffects=true` 推断成用户同意脉冲模拟。读取旧配置不主动重写磁盘，不将能力字段存入用户配置。校验不接受字符串 "true" 等错误类型。ETag 必须以当前规范化表示为准，旧页面冲突后重新加载。

|有效参数|推导规则|
|---|---|
|useGameForce|策略为 S6/F4 且 `triggerEffects`|
|useGamePulse|策略为 R4 且构建及该 PID 开放 P1 且 `triggerVibration`|
|gameOwnsTriggers|上两项逻辑或，游戏占用时两侧均归游戏，即使某一时刻只有一侧有命令|
|audioCanDriveTriggers|开启 DS 音频叠加、策略不为 G4、游戏未占用，且音频配置启用对应可用侧|
|effectiveMotion|仅 S6 且 `motionEnabled`，实际取样成功另记为 motionLive|
|effectiveTouch|沿用 `touchEnabled`，与体感和扳机策略无关|

实际效果在 desktop 统一计算，启动、配置热更新、状态展示、混音有效性检查共用同一函数。运行期快照固定策略，不能由热保存切换 PID。Padlink 与引擎在各自边界再做能力上限检查。R4 在 P1 关闭的构建中即使收到游戏占用位也不能产生游戏扳机输出。

### 4.2 启动与热保存

- [session.rs 的混音与发布](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/session.rs#L99-L144) 保留 32 字节控制映射。偏移 0 停止，4/8/12/16 为四个有效增益，20 为 `gameOwnsTriggers` 0/1，24 为租约，28 bit0 触摸、bit1 有效体感。仅在匹配版本的三个组件内令 R4 使用同一个布尔所有权位，实际策略由 PID 唯一推导。旧引擎遇到不支持的 PID 必须报错退出，不能绕过。
- [启动路径](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/session.rs#L349-L417) 仍使用 `--web-native-v1`。配置 `audioVibration=true` 时复用 `BT_DS_AUDIO_MAP` 和现有音频线程。将原第 371 行直接传入 `profile["triggerEffects"]` 的行为替换为有效所有权，防止旧 R4 配置误封锁音频扳机。所有不可用槽在音频 DSP 优先级计算前屏蔽，防止无效通道压低握把。
- 仅在开启叠加时要求至少一个有效音频通道。按现有音频设置序列化与设备掩码求交，再移除游戏独占的扳机。若为空，报“请在音频震动页开启握把，或关闭游戏扳机控制后重试”。四通道不提示启用肩键。不要要求必须开震动才能发送输入。保留 rhythm/adaptive 的选择及现有回退，禁止启动第二个独立音频会话。
- [热保存](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/desktop/src/session.rs#L529-L590) 保留停止中拒绝、设备身份与版本复核。活动中切换 `audioVibration` 仍要求先停止。改变游戏扳机所有权时，用**该会话启动时实际音频设置快照**预检，不能以另存但未生效的配置代替。若会令音频无有效输出，写盘前拒绝，活动配置与 ETag 不变。对可热更项，存储成功且会话代际一致才发布。若无可靠快照，涉及此冲突的切换要求先停止。慢磁盘不能阻塞租约。
- 此次不扩展热更新独立音频配置的承诺。DS 正在运行时另存的音频配置提示“下次启动兼容时生效”。模板、恢复和快捷键应走同一校验，不能绕过初始启动逻辑。

### 4.3 WebUI 实施清单

以 `src/BT-Haptics.Web/wwwroot/` 为根。增加一个无 DOM 的可测试判定函数，返回 `canSelect、canStart、reason、visibleControls`，设备刷新与运行态重绘都使用它。

|位置|改造与验收|
|---|---|
|[audio-controls.js](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/src/BT-Haptics.Web/wwwroot/audio-controls.js#L17-L36)、[session-view.js](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/src/BT-Haptics.Web/wwwroot/session-view.js#L337-L342)|删除两处 `forceTriggers && shoulders` 及错误自动切回音频逻辑。有 `bridge-native` 且有受支持策略即可进入 DS 页查看原因。运行、启动、停止依旧锁定模式。非桥接构建保持原限制|
|[dualsense.js](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/src/BT-Haptics.Web/wwwroot/dualsense.js#L50-L144)|替换 `shoulders === false` 与只要求 70 6D 的文案。启动除 eligible 外仍检查服务、唯一 PID、已加载配置与版本、会话、隔离、USB/IP 及 driver ready。错误可读且有恢复建议|
|`workspace.js、profile.js、events.js、state.js、ui.js`|切设备、刷新、加载、重置、恢复和快捷启动统一处理。丢弃上一个 deviceId 的迟到异步结果。当前运行设备即使暂时不可见也保留停止按钮。隐藏项不得污染配置或产生无故未保存提示|
|`index.html、styles.css`|检查第 583–585、823 行附近说明和所有“6D 专用”常量。四通道隐藏 dsMotor0/1 及体感入口，保留握把、摇杆、触摸。力反馈、模拟、无扳机三套文案互斥。隐藏区不可键盘聚焦，移动端无空列。独立音频页仍按原能力显示|
|`gamepad-monitor.js、desktop/src/hardware/{native,monitor,keep_awake}.rs`|标准监控可用，不把 4D 伪装成原生扩展键设备，不启用四通道专属探测猜测，不改变 5174 保活。切换时清空上台设备的灯、体感与通道读数|
|`desktop/src/probe.rs`、测试设备及 demo 数据|补齐 DS DTO，演示/软件回环与真实设备严格分开。模拟设备不得成为正式构建解锁条件|

四通道隔离开关显示禁用原因。若旧本地偏好要求隔离，提供显式“关闭此设备的隔离并继续”操作后重新检查，不能让禁用控件把用户困住。强制隔离构建禁止绕过，提示使用普通桥接构建。说明游戏可能同时看到实体和虚拟设备，无法保证游戏优先选中 DS。

建议摘要文案如下，按当前有效配置显示。

- S6　“六通道 · 肩键、握把及自适应扳机”
- F4　“四通道 · 握把及自适应扳机”
- R4　“四通道 · 握把反馈，支持音频扳机振动”。P1 可用时追加“模拟游戏扳机振动（无阻力效果）”及选项
- G4　“此型号当前仅启用握把反馈，按键和扳机输入可用”
- 叠加音频　“游戏控制扳机时，音频仅作用于可用的握把和肩部”。若无肩部，仅提握把

## 5. Padlink 与引擎实现契约

### 5.1 输入链路独立于体感与反馈

[padlink/src/loopback.rs](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/loopback.rs#L135-L290) 当前将 device、output 和 motion 三个 Some 一起解构。直接把四通道 motion 设成 None 会导致整个输入循环跳过，出现已就绪但没有按键的假成功。

1. 解析目标后先查策略、路径、隔离支持，再 `Controller::open` 和 `unique`，早于 `Guard::start` 和 `Viiper::start`。保留父进程校验、取消检查和原有回滚。`--web-loopback-v1` 的无目标分支不变。
2. 首个 neutral 的 `send_gated` 及后续每帧使用相同有效游戏扳机条件，以免吞掉第一个合法单次效果或放行旧效果。反馈关闭时仍持续发送按键和读取握把反馈。
3. 原生分支只要求物理输入和输出对象。四通道不构造 `Motion::new`，不调用 apply。S6 沿用原 IMU 过程。读取 flags 后在 `motion.apply`、`output.send` 的 motion 参数及 engine `query_motion` 三处分别施加能力限制。无体感保持中性报告，禁止沿用上一设备的样本。
4. 保留约 4 ms 主循环、输入原始值、摇杆整形、触摸、`send_gated`、`output.send`、ACK 和存活检查，不增加同步设备扫描、文件 I/O 或阻塞日志。映射失败和断开停止本次会话，不附着另一只手柄。
5. [input.rs](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/input.rs#L351-L405) 保持原 Start → Options、Back → Create、ABXY → Cross/Circle/Square/Triangle。Back + R3 或右摇杆手势只按既有规则消费触摸相关按键。不能把“无肩部输出”映射为清除 LB/RB，也不能为防误振将 LT/RT 输入归零。手势开关、扳机所有权和音频叠加均不得屏蔽菜单或 ABXY。

### 5.2 IPC 保持原布局

[output.rs](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/output.rs#L105-L157) 和 [bridge.rs](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/bridge.rs#L193-L305) 维持 `--bridge-feedback-v2`、B2、小端、现有对象名称、权限、锁、父进程身份与握手。下表区间两端均包含。不要将四通道数据压缩成新帧。

|偏移|内容|要求|
|---|---|---|
|0–7|发送 tick，u64|帧龄必须小于 120 ms，过期/异常时走错误清理|
|8–13|SL SR GL GR TL TR|前四项是反馈强度，后两项的 DS 值可仅是激活标记|
|14–17、18–21|左右 `mode,start,force,param`|模式 0 关闭、1 阻力、2 脉冲、3 卡点，均为内部枚举|
|22–23|ASCII B2|原样检查|
|24|bit0 体感请求、bit1 游戏占用扳机|与 32 字节控制区的 bit 含义不同。使用能力掩码，未知位不授予权限|
|25–26、27、28|原始按键 u16、LT、RT|与本次反馈同一快照，供音频及二次释放校验|
|32–39、40–47、48–55|ACK tick、ACK 序号、请求序号|原锁内读取，处理完成后确认，保留 1000 ms ACK 失效条件|

保留 29 字节生产者负载、56 字节读取前缀和原有 1552 字节映射容量，不挪用保留字节，不改音频设置 ABI。`decode` 仍先验证签名、时效、mode、force ≤ 80、param 和激活一致性。非法帧终止并退振，不能用简单裁剪代替协议校验。合法但不支持的输出在后续裁为零。不可将 `BRIDGE_LEVELS` 当成最终物理输出。

### 5.3 输出流水线

[engine/src/win/native.rs](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/native.rs#L31-L106) 已有三种 serializer 布局。`supports_bridge` 目前只允许 Six，替换为共享策略查表，保留原机型和 `indices()` 限制。策略仅供 DS 路径裁剪，避免把独立音频 `route_audio` 的所有权逻辑改坏。

```text
校验 B2 和设备策略
  → 保存原始按键及行程，屏蔽不支持的肩部、体感
  → 根据有效所有权丢弃未授权的游戏扳机命令
  → 选择新鲜音频帧，混合可用肩部/握把，选定唯一扳机源
  → 各侧按策略转换为物理目标，执行独立预算、释放和限速
  → 对最终报文再次校验策略和允许的字节
  → 单一 HID 写入者，更新调度状态与 ACK
```

|策略|允许的报告索引|允许发往设备的输出头和有效字段，十六进制|
|---|---|---|
|S6|0、1、2、3、4|`02 76 01 04/05 level`、`02 16 GL GR 00 00`、`02 56 side …`。仅有效体感请求可另发原有 `02 35`|
|F4|2、3、4|`02 16 GL GR 00 00` 和 `02 56 side …`，禁 76、35|
|R4|2|`02 16 GL GR TL TR`，禁 56、76、35|
|G4|2|`02 16 GL GR 00 00`，禁 56、76、35|

每包 64 字节，未用字节全零。设备打开、首次静音、常规写、重试、停机和异常清理全部遵守同一允许集。严禁因“关闭一个功能”向不支持设备写该命令的全零版本。禁止写灯、Flash 或切换模式。

**S6/F4**　继续使用 [packets_with_modes](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/native.rs#L460-L493) 的侧别、阻力、脉冲、卡点编码与原参数界限。F4 只减去肩部和体感。对相同真实扳机输入，应与 S6 的索引 2/3/4 逐字节相等。无有效触发时释放对应侧。

**G4**　在 DSP 前关掉音频扳机，选择所有权时忽略游戏扳机，在 HID 最后边界也固定 TL/TR=0，含合并、待发峰值和重试。若只有扳机音频被选中，拒绝启动叠加，给出握把操作建议。

**R4**　[Feedback::levels](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/feedback.rs#L599-L640) 返回的扳机 level 常为 255，见 [render](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/feedback.rs#L206-L258)。现有 Rumble 序列化原样拷贝 level 到 TL/TR。禁止直接把原生 DS level 交给 Rumble。区分游戏命令、音频幅值和最终马达幅值，建议用不同类型表达，在一个位置做转换。P0 仅在音频取得控制权时允许音频 TL/TR，只有游戏反馈时 TL/TR 必为零。

### 5.4 R4 可选游戏脉冲模拟（P1）

- 复用 [Effect::decode](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/padlink/src/feedback.rs#L60-L130) 对原始 DS 有效位、左右侧、分区、滞回与效果时效的处理。仅允许已解码的内部 mode 2。禁止将原始 DS 效果编号 2 直接视为脉冲。静态阻力、卡点、保留模式、过期、关闭、空区域均为 0，不转换成连续振动。
- 每侧使用 **本帧物理扳机位置**。有分区时沿用既有十区与 ±4 边界滞回，禁止对已采样的分区再做错误量纲的起点判定。无分区的 legacy 脉冲在 padlink 中要求 pos > 0 且 pos ≥ start，按 0–255 比较，未验证的起点单位需在 P1 开放前复核。无分区新增规则只作用于 R4。引擎再次在 raw=0 时清零。动作区外发布完全中性的那一侧，不破坏仍有效的分区锁存。过期时间不因收到无关报告刷新。
- 仅对游戏脉冲建议初始上限 96/255。拟议整数函数为 `amp = min(96, (96 * force * level + 10200) / 20400)`，用 u32 中间值和向下整除，分母 80×255，半入取整。force 为分区采样后 1–80，level 0–255。force=40、level=255 得 48，80、255 得 96。取值仅为保守测试起点，未经实体标定。频率参数只参与合法性校验，不宣称精确重现游戏频率，不靠高频 HID 写来模拟波形。
- 游戏脉冲允许时，两侧独立预算，原游戏扳机切换门控保留。达到预算或 raw 释放立即清掉该侧 pending。音频源已是普通振幅，不能再走上述转换。转换完成后显式保留“此侧需计入预算”的语义，避免先清 mode 导致限时器失效。不得把物理振幅重新塞回 B2 冒充游戏命令。

## 6. 混音、限速与退出

### 6.1 所有权与交接

沿用 [AudioMix](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/bridge.rs#L96-L190) 的单一写入模型。音频线程只发布样本，禁止另开 HID 句柄或调用 XInputSetState 与 DS 竞争。音频不可用不得让输入卡死。每一帧先确定可用槽，再决定输出。

|策略和选项|肩部与握把|扳机结果|
|---|---|---|
|S6/F4，游戏扳机开|可用槽各自取 max(游戏, 音频)|只接受游戏，游戏静默时保持关闭，不让音频抢占|
|S6/F4，游戏扳机关|同上|仅新鲜音频，保留音频参数限制，无音频则释放|
|R4，P1 关或未开放|握把逐侧 max，肩部归零|只接受可用音频振幅，即使旧配置写了 triggerEffects=true|
|R4，P1 开且用户启用|同上|只接受转换后的游戏脉冲，其余游戏效果为零|
|G4|同上|始终为零|

- 无音频时音频样本视为零。音频时间戳年龄 ≥120 ms 则忽略，仅清除其贡献，不清除新鲜游戏握把。B2 本身过期则结束会话。音频错误沿用 `DS_AUDIO_ERROR` 路径，状态明确区分输入、游戏反馈和音频采集失败。
- 游戏占用位为 0 时，先清掉来自游戏的两个 level、mode 与参数，再允许音频覆盖。不可在没有音频样本或样本过期时回落到上一帧游戏状态。G4 无论位值如何均不接受扳机。
- 切换时两个方向都废弃旧来源的缓存、待发峰值和锁存。音频仅接受交接之后发布的新样本，保留 `audio_triggers_since` 或等价代际。游戏重新启用沿用现有 gate/flush，未收到有效新命令之前为零。不得清空预算。首次有效新命令不得被旧来源的节流状态吞掉。R4 若合包仍受间隔限制，保留最新合法目标至下一个允许时刻，释放优先。
- 如音频触发信号以阻尼等语义进入 R4，按振幅路径处理，所有非零 R4 扳机均按脉冲计时，避免 mode 不同绕过保护。音频侧不强制按压，继续遵守用户的“按下才输出”设置。游戏脉冲一律要求按压。

### 6.2 合包调度的关键修正

[Schedule](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/native.rs#L307-L433) 已有索引 2 的部分侧释放和峰值处理，但 `trigger_handoff`、650 ms 连续保护、32 ms 停振重试及 [flush_releases](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/native.rs#L276-L301) 主要针对独立索引 3/4。R4 的扳机和握把共享索引 2，不能简单扩大 `3..5` 循环。

1. S6/F4 正常写间隔保持原握把 10 ms、独立扳机 20 ms 和原肩部逻辑。R4/G4 的 DS 合包非零更新建议初始最短间隔 16 ms，依据为 20EB 脚本，待实测后按 PID 校准。只约束硬件写，不变更输入和 IPC 节拍。相同稳态不重复写。
2. 按侧记录最新目标、实际已发值、待释放、重试到期和来源代际。合包里任一非零变零在本次可写轮次优先发送，不等待普通限速窗口。限速窗口内其它字段只允许持平或减小，不借释放提前启动另一侧。握把允许保留短峰，扳机只取当前有效状态。释放和切源必须清除旧峰值。
3. R4 每侧扳机非零转零后约 32 ms 再确认一次。若该侧已经重新激活，取消该侧旧重试。重试必须以当前另一侧、当前握把和限速约束重新合成，禁止重发旧包。停止时不再接收新目标，发送全零并完成必要最后重试。禁止重试已失效句柄，不能因重试让 Drop 无限等待。
4. 复用 [PulseBudget](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/engine/src/win/pulse.rs)，左右独立，1 s 滚动窗口上限 650 ms，阻断后等待有效释放和至少 150 ms 安静期。保留 padlink 48 ms 与 engine 28 ms 预留、350 ms 游戏脉冲过期及独立连续上限。R4 在游戏和音频之间切换、频率变化、同帧重复、输入抖动时沿用同侧预算。按实际输出覆盖时段保守计时，释放未成功不能提前视为安静。新增 R4 路径必须有保护，调试开关不得成为启用条件。
5. 调度测试时间线示例，十进制。t=0 发 [30,40,48,0]，t=4 请求 [60,40,0,32]，先发 [30,40,0,0]。t=16 仍请求时才可发 [60,40,0,32]。t=36 左侧重试不得把右侧或握把写回旧值。若 t=32 左侧已重新合法激活，t=36 旧重试必须取消。
6. 停止、父进程消失、租约失效、ACK 超时、HID 出错、锁超时、XInput 断开均执行有界清理。保持现有 `finish/silence`、中性虚拟报告、虚拟端断开和隔离恢复顺序。确认清理结果后释放会话。失联时无法证明硬件停振，记录“清理未确认”，不能显示已成功归零。下次启动不得复用旧输出。

## 7. 可观测性与客户问题对照

诊断默认关闭。沿用 `BT_HAPTICS_DIAGNOSTICS` 和现有 `INPUT_EDGE` 的 raw → mapped → submitted 序列。增加会话启动一次的 policy、开关有效值、拒绝原因，以及限频的 source、最终六槽目标、实际发送的命令类别、写结果和释放原因。分别统计采集、发往虚拟端、游戏回传、音频样本、物理成功写入和失败。日志禁止输出完整路径、序列号、鉴权信息、音频内容，不在高速循环逐帧打印。首次故障和退出摘要不得被限频吞掉。

|客户反馈|此次可检查的路径|关闭问题前的必要证据|
|---|---|---|
|20 精英音频异常，DS 不能点击|5190/5191 必须分开测。先核对控制集合和 XInput，然后独立音频、DS 单独、DS 叠加分别回放。检查 DSP 非零、最终 16 合包、写入结果|能进入 DS 页只证明准入变化。音频采集是否有信号、原生接口是否被占用及四个马达是否实际动作需分别记录|
|音频能否和 DS5 同开|验证一个会话、一个硬件写入者，握把按 max 合并，扳机按策略独占|开启叠加与关闭叠加做对照，核对音频状态、最终字节和退出退振。不能仅凭两个开关可点就判定|
|《匹诺曹的谎言》菜单打不开|Start 原始 `0010` → Options `2000`，检查触摸开关、组合键、按下/保持/释放，以及是否提交给虚拟端|游戏内菜单录像或复测记录，并区分游戏绑定、Steam Input 和双设备优先级。离线只能确认映射|
|《漫威蜘蛛侠 重制版》扳机持续震、ABXY 无反应|分别复现原始 LT/RT=0、持续续报、失效、关闭和断开。体感为 None 时验证 ABXY 仍提交。检查游戏是否选中虚拟端|日志分开标注 raw、mapped、submitted、DS 回传和实际发包。实体手柄可见时记录双输入条件，游戏复测通过前不标记已解决|

## 8. 执行顺序与验收

### 8.1 分批交付

|阶段|交付|合入前检查|
|---|---|---|
|A 基板与测试先行|独立工作树、现有测试基线、固定 PID 表、模拟时钟和记录型 HID sink|先使 5191 和 515F 在现有三层准入测试中体现被拒绝。新用例红灯原因必须确实来自旧限制|
|B 共享能力与只读 API|目录、枚举、公开 DTO、带版本的 CLI/单元一致性测试|保持老 UI 不提前开放。输入、输出、策略冲突默认拒绝|
|C 底层链路|padlink 目标复核、可选 Motion、引擎物理转换、混音与释放|先通过负向写入测试和 S6 等价测试，再接入真实启动入口|
|D 宿主与 UI|HTTP、会话、配置、界面、模拟 E2E、兼容性说明|P0 通过所有离线用例。四通道标注实验适配，P1 默认关闭|
|E 可选 P1|R4 游戏脉冲模拟、行程、来源交接和限时防护|仅在完成离线测试及获授权的分型号实测后开放对应 PID。无实测可交付开发版代码和待验证记录|

### 8.2 测试数据约定

将同目录 JSON 作为**独立预期值**，不要用被测函数生成期望。若交接包不在新工作树中，执行者将 JSON 放入测试夹具目录并更新测试引用。生产构建不依赖它。`models` 按 PID 展开后必须精确等于基板中 50 个 KP PID，无重复、无遗漏。`reject` 包含负对照。`policies` 定义能力上限，`allowedOpcodes` 不要求每帧全发，35 仅在 S6 有效体感查询时允许。

`vectors` 的输入为十进制，注入点是 B2 解码后和混音之前，不代表前端能生成所有异常组合。`raw` 顺序为 LT、RT。`gameOwns` 模拟帧中的占用位，`p1=true` 模拟已开放并启用的 R4 测试分支。未给出的另一侧命令全零，音频帧如存在则视为交接后新鲜样本、音频槽已启用。初始预算充足。`expectedPrefixes` 以报告索引为键，十六进制前缀右侧补零至 64 字节。比较的是策略允许的完整目标包集合，实际去重、时序、关闭重试另测。P0 的未授权位注入必须静音该游戏扳机。

### 8.3 必测用例

|编号|输入或操作|断言|
|---|---|---|
|CAP-01|遍历 u16 PID 空间及 DTO、padlink、engine 独立消费者|合格集合恰为 10/6/28/6，其余拒绝。保留原 `native_layouts_match_the_release_engine` 检查|
|CAP-02|5190/5191，515F/5160，5173/5174，5145/5146 及 5125 产品字符串 KP20A|分别 R4、F4、S6、G4、G4。名称可以改变，输出权限不增加|
|CAP-03|20DD、PG01A、未知 PID、错误 Usage、输出长度 63/65、只读、仅标准游戏接口|均不建立 DS。错误控制集合不静默退回另一条写入路径|
|CAP-04|小写 PID、重复路径、两只同 PID、不同 PID 并存、零/两个 XInput、容器冲突|大小写正确匹配，路径去重。冲突时零写入。不同 PID 仅目标生效|
|API-01|伪造能力、篡改设备 ID、旧 ETag、错误 Origin、缺令牌、失效 sessionId|不扩大权限，不启动错误设备，不停止别的会话，ETag 过期沿用 412|
|API-02|选中后拔插、厂商进程占用、USB/IP 不可用、两次并发启动|复查失败不留子进程或互斥锁，竞争最多一次成功|
|API-03|四通道请求隔离、强制隔离参数、padlink CLI 直接指定隔离|所有入口一致拒绝，Guard/HidHide/USB 重枚举/虚拟设备调用计数均为 0|
|CFG-01|旧配置缺新字段、旧 triggerEffects=true、异常数组、越界增益、体感旧值|模拟默认关，肩部有效零，R4 不误占音频扳机，切回 S6 保留该设备原配置|
|CFG-02|运行中热切换所有权、只剩一个音频扳机槽、并发停止或换设备|无有效音频拒绝变更，不改变持久值和有效值。保存不会写进下一会话|
|IN-01|Motion=None，模拟 1000 帧，每帧一次读写，穿插无按键和组合输入|1000 次物理读取、映射、正常提交和输出发布，不计启动 neutral。体感调用为零，无仅心跳的假就绪|
|IN-02|四策略分别执行 Start、Back、ABXY、LB/RB、LT/RT、触摸和摇杆阈值 4999/5000/5001|单键时报告 [7..8] 小端值依次为 2000、1000、0020、0040、0010、0080，单位十六进制。按下/保持/释放正确，组合手势不吞 Options 或 ABXY|
|OUT-01|逐个运行 JSON 12 组向量，另对每个 PID 注入所有槽最大值|核对每个字节，允许集外写入为 0。P0 R4 不会因游戏 level=255 满振，G4 后两位始终零|
|OUT-02|B2 错签名、未来 tick、119/120 ms、mode=4、force=81、mode2 param=0/64、激活不一致|119 ms 合法帧可用，120 ms 起失败清理。非法帧无非零写入，合法但能力外请求被屏蔽|
|OUT-03|R4 P1 仅左/仅右、原始手柄松开、分区外、无分区起点前后、游戏 mode1/3、349/350 ms|左右不反转。空闲和无效效果立即为零。脉冲无有效续报到 350 ms 必释放，握把不受影响|
|MIX-01|游戏握把 [30,40]、音频 [60,10]，游戏控制及音频控制来回切换|握把 [60,40]。扳机仅由当前来源控制，无遗留帧。音频 120 ms 过期后恢复 [30,40]|
|MIX-02|10 秒模拟持续续报、跨来源切换、频率变化、左右交替、预算刚耗尽|各侧任一滚动 1 秒均不超过 650 ms，阻断后不在同次持续请求中恢复，保留既有 4 ms 步进保护测试|
|SCH-01|执行第 6.2 节的部分释放时间线，覆盖重试前重新按下、连续握把变化、最后一帧立即退出|释放不延迟，重试不会复活旧值或停掉另一侧，最终全零，无禁止的 56/76/35|
|ERR-01|父进程退出、租约失效、ACK 年龄 999/1000 ms、锁超时、HID 写超时、音频单独断流|区分可恢复音频故障与致命反馈故障。退出有界，失败显式记录，无跨会话状态|
|UI-01|完整版 S6 → R4 → G4 → F4 → S6，断开、占位、驱动刷新、旧隔离偏好、旧服务缺 DTO|选项和提示随设备切换，未就绪可查原因，不触发误启动。停止按钮不消失，双输入提示可取消|
|UI-02|纯音频构建、demo、390/1024/1440 像素、键盘导航、现有 Firefox 兼容路径|未启用桥接的构建不误开放，无水平溢出和隐藏焦点，不新增浏览器依赖|
|REG-01|基板已有 S6 报文回放，独立音频、split 所有权、测试震动、设备监控、保活、源码包|同一有效输入的 S6 输出等价，split 不抢写 16，独立功能及源码重建无回退|

### 8.4 离线执行命令

在独立工作树的 Windows PowerShell 中执行，参考[基板测试指南](https://github.com/Daiyimo/BT-Haptics/blob/f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f/docs/testing.md)。每条命令单独记录退出状态，失败先排查环境或回归。不要把依赖缺失记为通过。

```powershell
./tools/build-engine.ps1
cargo fmt --manifest-path engine/Cargo.toml --all -- --check
cargo clippy --locked --manifest-path engine/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path engine/Cargo.toml
cargo test --locked --manifest-path padlink/Cargo.toml
cargo test --locked --manifest-path desktop/Cargo.toml --features full
node --test "tests/web/*.test.mjs"
python tests/test_source_pack.py
git diff --check
```

优先扩展 `tests/web/bridge.test.mjs`、`tests/e2e/webui_e2e.py`、各 Rust 模块已有测试和 `desktop/src/config/tests.rs`。E2E 使用独立候选目录、模拟设备和拦截的启动请求。执行前核对测试脚本不会访问物理控制口。不能保证完全离线时跳过集成部分并说明原因。不要对现有根目录启动器直接运行测试。`tests/usbip_loopback.py`、驱动操作、实体 HID 及游戏验证留待授权。仅 dry-run 通过不能证明四种实际 serializer 正确，必须有记录型 sink。

### 8.5 将来获准后的实体矩阵

按优先级逐台安排，当前不执行。每台记录系统版本、构建哈希、型号、固件、连接方式、实际 VID/PID、驱动状态和游戏输入设置。使用低强度、短时、可立即停止的测试。若松开不退振、按键失联或写入异常立即终止，禁止自动循环重试。

1. 20 精英 5190 USB 和 5191 接收器各自验证按键、输入时延、左右握把、独立音频、DS 叠加、停止及拔插。仅通过 P0 后才单独试 P1，逐侧核对行程和退振。
2. 70 4D 515F/5160 验证真实阻力、左右侧、握把、无肩部报文及无 IMU 请求。再选 512F 或 516D 复核不同产品组。
3. 70 6D 升级款 5174 接收器及 5173 有线回归肩部、体感、握把、力反馈、菜单、ABXY 和原有隔离恢复。四通道不做隔离试验。
4. 40 精英 5194/5195 验证合包，5145/5146 和老款 20/40 验证只写握把。未经实测的 PID 逐项保留“协议推断，未实测”。不能按同系列一个样本批量标为通过。
5. 对两款反馈游戏分别记录 Steam Input 设置、实体是否可见、游戏启动顺序、虚拟 DS 是否被选中。保持原始设置可恢复，避免把不同输入环境的结果合并。

### 8.6 交付与回退

- 实现者提交变更清单、每个测试编号的通过/失败/未执行及理由、匿名日志与代表性 64 字节包、原版/候选 S6 对照、已知局限。更新 `docs/compatibility.md`、`docs/testing.md` 和可见帮助，分开描述原生扩展按键、物理反馈和虚拟输入。
- 若单组设备不稳定，优先撤销该 PID 的 P1 开放，再根据证据收窄到 G4 或禁用该 PID 的 DS 路径。保留原来的独立音频和配置数据。按阶段回退时保持三个组件与前端版本一致，禁止只回退一层造成策略错配。
- 合入前审查 `git diff --stat`，排除灯光 WIP、设备日志、私人存档、临时构建、厂商脚本及第三方源码。没有单独授权不修改版本、标签、草稿、发布状态或原目录启动器。

**交给实现 Agent 的简要指令**　以第 1 节固定基板建立独立工作树，依第 8.1 节执行。先跑旧基线，再用 JSON 建立测试预期。按第 3 至 6 节完成三层准入和单写入者路由。交付时按第 7 节逐项回复客户问题，列出离线证据和仍需实测的内容。不得仅移除 UI 灰态、伪造六通道或把模拟震动描述为真实力反馈。
