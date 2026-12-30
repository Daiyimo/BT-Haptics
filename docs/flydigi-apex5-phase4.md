# 飞智 APEX 5 Phase 4：严格实体绑定的 IG_0x 只读映射输入

**本阶段新增的是只读输入与连接证据，不是输出授权。** APEX 5 的 `IG_00..IG_0F` 中与精确设备证据匹配的 HID 固件映射可以在用户打开「手柄测试」时按需读取；所有真实飞智输出仍然硬拒绝，`physicalBinding` 继续保留给尚未验证的 XInput 槽位绑定。历史 wire source 标识仍为 `ig00-hid-mapped`（兼容旧消费者），实际接口组由 `interfaceGroup` 给出，绝不把 IG 索引当作 XInput slot。本轮不安装 GameInput runtime、不下载或绕过 v4 身份接口、不启动真实 app/驱动/浏览器、不执行任何真实 HID/XInput 写入、震动或固件操作。

## 真机只读证据

独立验收证据：本地未纳入版本控制的 `artifacts/apex5-review-20261230/astra-ig00-readonly-20261230.md`，SHA-256 `64363613A0A9FBA3E6AC62457D41943018DDAC3C328C476AA64399D9561375C1`；补充详细 descriptor 元数据：本地未纳入版本控制的 `artifacts/apex5-review-20261230/astra-ig00-descriptor-meta-20261230.md`，SHA-256 `64E81341651CCFFB4D7B9D1A74368660EE5CDDBB6D791CCB7CC6060B0EFCDDE6`。

- 无线验收机器上，`37D7:2501` REV `0800` 的 USB bus 描述为精确（trim 后、大小写不敏感）`Flydigi APEX5 Wireless`，枚举链为 USB composite → `MI_00` → USB `IG_00` → HID `IG_00`，四层同一真实非零 Container。
- 后续有线验收设备上，typed HID 路径为 `VID_37D7&PID_2501&IG_02`，USB 侧为 `IG_02`，经 USB `MI_00` 直接指向同一 USB composite，同非零容器、present/started、无错误；composite BusReportedDeviceDesc trim 后精确为 `Flydigi APEX5`。Astra 以只读元数据方式（`CreateFile` access=0/share=3，未读取任何报告）核验 HID caps 与 descriptor 与既有严格形态完全一致。该证据只证明有线连接、接口组和只读映射输入，不证明 XInput slot 绑定或输出。文档不记录实际实例 ID、容器值或其他设备标识。
- HidD 属性为 `37D7:2501`，HID 版本 `0000`；HidP CAPS 为 Page `0001` / Usage `0005`（GamePad），Input `15`、Output `0`、Feature `0`；一个按钮 CAP（Page `0009`，Usage `1..10`，Report ID `0`，ReportCount `1`，BitField `0x0002`，LinkCollection `0` / LinkUsage `5` / Page `1`），六个数值 CAP（Page `0001` 的 X/Y/Rx/Ry/Z 16 位、逻辑 `0..-1` 按位宽实际为 `65535`；Hat 4 位、逻辑 `1..8` 且支持 null；Report ID `0`）。实测 link：X/Y 为 `1`、Rx/Ry 为 `2`、Z 为 `3`，三者 LinkUsage `0` / Page `1`、BitField `0x0002`；Hat 为 LinkCollection `0` / LinkUsage `5` / Page `1`、BitField `0x0042`；每个 Value 的 ReportCount 为 `1`。
- 严格只读 `GENERIC_READ`、overlapped 实际收到 15 字节报告；验收记录没有保存原始按键内容。根据微软 [HIDP_CAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidpi/ns-hidpi-_hidp_caps)，Windows HID 报告缓冲区总是含首字节报告 ID；无编号时为 `0`。真实 15 字节缓冲区首字节为 `0`，代码同时验证描述符编号、缓冲区首字节和总长度，再调用 HidP。
- 公开映射依据：[DirectInput and XUSB devices](https://learn.microsoft.com/en-us/windows/win32/xinput/directinput-and-xusb-devices)。按钮 `1..10` 对应 A/B/X/Y/LB/RB/View/Menu/LS/RS；X/Y 为左摇杆，Rx/Ry 为右摇杆，Z 为左右扳机组合，Hat 为方向。

**不能从该证据推出的能力：** Z 是组合扳机，不能恢复独立 LT/RT；M、Guide/Home、触摸板、体感、真实力反馈输出和扳机抵抗均未验证。bus 描述只证明连接类型：精确 `Flydigi APEX5 Wireless` 才标记 `receiver=present/transport=receiver`，精确 `Flydigi APEX5` 才标记 `receiver=absent/transport=usb`；未知描述 fail closed mapped 并保持 `unknown/unknown`，接收端存在不证明无线控制器已唤醒。控制器新鲜样本必须另有实际匹配的 IG_0x 报告。当前系统 GameInput.dll 为 `v0.2309.26100.9278(v0)`，没有 v4 的 `GetXInputDeviceIndex` + `GetContainerId`/`GetPnpPath`，因此 XInput VID/PID + 唯一 slot 仍然只是未绑定观察。

## 严格 Win32 实体图

`desktop/src/hardware/discovery.rs` 读取 `CM_Locate_DevNodeW`、`CM_Get_Parent`、`CM_Get_Device_IDW`、ContainerId、present/started、BusReportedDeviceDesc 与到达时间。`flydigi::verify_ig` 只接受以下精确图（同一 `IG_0x` 组）：

```text
HID\VID_37D7&PID_2501&IG_0x\<instance>
  └─ USB\VID_37D7&PID_2501&IG_0x\<instance>
       └─ USB\VID_37D7&PID_2501&MI_00\<instance>
            └─ USB\VID_37D7&PID_2501\<instance>
```

- HID path 必须是精确 `37D7:2501` 的 `IG_00`..`IG_0F`，只允许可选的精确 HID 类 GUID 后缀；拒绝松散 substring、错误 VID/PID、`IG_10`/`IG_0G`/额外后缀、其他 MI/COL 或伪造 GUID。HID PnP、USB IG、USB MI00 与复合父链必须组号一致。
- 每层必须 present/started、容器非零且相同、直接父链精确匹配；同一容器只能有一个目标 HID/USB IG_0x/MI00/复合父设备（跨所有组只允许一个 IG 节点），且 HID 枚举中同一路径和同一容器都只能出现一次。
- 任何缺失、重复 collection、错误父链、虚拟/错误设备、容器不一致、属性不符或描述不符都使 mapped 证据失败。`usb_nodes` 枚举不完整时不启用 mapped。
- 同一 PID 的不同真实容器各自建立独立实体记录，不借用 XInput slot 做关联；只有 mapped 证据验证成功才保存私有 `mappedPath`。HTTP `public()` 移除 `path`、`reportPath` 与 `mappedPath`，浏览器不接收原始路径或实例。
- 连接类型由精确 trim 后、大小写不敏感的 `BusReportedDeviceDesc` 证明：`Flydigi APEX5 Wireless` 为 receiver，`Flydigi APEX5` 为 USB wired；其他描述使 mapped fail closed，且不把未知推断为 receiver。诊断报告实际 `interfaceGroup`、`transport`、`connection`、`wirelessReceiverPresent`、`wiredUsbPresent`、`mappedPhysicalBindingVerified`、`controllerFreshSample` 与 `slotObservation`；保留 `ig00*` 旧键作为跨所有 IG_0x 的历史兼容名。接收端 present 不等于控制器 fresh sample。
- 现有 MI02 `COL01 FFA0:1`（I32/O32/F0）与 `COL02 FFEE`（I0/O13）诊断保留；FFEE 只作诊断，不当作输入。

## 只读 HID 状态机

`desktop/src/hardware/mapped_input.rs` 只使用 `GENERIC_READ` 和共享读写打开精确验证的 IG_0x；不调用 `WriteFile`、`HidD_SetOutputReport`、Feature 写入、`HidD_FlushQueue` 或任何厂商命令。复用 `native.rs` 的 overlapped `Request`、取消和 drain lease。

- 每次实际读取前、后都复核 HID 属性、HidP CAPS、15 字节报告形态以及完整 CM 实体图；超时或错误路径也复核。读取完成必须恰好 15 字节，Report ID 0；`HidP_GetUsages` / `HidP_GetUsageValue` 按实测 usage、link collection 和位宽解码，不猜测字节偏移。中立 Hat 实际由 API 返回 SUCCESS + 4 位值（如 0 或 15），1..8 以外均映射为无方向，超出 4 位才拒绝；不把普通中立输入误判为 API null。
- 单飞 worker 由用户打开测试时按需启动，不在后台自动激活，也不充当 keepAwake。请求不阻塞 HTTP；等待/忙/超时/断开/无效状态互不混淆，非 valid 响应不返回全零有效数据。
- 样本年龄从 HID 读取实际完成时刻计算（不是耗时 post-read 复核之后），缓存严格限制在 250ms 内；超过 TTL 才到达的样本不会当新鲜。持续轮询时，样本超过约 50ms 且无 flight/退避会预启动下一只读采样，同时只返回仍新鲜且同代际的旧 cache；没有轮询就没有后台循环。超时不延长旧样本 TTL，断开、换代、错误 caps 立即清空；取消后的 overlapped 请求由 drain 持有 lease，直到内核完成。
- cache 命中使用轻量 CM 直接链/arrival 与实时 HID 元数据检查，避免每 25ms 全量 USB/PnP 枚举；实际 worker 读取前后仍做完整枚举、唯一性和 descriptor 校验。`MappedIdentity` 包含实际 `interface_group` 与 `bus`，同 ID 重插、容器/路径/实例/组号/总线/descriptor/arrival 变化、会话占用、设备切换和断开都会清除旧样本或拒绝旧代际。
- 只把 `mappedPhysicalBindingVerified` 严格为 true 的飞智设备路由到 mapped 读取；同 PID 多实体在实体验证后仍可各自读取。`input/inputObserved` 只表示真正唯一的旧 XInput 在线观察；即使 XInput slot 为 0，只要 mapped descriptor 验证通过仍可按需读取，但不能据此声称控制器已唤醒。其他设备保留原未绑定 XInput 观察 fallback 的单实体约束，并明确标为独立来源，不能借 IG_0x 证明 slot 或真实输出。

### 固件映射值

- HID 按钮位 `1..10` 映射为标准 Xbox 图位：A/B/X/Y、LB/RB、View/Menu、LS/RS。独立 LT/RT 位（标准位 6/7）和 Home 位永不置位。
- X/Y、Rx/Ry 归一化为 `-1..1`，Y/Ry 按 XInput 方向取反；Hat `1..8` 映射方向，0..15 中其余合法值表示居中且不置方向位。
- Z 保留组合原始值与归一化显示，但 UI 只作为独立「Z 组合扳机」标签；不会制造独立 LT/RT，也不会在无有效样本时显示 0% 误导。

## DTO 与 WebUI

- v1 的 `evidence.physicalBinding` 仍只表示 XInput slot 映射，当前固定 `unverified`。新增独立的 `mappedInput`（历史 wire `source: "ig00-hid-mapped"`、`mappedPhysicalBindingVerified`、`interfaceGroup: "IG_00".."IG_0F"`、严格 `descriptor`）和顶层 `mappedPhysicalBindingVerified`；未验证证据不带 `interfaceGroup`。它们不改变 `output.applicationEligible=false`、`hardwareVerified=false`、`outputVerified=false`，也不授权任何 host/API/engine/浏览器输出。后端 mapped 读取必须要求实际路径组、顶层证据组、硬件 DTO 组和响应组一致，缺失/伪造组拒绝；浏览器旧 DTO fixture 缺少组时仅按 IG_00 兼容显示，不能授权后端路径。
- `hardware-capabilities.js` 对新增字段做严格、兼容校验：旧版省略 mapped 字段仍可展示；部分、伪造、未知版本、组号不一致或自相矛盾的 DTO 一律不授权。只有新鲜、ID/组匹配且来源为 mapped 的样本可以点亮 APEX 5 标准映射图的 ABXY、方向键、双摇杆、LB/RB、View/Menu、LS/RS；M、Home 和独立 LT/RT 永不点亮。没有 XInput slot 观察但 mapped 证据有效时，测试页和自动优先选择仍可按需打开该只读映射，不启动输出。
- 独立 LT/RT 在 mapped 本地目标上明确显示「不可读取」，不显示 0%；Z 有新鲜样本时才显示。精确 APEX5 物理目标且用户显式选择标准浏览器 Gamepad 时，允许同一 APEX5 模型/照片的“XInput 观察（非物理绑定）”显示层；它只显示标准 ABXY/方向键/双摇杆/LB/RB/View/Menu/LS/RS 和浏览器逻辑 LT/RT 数值，屏蔽 Home/M/独立原始扳机，不自动绑定、不点亮未支持热点、不启用震动，不改变 mapped 直接读取的优先级。切换来源、模型、显式浏览器选择、断开/重连或 DS 模式时清除旧样本/高亮，并中止旧请求，迟到回复不回填。
- 能力 DTO 同时区分“4 个物理反馈位置（双握把震动、双机械力反馈扳机）”与“音频候选双握把 2，当前可控 0”；双扳机 presence 为 present 仅表示公开型号事实，不表示输出可用。UI 文案明确说明只读表示尚未验证真实输出，不是手柄只有 2 马达或无力反馈。
- 北通原生 M-only 物理图、DS 兼容独立 PS5 图与既有 Phase 2 hotplug 策略保持不变。

## 厂商原生与反馈能力边界

- 实际 MI02 `COL01 FFA0:1` 为 I32/O32/F0，`COL02 FFEE` 为 I0/O13；真实只读 `GENERIC_READ` 400ms 没有报告。当前不启用厂商路由、查询或采样命令。
- 本阶段不实现厂商 V2 被动帧识别，不复制 SDL/OpenFlydigi 的专有或参考实现代码；只把公开来源作为研究链接：[SDL 固定提交](https://github.com/libsdl-org/SDL/blob/1edd62c75c12cbcac6479a52cf8a15284dfa8d7c/src/joystick/hidapi/SDL_hidapi_flydigi.c)（Zlib）、[OpenFlydigi 固定提交](https://github.com/mkaliaha/openflydigi/blob/94cb58e984a0718632a04d5b818b7b251edb47ca/docs/research/steam.md)（CC0）。
- 未经验证的 `0x11`、`0x1C`、`0x12` 等厂商写命令保持禁止；没有独立 LT/RT、扳机抵抗或真实力反馈输出的额外证据，不能宣称原生反馈能力。当前阶段可靠交付是 IG_0x 固件映射只读输入，原生反馈仍待授权真机验证。

## 手工验收清单（尚未由本轮真机执行）

以下步骤只用于 Astra 获得授权后的手工只读复核；当前阶段没有执行真实 app、浏览器或手柄操作：

1. **接收器在位但手柄关机：** 确认设备列表显示接收端 present / transport receiver，但 `controllerFreshSample=false`、`slotObservation=false`、mapped 图不亮；打开测试页后状态可以是 waiting/timeout，不得填零或冒充已唤醒。按 Home 唤醒或重新连接控制器，再确认 mapped `state=valid`、样本年龄 <250ms 才出现按键/Z；Z 仍是组合值，LT/RT 仍显示不可读取。
2. **第二只手柄：** 同时接入两只同 VID/PID 实体，确认各自真实 Container 独立；XInput slot 只作为未绑定观察，不用于把某一 slot 绑定到 mapped 实体。验证一只按键只点亮其自身测试目标，切换目标后旧高亮清除；任何输出仍禁用。
3. **已有虚拟 pad / 顺序变化：** 在已有虚拟 Xbox/DualSense pad 或浏览器手柄枚举顺序变化时，确认 mapped 目标仍按实体 descriptor/container 选择，不把浏览器别名、虚拟 pad 或 slot 顺序当作物理绑定；未绑定 XInput 的数字可以显示但物理图不亮/不移动，DS 兼容图保持独立。
4. **断开/重插与 binding 变化：** 拔插接收器、同 ID 快速重插、改变 descriptor/证据，确认旧样本/旧高亮立即清除，迟到回复不回填；持续轮询时更新频率改善且不堆叠读请求。
5. **原生反馈边界：** 确认 MI02 FFA0/FFEE 仍只做诊断，不发送 `0x11`/`0x1C`/`0x12` 或任何厂商命令；GameInput v4 不存在时不升级/绕过，APEX 5 双握把软件输出尚未验证且保持禁用，机械阻力无协议验证，不用其它马达冒充。

## 离线验证与后续真机探针

默认测试全部使用 mock/synthetic：

```powershell
cargo fmt --manifest-path desktop/Cargo.toml
cargo test --manifest-path desktop/Cargo.toml --features full hardware::
cargo test --manifest-path desktop/Cargo.toml --features full http::tests
node --test --test-isolation=none "tests/web/*.test.mjs"
python -m py_compile tests/e2e/webui_e2e.py
```

Rust 用例覆盖 HID/USB 精确 `IG_0x` 路径与错误父链、present/started/同容器、虚拟/重复/缺失、跨组/同容器两组、有线/无线/未知 bus 与不匹配、同 PID 多容器、错误描述与属性、HID descriptor/usage/报告长度/Hat null/轴边界/Z 组合、缓存 250ms、单飞/取消/drain/迟到代际、组号/代际变化、状态区分、只读授权与隐私。Node fake actual handlers 覆盖 IG_02 动态标签、新鲜 mapped 图、Z 显示、LT/RT 不可读取、显式浏览器观察、非标准回退、来源切换清理、过期/断开/重插、伪造证据、未绑定 XInput 不亮、北通 M-only 与 DS 独立。E2E mock 使用参数化 `IG_02` 有线证据与异步 waiting/disconnected 状态，并覆盖本地 sidecar 与 DS 图像计算样式；本轮没有启动真实浏览器或 app。

显式真机探针只在后续 Astra 获得授权并实际运行：

```powershell
cargo test --manifest-path desktop/Cargo.toml --features full hardware::mapped_input::tests::live_ig00_read_only_probe -- --ignored --exact
```

该探针仅 `GENERIC_READ`，最多约 2 秒、每 25ms 调用只读 API，要求至少一次 `state=valid`、样本年龄 <250ms、Z 非空、独立 trigger/M 为 null、输出硬拒；waiting/busy/timeout 不算通过。它不打印或保存原始输入，默认测试不会自动执行。2026-12-30，Astra 在获授权的 V_CXYUCAI-PC0 单个实体接收器上独立执行该探针：实际路径类 GUID 由 `HidD_GetHidGuid` 核对为 `{4d1e55b2-f16f-11cf-88cb-001111000030}`，严格物理链、容器、描述符与报告验证均通过，实际产品读取路径取得至少一个新鲜有效样本，1 项通过（测试耗时 0.05 秒）。未保存原始按钮、轴值或路径标识，未发送任何输出。当前仍未验证实体各键行程/映射、关机再唤醒、双设备或虚拟设备混用、XInput slot 真实绑定、GameInput v4 身份接口、厂商原生查询/反馈以及任何真实输出；这些均不应被本阶段的软件或单一接收器探针通过结果掩盖。
