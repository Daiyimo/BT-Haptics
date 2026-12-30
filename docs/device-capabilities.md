# 设备能力 DTO v1（Phase 1）

**状态**：2026-12-30，仅离线实现与验证。本阶段只新增能力声明和展示辅助，不改变设备选择、触觉来源模式、马达路由、配置默认值、原始 M 键、DualSense 图示或任何硬件写入路径。

桌面设备对象新增顶层 `hardwareCapabilities`，使用 camelCase JSON 和 `version: 1`。它不替换现有顶层字段：`channelCount`、`shoulders`、`linear`、`linearEffects`、`forceTriggers`、`nativeButtons`、`nativeRhythm`、`sharedTriggers`、`dsBridge`、`input`、`direct`、`access`、`transport` 等字段及其服务端守卫保持原值。旧客户端可以忽略新字段；HTTP 仍移除 `path`、`reportPath`。`hardwareCapabilities` 本身不授权硬件写入。

能力由以下证据推导，不根据 `channelCount`、DualSense 策略、四通道统称或共用 PID 猜测：

- 精确型号身份：北通要求路径为 `20BC:<PID>`、PID 与目录匹配且型号码非空；5125/5127/5145/5146 可由固件产品字符串选择具体型号码；飞智要求精确的 `37D7:2501` 容器、MI00 或 MI02 FFA0 同容器证据。`flydigi::decide` 的路径身份只读取已按容器分组的接口证据，不在纯决策函数中额外查询 PnP 容器。
- 共享静态表 `engine/src/capability.rs` 中的 S6/F4/R4/G4 策略。
- 当次枚举事实：可写原生控制接口、XInput 输入、唯一物理实例、关联冲突、会话占用、待机、接收器/有线身份。

型号名只用于展示。能力声明不是单台设备实测结论。

## 字段

### 顶层

| 字段 | 类型 | 含义 |
|---|---|---|
| `version` | `1` | DTO 版本；本阶段只定义 v1 |
| `model` | object | 精确型号身份及识别来源 |
| `evidence` | object | 当次枚举和观察证据 |
| `physical` | object | 六个物理位置的声明 |
| `audio` | object | 软件音频位置、可用性及共享关系 |
| `triggers` | object | 扳机振动、机械阻力、脉冲候选 |
| `dsp` | object | 标称 DSP 形状与当前启用输出 |
| `output` | object | 当前应用输出资格和未验证状态 |
| `native` | object | 原生输入、原始 M、体感、DS 和驱动能力 |

### `model`

| 字段 | 值 | 说明 |
|---|---|---|
| `brand` | `beitong` \| `flydigi` \| `unknown` | 精确品牌识别；身份不足时为 `unknown` |
| `code` | string \| null | 目录型号码；产品字符串只对目录列出的共用 PID 生效；未知时为 null |
| `name` | string \| null | 展示名；不参与能力匹配 |
| `vendorId` | 四位十六进制字符串 \| null | 已观察/已识别的 VID |
| `productId` | 四位十六进制字符串 \| null | 已观察/已识别的 PID |
| `identity` | `catalogPid` \| `catalogPidProductString` \| `flydigiVendorPid` \| `unknown` | 身份依据；`catalogPidProductString` 表示产品字符串选择了共用 PID 的型号 |
| `policy` | `S6` \| `F4` \| `R4` \| `G4` \| null | 来自 `engine/src/capability.rs` 查表的明确策略；未知、无能力表或飞智只读候选为 null。不能由 `dsp.nominalShape` 反推 |

北通型号码和 PID 必须同时通过路径校验和目录匹配。5125/5127 的 `KP20A`/`KP40A`、5145/5146 的 `KP40A`/`KP40B` 由产品字符串决定；其他 PID 不因产品字符串获得能力。产品字符串选择只影响型号显示与身份，不改变既有设置键、设备 ID 或控制路径。

### `evidence`

| 字段 | 值 | 说明 |
|---|---|---|
| `physicalDevice` | `present` \| `absent` \| `unknown` | 是否观察到设备物理存在；不是单台实测结论 |
| `receiver` | `present` \| `absent` \| `unknown` | 仅显式接收器型号为 `present`；已知 USB 为 `absent`；传输未知且无接收器证据为 `unknown`，不把未知当作 absent；飞智由精确 bus 描述决定：`Flydigi APEX5 Wireless` 为 present、`Flydigi APEX5` 为 absent，未知为 unknown |
| `controllerConnection` | `confirmed` \| `standby` \| `unknown` | `confirmed` 要求观察到唯一 XInput 输入且无关联冲突、无会话占用、非待机；不等于物理绑定已验证 |
| `transport` | `usb` \| `receiver` \| `unknown` | 北通接收器 PID 5174/518B/5127 为 `receiver`，5173 为 `usb`，其余为 `unknown`；飞智有线为 `usb`、无线接收端为 `receiver`、未知 bus 为 `unknown` |
| `inputObserved` | boolean | 是否观察到 XInput 输入；与物理绑定是不同证据 |
| `physicalBinding` | `unverified` \| `ambiguous` | v1 只输出未验证或歧义；`verified` 是保留枚举值，v1 不产生，Web 辅助会拒绝 v1 中的 `verified` |
| `directControl` | boolean | 发现阶段是否确认可写原生控制接口 |
| `sessionAttached` | boolean | 当前设备是否被活动会话占用 |
| `hardwareVerified` | `false` | v1 始终为 false，不声称单台真机输出已验证 |

### `physical`

`positions` 固定六项，顺序为 `leftShoulder`、`rightShoulder`、`leftGrip`、`rightGrip`、`leftTrigger`、`rightTrigger`，对应 `shoulder`、`shoulder`、`grip`、`grip`、`trigger`、`trigger`。每项有 `id`、`kind`、`presence`（`present` \| `absent` \| `unknown`）。

`present` 表示该型号有文档/能力表依据的物理位置，不表示已逐台测量。S6 肩部为 present；G4 扳机为 absent；APEX 5 肩部为 absent、双握把和双扳机为 present（4 个物理反馈位置：双握把震动、双机械力反馈扳机）；未知或无能力表时全部 unknown。没有额外 VCM 推断字段：4 个物理反馈位置不是 4 个 VCM，也不是 4 个可独立控制的音频通道；双扳机 presence 不表示本应用已验证输出。

### `audio`

| 字段 | 值 | 说明 |
|---|---|---|
| `maxChannels` | 0–6 | 当前 `availability=available` 的位置数，不是标称通道数 |
| `positions` | 六项数组 | 与 `physical.positions` 同序；每项含 `id`、`kind`、`availability`、`independent`、`effect` |
| `relation` | `independent` \| `shared` \| `unknown` | R4 为 `shared`；S6/F4/G4 为 `independent`；无能力表/APEX 5 为 `unknown` |

`availability` 为 `available` \| `unavailable` \| `unknown`（v1 构建器只产生前两者，`unknown` 为保留值）。`effect` 为 `vibration` \| `force` \| `none` \| `unknown`：肩部和握把为振动；S6/F4 扳机为力反馈，R4 扳机为振动，G4 扳机为无，未知为 `unknown`。`independent` 仅在可用且该位置可独立控制时为 true；R4 扳机为 false。

`independent`/`relation=independent` 表示独立输出归属，不是“每个位置可单独调参”，也不声称游戏与音频可同时独立占用。R4 虽为 `shared` 同包报告，左右/各位置的调幅仍可分别调节；`independent=false` 只描述同包/脉冲限制，不表示调幅只能共用。独立输出归属、同包报告、逐位置调幅三者不得混为一谈。

只有同时满足能力表存在、输入已观察、物理实例唯一、无关联冲突、无会话占用且非待机时，位置才可能可用。非直连回退只允许握把，不能把肩部或扳机提升为可用。`maxChannels` 随可用性变化；阻断或待机时为 0。

### `triggers`

| 字段 | 值 | 说明 |
|---|---|---|
| `vibration` | `none` \| `shared` \| `unknown` | R4 为 `shared`（同包振动/脉冲，不是真实阻力）；S6/F4/G4 为 `none`；APEX 5/未知为 `unknown` |
| `mechanicalResistance` | `supported` \| `documentedIntent` \| `none` \| `unknown` | S6/F4 为静态力反馈能力 `supported`；R4/G4 为 `none`；APEX 5 为 `documentedIntent`；未知为 `unknown` |
| `sharedTriggers` | boolean | 既有逐 PID 共享线性/扳机映射标志（如 5158 为 true、5133 为 false），不是所有 R4 的通用标记；R4 的共享/脉冲语义见 `vibration` 和 `audio.relation` |
| `gamePulseCandidate` | boolean | 仅 R4 为 true |
| `gamePulseEnabled` | boolean | 当前 `PULSE_EMULATION_OPEN` 为空，所有 PID 均为 false |
| `gamePulseDefaultEnabled` | `false` | 始终 false；旧配置 `triggerEffects=true` 不会被当作开启授权 |

`mechanicalResistance=supported` 是共享能力表声明，不是单台扳机已通过真机阻力验证。APEX 5 的 `documentedIntent` 只是资料中的阻力意图，不代表本应用可以驱动。

### `dsp`

| 字段 | 值 | 说明 |
|---|---|---|
| `nominalShape` | `six` \| `four` \| `dualGripContinuous` \| `unknown` | S6 为 six；F4/R4/G4 为 four；APEX 5 为 dualGripContinuous；无能力表为 unknown。仅表示标称形状，策略以 `model.policy` 为准 |
| `enabledOutput` | `none` \| `six` \| `four` \| `gripOnly` | 当前软件音频输出的实际形状：S6 为 six，F4/R4 为 four，G4 或非直连回退为 gripOnly，不可用/待机/未知为 none |

`nominalShape` 是标称能力，`enabledOutput` 才表示当前可用形状。G4 的 `four → gripOnly` 和 S6 回退的 `six → gripOnly` 是预期结果；`gripOnly` 只含双握把两个位置。该字段不表示硬件输出已通过验证。

### `output`

| 字段 | 值 | 说明 |
|---|---|---|
| `applicationEligible` | boolean | 当前是否满足能力表与就绪条件；非直连回退只对已证明的握把为 true |
| `hardwareVerified` | `false` | v1 始终为 false |
| `reason` | null \| 原因码 | 可用时为 null；否则按优先级给出原因 |

原因码：`unsupported_product`、`session_attached`、`ambiguous_device`、`standby`、`input_unavailable`（直连但无输入）、`control_unavailable`（非直连且无输入）、`readonly_candidate`（APEX 5 只读候选）。构建时优先级为：无能力表 → 会话占用 → 设备歧义 → 待机 → 输入/控制不可用；APEX 5 候选固定为 `readonly_candidate`。`applicationEligible` 只是本 DTO 的就绪声明；本阶段没有任何选择或马达路由读取它。会话占用时 `audio.maxChannels=0` 表示新会话/当前应用不可用，不表示该型号或运行中会话物理上没有音频能力。

### `native`

| 字段 | 说明 |
|---|---|
| `input` | 原生独立按键输入能力（旧 `nativeButtons`，当前仅 KP70C 六通道系列）；不是标准 XInput 输入 |
| `rawM` | 原始 M 键组合观察能力，当前与 `input` 同源；不表示已开启或已写入 |
| `gyro` | 体感能力，仅 S6 |
| `dualSense` | 存在已知 S6/F4/R4/G4 桥接策略；PG01A、APEX 5 和未知为 false |
| `driver` | 隔离/HidHide 能力，仅 S6；不表示驱动已安装 |

`native` 是型号能力，不随本次输入、待机或会话状态改变。

## 型号与证据矩阵

下表以“能力表存在、直连、输入已观察、唯一且无冲突、无会话占用、非待机”为前提；不满足时按阻断规则把音频置零、`enabledOutput` 置 `none`。

| 身份/证据 | 物理位置 | 可用软件音频 | 扳机 | DSP | 输出与原生能力 |
|---|---|---|---|---|---|
| S6（5173/5174 等） | 六位置 present | 6，independent；肩/握把振动、扳机力反馈 | `none` / `supported` | `six → six` | eligible；`input/rawM/gyro/dualSense/driver` 均为 true |
| F4（512F） | 双握把 + 双扳机 present，肩部 absent | 4，independent；扳机为力反馈 | `none` / `supported` | `four → four` | eligible；`input/rawM/gyro` 为 false，`dualSense` 为 true，`driver` 为 false |
| R4（5133/5158 等） | 双握把 + 双扳机 present，肩部 absent | 4，shared；扳机为同包振动，`independent=false` | `shared` / `none`；`gamePulseCandidate=true`，`gamePulseEnabled=false` | `four → four` | eligible；`dualSense` 为 true，其余原生为 false；默认脉冲关闭 |
| G4（5126 等） | 仅双握把 present，肩部和扳机 absent | 2，independent；仅握把振动 | `none` / `none` | `four → gripOnly` | eligible；`dualSense` 为 true，其余原生为 false |
| 非直连回退 | 型号声明的物理位置仍保留 | 仅双握把 2 个位置；肩/扳机不可用 | 保留型号声明 | 标称不变，`→ gripOnly` | eligible；不会提升为六/四位置 |
| APEX 5（37D7:2501） | 肩部 absent、双握把 present、双扳机 present（4 个物理反馈位置，非 4 VCM） | 0 | `unknown` / `documentedIntent`；脉冲 false | `dualGripContinuous → none` | `applicationEligible=false`，原因 `readonly_candidate`；`physicalDevice=present`，精确 `Flydigi APEX5 Wireless` 为 present/receiver、精确 `Flydigi APEX5` 为 absent/usb、未知为 unknown/unknown，`inputObserved` 仅在唯一在线 XInput 观察时为 true，绑定 unverified，`hardwareVerified=false`，原生全 false；独立 mapped 只读证据（含实际 `interfaceGroup`）不授权输出 |
| PG01A（目录存在、能力表无条目） | 全 unknown | 0，relation unknown | `unknown` / `unknown` | `unknown → none` | `unsupported_product`；保留北通 PG01A 型号身份 |
| 未知/路径不匹配/VID 冲突 | 全 unknown | 0，relation unknown | `unknown` / `unknown` | `unknown → none` | `unsupported_product`；`brand=unknown`，`code/name=null`，保留可用的已观察 VID/PID，原生全 false |

阻断证据的优先级：直连无输入 → `input_unavailable`；非直连无输入 → `control_unavailable`；待机 → `standby` 且 `controllerConnection=standby`；重复/关联冲突 → `ambiguous_device` 且 `physicalBinding=ambiguous`；会话占用 → `session_attached` 且 `sessionAttached=true`。会话合并会把可用设备的原因改为 `session_attached`，但保留 `unsupported_product` 或 `readonly_candidate` 这两个更基础的原因，避免把未知型号或 APEX 5 只读候选误报成可恢复的会话阻断。这些情况下 `applicationEligible=false`、音频全部不可用、`maxChannels=0`、`enabledOutput=none`，但型号物理声明和原生能力仍保留。

## WebUI 展示与兼容边界

- Web 校验明确检查每种 policy 的位置、作用和当前音频量：S6/F4 为机械阻力扳机，R4 为共享报告触觉，G4 仅握把；即使外层 VID/PID 与 policy 一致，伪造的 G4 六位能力体仍被拒绝。未知只读候选使用通用说明，不冒称飞智型号。


- `src/BT-Haptics.Web/wwwroot/hardware-capabilities.js` 是无 DOM 的纯展示归一化模块。只有结构、枚举、固定位置、数量关系和就绪条件全部自洽的 v1 才返回 `trusted: true`、`source: "v1"`，并允许 `outputEligible` 为 true。
- 缺失或 null 的 `hardwareCapabilities` 返回 `source: "legacy"`；存在但版本不认识、结构不完整、字段伪造或自相矛盾时返回 `source: "unrecognized"`。两种回退都返回 `trusted: false`、`outputEligible: false`。WebUI 仅对“真实旧版设备且完全缺失 DTO”（非 null、非只读/候选/飞智）保守展示双握把；显式 null、未识别/矛盾 DTO、只读与 candidate 不获得任何可控位置或真实启动路径。旧顶层 `shoulders/direct/nativeRhythm` 不会恢复肩键或扳机，也不会授权任何原生写入。
- 校验包括：六个位置 ID/顺序/kind；`model.policy` 枚举及其与 `dsp.nominalShape` 的对应；`maxChannels` 必须等于 `availability=available` 的数量；`dsp.enabledOutput` 与可用数量匹配（none=0、six=6、four=4、gripOnly=2）；available 必须有物理 present；非直连只能有握把 available；eligible 要求输入已观察、连接 confirmed、无会话/歧义、原因 null、可用数大于 0 且输出非 none；不可用则必须零音频且输出 none；v1 不允许 `hardwareVerified=true` 或 `physicalBinding=verified`；APEX 5 必须精确 `37D7:2501`/APEX5、只读且无音频，并保持双握把/双扳机 present、肩部 absent、阻力意图和保守原生字段；APEX 5 接收端/传输仅允许 `present/receiver`、`absent/usb` 或 `unknown/unknown`，controllerConnection 仍为 unknown；兼容旧只读 DTO 的双扳机 unknown 但不得授权输出；未知身份必须保持全 unknown/零音频；`shared`/`independent` 与扳机独立标志、振动/阻力语义必须一致；脉冲默认值必须 false。
- DTO 还必须与外层实际设备对象一致：正输出资格要求真实 `device.pid` 且与 `model.productId` 匹配；北通校验品牌/提供商、`modelCode`、`direct`、`input`、`sessionAttached`、`access` 与 `dsBridge.version/policy`；飞智必须同时具备 `brand/provider=flydigi`、`37D7:2501`、`APEX5`、`access=readonly`、`candidate=true`、`outputVerified=false`。任何 `readonly`/`candidate`/`outputVerified=false` 外层标记都不能接受正的北通 DTO；显式飞智包装配北通 DTO 一律按未识别回退且保留只读警告。HTTP 已移除路径，因此浏览器不要求路径。未知品牌 DTO 只允许保守零输出，不因外层北通目录字段而提升。
- Phase 4 的 `mappedInput` 是独立的只读证据，不改变 v1 的 `evidence.physicalBinding`（仍固定 `unverified`）。`source=ig00-hid-mapped` 是历史兼容 wire token，实际组由 `interfaceGroup`（`IG_00`..`IG_0F`）给出；后端要求顶层、硬件 DTO、实际 mapped path 与响应组一致，未验证证据不带组；浏览器旧 DTO fixture 缺少组时仅按 IG_00 兼容显示。只有 `mappedPhysicalBindingVerified=true`、组号合法且 15 字节 GamePad descriptor 完全符合实测形态（按钮 ReportCount=1/BitField=0x0002，XY link=1、Rx/Ry link=2、Z link=3、Hat link=0/BitField=0x0042，轴逻辑最大 -1 按位宽归一，Hat HasNull 且 0..15 中 1..8 之外为无方向）时，才允许 mapped 输入；旧版省略 mapped 字段仍可展示，部分或伪造字段回退为不可信，绝不授权输出。只有新鲜、ID/组匹配的 mapped sample 能点亮 APEX 5 标准图；Z 组合扳机单独显示，独立 LT/RT、M、Home、体感不可读取。mapped 证据不依赖 XInput slot 观察，`inputObserved` 不因 descriptor 绑定变 true。显式选择标准浏览器 Gamepad 的 APEX5 观察层仅作非物理绑定显示，详见 [APEX 5 Phase 4](flydigi-apex5-phase4.md)。
- `hardware-capabilities.js` 还导出 `capabilityControls`（已验证的模型/连接可用位置与效果）和 `audioRoute`（叠加当前 profile 的握把/扳机所有权）。WebUI 的音频控件、通道选择、扳机调参、游戏预设、音乐方案、效果架、预览与马达测试都以它们为准：G4 只有双握把；F4 无肩键；R4 扳机为共享 `0x16` 振动，没有机械阻力，游戏占用握把时禁用音频扳机；S6/F4 才显示机械阻力参数。R4 的左右扳机仍是“独立调参”，但“报告/所有权”是共享的，界面与提示明确区分两者。
- `workspace.js`、`audio-controls.js`、`channels.js`、`trigger-tuning.js`、`game-presets.js`、`game-library.js`、`effect-rack.js`、`six-channel-preview.js`、`events.js` 和 `gamepad-monitor.js` 均使用上述能力投影；切换设备时通道选择落到合法默认。后台差异检测把 `hardwareCapabilities` 纳入比较，原始 M 键、DS 图示、来源模式与热插拔快照仍走原有路径。
- 旧版测试夹具、旧后端或旧模拟数据没有新字段时只安全降级为双握把；伪造 `hardwareCapabilities` 不能覆盖既有顶层字段，也不能获得输出资格。`channels[6]` 与 `triggers` 左右旧值在 Rust 配置归一化中保留，但不会因此启用不支持的输出。
- 会话占用时摘要使用“新会话可控/新会话可用音频 0 位置（当前会话占用，不代表型号无音频）”，不把当前新会话资格说成运行中会话或型号物理无音频；非直连且 `maxChannels=0` 时只说明“非直连且无可用握把音频”，不会误称“仅握把可控”。

## 离线测试与边界

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml
cargo test --locked --manifest-path desktop/Cargo.toml --features full
cargo test --locked --manifest-path desktop/Cargo.toml --features lab
cargo test --locked --manifest-path engine/Cargo.toml
cargo test --locked --manifest-path padlink/Cargo.toml
node --test --test-isolation=none "tests/web/*.test.mjs"
git diff --check
```

- Rust 用例显式覆盖 S6 5174/5173、F4 512F、R4 5133/5158、G4 5126、未知/非法/VID 冲突、PG01A 无能力表、非直连回退、无输入、待机、歧义、会话占用，以及 APEX 5 只读候选和输入观察；并断言 v1 序列化（含 `model.policy`）、接收器/有线/未知语义、旧顶层字段和 `dsBridge` 兼容，以及飞智纯决策使用分组接口证据的 fake-case。Phase 4 额外覆盖严格 IG_00..IG_0F 祖先链、present/started、同 PID 多容器且 XInput slot 为 0、跨组/同容器两组、未知/不匹配 bus、重复 collection/错误描述、真实 descriptor/ReportCount/BitField/link collection、usage/报告长度/Hat 中性值/轴边界/Z 组合、完成时刻 250ms 缓存、50ms 预取、单飞/取消/drain/迟到代际、超时不延长 TTL、descriptor/arrival/组号失效、状态区分、HTTP 隐私移除与只读授权边界。
- Node 用例覆盖纯辅助的可信/回退/伪造输入，以及 fake DOM 下的设备列表、选中型号摘要和只读提示；不启动浏览器。
- 以上测试全部离线、mock/fixture 驱动：不打开真实 HID、不调用真实 XInput/马达写入、不访问物理 APEX 5、不运行驱动/HidHide、不启动引擎或浏览器 E2E。测试通过只证明能力声明、兼容性和展示逻辑，不代表任何型号或单台设备已通过真机输出验证。
- 在受限沙箱中若桌面全量测试因临时目录的 `ReplaceFileW` 权限失败，应区分环境限制与逻辑失败；不要修改全局环境或权限来绕过。本阶段不执行真机验收，不修改 CI、远程仓库或驱动。
