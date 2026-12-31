# 测试指南

## 离线反馈验证

运行 `python tools/feedback_collect.py` 会在 artifacts/feedback 下构建候选并从解包源码重建，根目录启动器保持原样。需要安装时显式传入 `--install-root`，已有启动器会先备份到本次运行目录的 BT-Haptics.previous.exe。结果文件以候选哈希标识命令，另记录安装参数和旧文件哈希。验证失败时会回滚本次安装。如果其他程序已替换根目录启动器，会保留备份并报告冲突。

用 `--reviewed-head <提交>` 单独指定本轮修复前受审的提交，未提供时留空。构建提交另记于 `environment.head`。可用 `--vendor <目录>` 指向已有的锁定依赖，默认先查找源码包中的 `engine/vendor`，缺失时通过 `cargo vendor --locked` 同步三个项目。

## 自动化测试

### 桌面程序和桥接

```powershell
./tools/build-engine.ps1
cargo test --locked --manifest-path desktop/Cargo.toml --features full
cargo test --locked --manifest-path padlink/Cargo.toml
python tests/test_source_pack.py
```

桌面测试检查配置兼容性、设置映射、损坏恢复、设备识别、版本冲突、访问令牌和请求来源。完整版测试还会运行内嵌引擎的 `--device-layouts`，将原生设备的 PID 和通道布局逐项对照。桥接测试覆盖进程身份、输入映射、运动数据、反馈和隔离守护。上述命令不连接虚拟设备，不修改驱动和隔离规则。

### Windows 桌面启动

退出已有实例后，在仓库根目录运行以下测试。它们会用临时配置目录启动根目录的完整版 EXE，检查 Explorer 托盘注册、Windows 默认浏览器访问、图标和桥接文件，然后结束测试实例。浏览器会留下测试标签页，测试结束后可关闭。

```powershell
python tests/e2e/desktop_launcher.py
python tests/e2e/desktop_launcher.py --startup
```

在需要保留根目录原版时，可运行 `./tools/publish.ps1 -DesktopCandidate -OutputRoot "$PWD/artifacts/desktop-check"`。它只为当次完整版候选使用与根目录安装相同的同盘暂存和哈希校验，不替换根目录 EXE。优先在输出目录检查 Windows 本机区域，继承受限标记时才需要同盘可写的普通父目录。桌面测试还需确认 Python 测试宿主自身没有继承低完整性标记。可通过 `-Python` 指定系统 Python 的绝对路径。测试脚本退出时会停止临时服务，请关闭遗留测试标签页，实际使用时从启动器重新打开。

运行 `tests/e2e/webui_e2e.py` 时，如果电脑仍接着手柄，可在测试终端设置 `$env:BT_HAPTICS_E2E_DEMO = '1'`。这会让浏览器在演示场景使用空设备列表，报告中标记 `simulated_empty_scan`。模拟手柄场景会单独检查基础配置和专业配置共享运行模式、隔离开关与驱动检测、浏览器记忆、取消和接受双输入确认、两种会话的顶部停止按钮及移动端布局。启动与停止请求由测试拦截，不验证真机反馈。

手柄测试的原生图和 DS 兼容图随完整版页面一起加载。浏览器门禁模拟两种异常，包括页面载入后图片请求不可用和 PS5 图片主路径返回空内容，反复切换模式后检查 SVG 中手柄图片的实际解码像素。此检查只覆盖示意图，联网状态、测试数据与设备连接请分别确认。

若双击无反应，先运行 `icacls .\BT-Haptics.exe`。继承低完整性标签的程序可能无法与当前桌面交互。请将已核验的完整版放到普通用户目录。仓库父目录为普通目录时，也可用 PowerShell 7 执行 `./tools/publish.ps1 -InstallRoot` 后重测。不要更改整个仓库、系统临时目录或资源管理器的权限。

验收玩家包时，退出已有实例，解压 ZIP 后直接双击 EXE。检查托盘图标、自动打开的页面版本、再次双击 EXE 和托盘菜单退出。使用 `--no-browser` 的 E2E 不覆盖这些行为。若托盘和浏览器同时失败，请检查运行目录是否带有 Windows 低完整性标签，并在普通用户目录解压玩家包做对照。

### 完整版桌面门禁

在有 Explorer 的 Windows 桌面上用 `./tools/test-desktop-release.ps1 -PlayerDirectory <完整版目录>` 依次执行托盘生命周期、单文件冷启动、登录启动与二次激活。使用独立配置目录，默认浏览器会打开测试页面。脚本保留任何一项失败并以错误退出。无交互桌面的 CI 仍需通过浏览器门禁，发布前另外验证上述桌面行为。

浏览器套件验证首次教程聚焦、跳过与回看、基础与专业切换、混合比例保存和同一音源下六路 CSV 的加权结果。套件检查 1440、1024、390 像素宽度的主页面和调节入口、当前导航、焦点、前进后退、横向滚动，另测响应卡片键盘选择、引擎试算全程峰值、暂停与换信号、模拟遥测仪表和失联清空，以及六路诊断。完整版还用两台模拟标准手柄检查摇杆选择、预测限幅、断开清空和设置隔离，并检查同版本重复启动与冲突模式拒绝。截图和 report.json 位于每次指定的输出目录。

### Rust

```powershell
cd engine
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

覆盖同源混合比例和两端输出、适配器端口占用后重试、设置布局解码、曲线点校验、播放增益代际、静音门、DSP 释放与自适应路由，以及 rhythm 输出、Timing 分位数、writable ack 偏移、HID 64 字节边界与 bridge decode 的 trigger 边界、快速换侧和 XInput 退振重试。

### 飞智 APEX 5 离线回归

```powershell
cargo test --manifest-path engine/Cargo.toml
cargo test --manifest-path desktop/Cargo.toml flydigi
node --test --test-isolation=none "tests/web/*.test.mjs"
python -m py_compile tests/e2e/webui_e2e.py
```

这些用例只使用 fake/fixture，不调用真实 `XInputSetState`、不连接手柄、不运行驱动或 HidHide。覆盖 `37D7:2501` 的 USB/接收器同父 MI00/01/02、`045E:02E0`/`37D7:2502`/`37D7:2401`/`20BC:2501` 负例、缺失/重复容器与 slot、虚拟/键鼠集合、睡眠/迁移/slot 复用身份竞态、左右 16 位输出与静音、停止/失联不误归零、浏览器目标 fail-closed、独立配置键与旧北通配置兼容。桌面全量测试在当前 DSH 沙箱可能因 `ReplaceFileW` 拒绝访问出现既有配置覆盖失败，需区分沙箱限制与逻辑失败。详细说明与明日真机验收步骤见[飞智 APEX 5 Phase 2 离线适配记录](flydigi-apex5-phase2.md)。

### Phase 4 IG_0x 只读映射回归

```powershell
cargo fmt --manifest-path desktop/Cargo.toml -- --check
cargo test --manifest-path desktop/Cargo.toml --features full hardware::
cargo test --manifest-path desktop/Cargo.toml --features full http::tests
node --test --test-isolation=none "tests/web/*.test.mjs"
python -m py_compile tests/e2e/webui_e2e.py
```

这些用例仍全部使用 fake/fixture，不运行真实探针、HID、XInput、浏览器或输出。覆盖实测 descriptor（按钮 ReportCount=1/BitField=0x0002、XY link=1、Rx/Ry link=2、Z link=3、Hat link=0/BitField=0x0042）、中立 Hat 0..15、15 字节/Report ID 0、采样完成时刻与 50ms 预取、超时 TTL、descriptor/arrival/组号/路径代际、同 PID 多容器且 XInput slot 为 0、IG_00..IG_0F 严格同组链、IG_02 有线与 IG_00 无线、未知/跨组/两组同容器负例、`inputObserved` 仅 slot 观察、四物理反馈位置与零音频输出、Web 动态 IG_0x 标签/组校验/旧高亮清除、显式 APEX5 标准浏览器观察层、北通 M-only 与 DS 独立。显式 ignored 探针只编译不运行；真机手工清单见 [APEX 5 Phase 4](flydigi-apex5-phase4.md#手工验收清单尚未由本轮真机执行)。

`engine/src/win/direct_grip.rs` 的 fake `OutputTransport` 用例覆盖正式会话门控（纯模式/无握把/未启动不创建 owner）、严格 INFO 前置、64/255 硬限幅、20 Hz 与最新值合并、稳定音频 freshness、stop 零优先、写失败/断线后的单次归零与终态 uncertain。`engine/src/flydigi_ds.rs` 的纯解析用例同时由 engine 与 PadLink 编译，覆盖 32B `04 5A A5 EF`、i16::MIN 保留、Y 派生方向、按钮/方向/独立扳机/IMU 原始偏移、Dpad 多互斥中性、stale 中性和非法帧拒绝。所有用例均为离线 mock/fixture，不打开真实 HID、不发送任何真实握把/DS/扳机命令；旧 `win/flydigi.rs` 真实 worker 仍保持拒绝。

产品直接握把路径另有离线覆盖：Desktop 直接 HID metadata 路径/唯一 wired FFA0 链、`directGripCandidate` 候选与启动 fresh metadata 复验、`config::start_guard` 仅 custom/deep 双握把连续音频、独立 64 字节 lease schema/1 秒 wrapping freshness/host 刷新与失效、parent birth 校验和 `--flydigi-direct-grip-v1` 参数形状；Web `source-modes` 对 direct candidate/legacy/pure/full/适配器的门控，以及 hardware-capabilities 的 4 物理位置/2 可控候选/25% 上限文案。真实设备、正式 launcher、真实浏览器 E2E 和真机输出本轮均未运行。

原始输入与机械/DS 离线范围：`engine/src/win/flydigi_raw.rs` fake transport 覆盖 0x10/0x11 精确帧/checksum、32B 回复/五 flag/holder 严格边界、raw 已开启不改、set/readback 失败恢复、取消/断线不确定、旧/无关回复忽略、无报告和仅原 handle 恢复；`engine/src/win/flydigi_force.rs` 覆盖 typed 0x51 Normal/Race 低阻限幅、side/模式拒绝与 fake cleanup；PadLink `input` 覆盖标准 DS 按键/方向/独立 LT/RT/轴夹紧、M/Home 不映射、provider stale/disconnect 中性 ASB。全部使用 fake/mock，未运行探针、虚拟设备、驱动或真实机械/DS 输出。

Flydigi DS mock-only 桥另见 [DS mock 软件桥](flydigi-ds-mock-bridge.md)：共享 ABI 的 schema/seq/stale/wrap 测试、Engine 固定脚本 mock producer、PadLink 实际 shared-map 消费与 driverless `attach=false` 软件 loopback 自测。该自测仅在验证过 SHA256 的 libVIIPER.dll 下运行，不运行 `--attach`/`--preview`/`--web-native-v1`，不读取 HID/XInput、不创建虚拟 USB 挂载、不修改 Desktop DS gate。

### 有线握把 direct_vendor 一次性探针

`engine/src/win/direct_vendor.rs` 的单测只使用 fake transport，不打开真实 HID、不运行 CLI、不发送任何输出。覆盖严格 info/grip typed 帧、Apex 5 SKU/有线/固件校验、HID report descriptor 的 input04/output03 caps、路径/父链/容器/bus/唯一性、16 位高字节转换、50ms pacer/零优先/watchdog，以及预归零、左右低幅 200ms、失败/取消/身份变化/断开时同 handle 归零和不确定状态。自动化不执行真实入口 `--flydigi-grip-probe-v1 <exact-hid-path> <container-hex> --confirm-wired-low-pulse`；独立用户授权的有线7.0.4.5左右短脉冲实际通过，连续音频仍未验；风险、紧急拔线和后续 DS/机械扳机计划见 [有线握把探针](flydigi-grip-probe.md)。

### Phase 2 热插拔与共享型号图离线回归

```powershell
node --test --test-isolation=none "tests/web/*.test.mjs"
python -m py_compile tests/e2e/webui_e2e.py
```

Node fake DOM 用例覆盖初始选择优先级（含真实 `readonly+inputObserved` 飞智观察候选）与活动会话 owner、手动选择及确认、脏稿/活动会话下的后台扫描且不触发 `activity=1`、断线独立快照与同 ID 重连保留草稿、干净自动选择断开后跟随在线候选、手动/脏稿/会话 owner 保留快照、过期 `loadRevision`/请求竞态，以及保存、重置、预设、会话启动/停止、马达、序列号、档位和浏览器输出的真实 handler 守卫；同时检查快照提示的可访问性属性。型号图用例检查 APEX 5 的基线输入布局和真实本地照片几何（无图时隐藏图片及叠层）、A/Y 与 X/B 方向、右摇杆一致、未知型号仅文字诊断、无物理目标 706D 未连接预览与原 View 中心、北通缺失可信型号图的三槽文字诊断、显式 KP70C/706D 保留、演示 706D、北通真图/M 叠层及 DS 独立布局；未绑定或非标准输入不伪造物理图，精确 APEX5 目标上显式选择标准浏览器 Gamepad 时按“XInput 观察（非物理绑定）”使用模型布局/照片。新增本地 sidecar 纯模型断言：显式 flag 下精确 APEX5 的首页/侧栏/测试共用 `/apex5-local.png`、独立 492×340 缩放几何、隐藏 LT/RT/Home/M、切换到无图/北通时分别隐藏叠层或恢复对应热点位置和尺寸；无 flag、无目标、未知和其他型号不启用本地图。监测页回归还覆盖空设备默认 706D 且无亮键/马达、未知浏览器输入文字诊断与数字观察、KP70C→APEX5→其他北通→断开的真实图切换、显式浏览器观察、来源/模型/DS 切换清理、IG_02 动态标签与直接样本覆盖、选中飞智后切 DualSense 仍点亮 DS 按键/摇杆、generic XInput 自动回退的严格条件，以及不同 PID、同 PID 多实体、显式厂商冲突和飞智强制点击均不调用浏览器震动。

E2E mock 已同步无设备 706D 预览、未知浏览器输入中性观察、APEX5 首页/侧栏/测试同 URL 解码与资产 SHA、APEX5 断开恢复 706D 及重连恢复、北通 50 图与既有 DS 路径，并保留显式 706D 夹具和截图输出。默认断言 `local-apex5-art` class 与 `/apex5-local.png` 均不存在；显式 `--local-apex5-art` 时仅通过运行中的候选 HTTP 资源检查 492×340、146667 字节和固定 SHA-256，以及三处 URL、实际解码、照片热点中心与隐藏的 LT/RT/Home/M，不读取或复制任何私有图片。上述命令仅做 Python 语法检查，不运行浏览器、真实设备或驱动。

### DualSense 自动路由离线用例

`engine/src/capability.rs` 与 `tests/fixtures/dualsense-auto-routing.matrix.json` 固定 50 个鲲鹏 PID 的 S6/F4/R4/G4 策略和 12 组报文向量；测试把 JSON 当独立预期值，生产代码不读取该文件。运行 `./tools/build-engine.ps1` 后依次执行 `cargo fmt --manifest-path engine/Cargo.toml --all -- --check`、`cargo clippy --locked --manifest-path engine/Cargo.toml --all-targets -- -D warnings`、`cargo test --locked --manifest-path engine/Cargo.toml`、`cargo test --locked --manifest-path padlink/Cargo.toml`、`cargo test --locked --manifest-path desktop/Cargo.toml --features full`、`node --test "tests/web/*.test.mjs"`、`python tests/test_source_pack.py` 和 `git diff --check`。这些用例覆盖能力表与 DTO、路径/PID 边界、隔离与伪造能力拒绝、R4 合包释放/重试/限速与预算、G4 零写入、S6 等价输出、配置兼容与热保存预检；不连接物理 HID、不操作驱动或游戏。详细逐项状态见 [DualSense 自动路由验证记录](dualsense-auto-routing-verification.md)。

### 设备能力 DTO v1 离线回归

`hardwareCapabilities` 的字段和语义见[设备能力 DTO v1](device-capabilities.md)。本阶段用例只读取静态能力表、构造 mock 设备对象和 fake DOM：

```powershell
cargo test --locked --manifest-path desktop/Cargo.toml hardware::
cargo test --locked --manifest-path desktop/Cargo.toml --features full hardware::
node --test --test-isolation=none tests/web/hardware-capabilities.test.mjs tests/web/workspace.test.mjs
```

Rust 用例显式覆盖 S6 5174/5173、F4 512F、R4 5133/5158、G4 5126、PG01A 无能力表、未知/非法路径/VID 冲突、非直连回退、无输入、待机、歧义、会话占用，以及 APEX 5 只读候选和输入观察；同时断言 v1 序列化（含 `model.policy`）、接收器未知语义、既有顶层字段与 `dsBridge` 保持兼容，以及飞智 `decide` 仅用分组接口证据的 fake-case。Node 用例覆盖纯辅助的可信/旧版/未识别回退、外层设备身份与守卫一致性、伪造或矛盾 DTO 拒绝、非直连零音频与会话占用措辞，以及 fake DOM 下的设备列表、选中型号摘要和只读提示。

这些用例不启动引擎、不打开真实 HID、不调用真实 XInput 或马达写入、不访问物理 APEX 5、不运行驱动/HidHide，也不启动浏览器 E2E。测试通过只证明能力声明、兼容性和展示逻辑；不代表任何型号或单台设备已完成真机输出验证。受限沙箱中若全量桌面测试因临时目录的 `ReplaceFileW` 权限失败，应区分环境限制与逻辑失败，不修改全局环境或权限。

### Phase 3 能力保证贯穿真实输出离线回归

```powershell
cargo fmt --manifest-path engine/Cargo.toml --all -- --check
cargo fmt --manifest-path desktop/Cargo.toml --all -- --check
cargo test --locked --manifest-path engine/Cargo.toml
cargo test --locked --manifest-path desktop/Cargo.toml config::tests::policy_matrix
cargo test --locked --manifest-path desktop/Cargo.toml config::tests::r4_and_shared_split
cargo test --locked --manifest-path desktop/Cargo.toml config::tests::unknown_or_cross_vendor
cargo test --locked --manifest-path desktop/Cargo.toml hardware::tests::motor_rejects
cargo test --locked --manifest-path desktop/Cargo.toml session::tests::ds_policy_and_route
node --test --test-isolation=none "tests/web/*.test.mjs"
```

引擎 record-sink 用例在 standalone 与 bridge 两条路径上遍历全部 50 个 PID，故意传入非零扳机/肩键与 levels：G4 的 `0x16` 字节 4/5 永远为零且无其他 opcode，F4 无 `0x76`，R4 共享报告仅在明确启用音频握把时写入。S6/F4 初始进入分区、移交后的重复更新/停止/重连不写 `0x16`；只有应用已实际激活握把、在仍持有旧归属时交接，才允许一次旧归属清零并确认写入，写失败保留旧归属与清理责任。CLI 与 host 在打开 handle 前拒绝不支持的通道和跨厂商/未知目标。桌面用例覆盖每策略的 factory/normalize/settings/start_guard、非 pure 空输出启动拒绝（保存仍可关闭全部输出）、R4 机械阻力与振动分离、G4 旧通道数组保留但不生效、未知型号保守回退，以及 DualSense 路由的 typed `20BC:PID`/路径校验。Node 用例覆盖 S6/F4/R4/G4 控件与所有权、R4 `grip=false`/trigger-only 与缺失音频握把拒绝、仅缺失 DTO 的真实旧设备双握把降级（null/伪造/只读/candidate fail-closed）、预设与音乐方案不伪造输出、左右独立调参预览、效果架目标过滤、真实马达 handler 预检及旧来源模式/热插拔回归。

以上全部使用 mock、fixture、record sink 或 fake DOM；不启动浏览器、不打开真实 HID/XInput、不运行驱动或 HidHide、不发送任何实机马达指令。当前 DSH 受限沙箱中全量桌面配置测试仍可能因 `ReplaceFileW` 访问临时目录失败，该类环境失败需由独立完整验证区分，不通过放宽权限规避。

显式马达测试是独立于音频会话的诊断动作：WebUI 在 R4 游戏占用握把时禁用扳机测试（4/5），但用户仍可在停止会话后明确测试握把（2/3）；host/CLI 的通道预检只按型号能力拒绝不存在的通道，不把音频路由状态当作马达测试权限。

### 前端

```powershell
node --test "tests/web/*.test.mjs"
```

覆盖请求令牌/超时/取消与下载、ETag/错误、桥接就绪判断、配置深拷贝、通道分组与预设命名/锁定、未保存修改确认与扳机预设模式校验。Node 测试只运行纯逻辑，不启动浏览器。

`tests/web/bridge.test.mjs` 另覆盖 `ds-bridge.js` 的无 DOM 判定：策略可见控件、三套扳机文案互斥、原因码、重复 PID、驱动/隔离门控、无效或矛盾 DTO 阻断，以及 `triggerVibration` 的默认值和保存回读。

### 接收器防休眠验收

以下三路验证使用同一台机器、同一 KP70C 固件、同一 2.4G 接收器（20BC:5174）、同一 USB 口和相近电量，均从按 Home 唤醒后的相同空闲起点计时。记录固件版本、接收器端口、起始时间、最后一次手柄输入时间、有无隔离及日志中的请求类型；不要在同一时段运行北通智控或其他会访问接收器的程序。本轮不执行真机验证。

1. **退出托盘基线**：关闭「环境与设置 → 手柄防休眠」，退出托盘并确认进程已退出，关闭网页。不进行任何输入，记录从最后一次手柄输入到自动休眠的时长。此路作为无本程序后台请求的基线。
2. **关闭心跳且无主动后台请求**：保持防休眠关闭，托盘驻留，关闭网页；不点击刷新设备、不回到页面、不启动会话或原生测试、不进入独占配置。静置并记录到自动休眠的时长，确认本程序没有发送 STATUS 心跳或空闲 BATTERY 轮询。若仍观察到 BATTERY 请求，先区分是否由显式刷新、页面聚焦或会话等活动触发，并保留日志，不直接断言为后台轮询。
3. **开启心跳**：按 Home 唤醒，开启开关，确认有心跳回复。关闭网页，托盘保持运行。静置超过基线两分钟，再确认手柄仍在线且无需 Home 即可输入。分别在空闲、音频震动和 DualSense 会话下验证；记录会话是否占用控制接口，以及心跳是否因独占配置或北通智控而暂停。

关闭防休眠后，显式刷新或页面聚焦可触发一次受节流的活动查询；该查询不应被当作后台心跳。重启应用后确认开关保持用户设置，默认仍为开启。拔插接收器后检查自动重连，切换有线、接收器待机或启动北通智控后不应继续显示心跳成功。单次回复不能代替完整的静置验证。

### 桥接输出

```powershell
./tools/test-bridge-output.ps1 -Preview artifacts/local-1.3.0-rc.14/bridge/KunpengBridge.Preview.exe -Engine engine/target/release/bt-haptics-engine.exe
```

运行 `--test-output` 的 ack/挂起/终止自测，并解析 `--bench-feedback` 的 request-id 回显分位数。输出为软件 dry-run，不是真机 HID 延迟。

### 真实浏览器 E2E

```powershell
python -m pip install playwright==1.60.0
python -m playwright install chromium --only-shell
python tests/e2e/webui_e2e.py --bundled --candidate . --out artifacts/e2e-desktop
python tests/e2e/webui_e2e.py --public-only --candidate artifacts/public-1.3.0-rc.7/player --out artifacts/e2e-public
python tests/e2e/webui_e2e.py --candidate artifacts/bridge-web-lab-local --out artifacts/e2e-bridge
```

需要 Python Playwright 和 Chromium。可用环境变量 `BT_CHROME` 指定本机浏览器可执行文件。断开手柄后运行，脚本检查无设备页面、启动模式冲突和软件回环启停。每次启动会从独立数据目录读取 `api-token.txt`，为 `/api/*`（`/api/health` 除外）请求添加 `X-BT-Haptics-Token`，并断言缺少令牌或错误令牌返回 401、健康检查保持匿名；页面通过 `sessionStorage` 注入令牌，首个页面验证启动 URL 片段的令牌被保存并从地址栏移除。普通版测试通过 `BT_HAPTICS_DATA_DIR` 指定输出目录下的独立绝对路径，验证应用设置落盘、旧版本写入冲突、重启回读和启动失败处理。模拟 706D 的用例只在内存中保存设备配置，验证接口占用提示、连续模式切换、扳机参数跟随和预览环境状态。

## CI

`.github/workflows/ci.yml` 在 Windows 上检查三个 Rust 项目的格式、Clippy 和测试，另跑桌面端 `full`、`lab`、Windows 文件区域检查、离线证据、软件桥接、前端与源码打包测试。CI 从随附源码重建 ASB14，构建并审计完整版，再用 Chromium 对该候选执行 `--bundled` 用例，覆盖模拟 706D 和软件桥接生命周期。

## 手工验收清单

发布前至少走一遍：

- [ ] 无手柄启动：预览模式可切换六通道与 DS5 模拟反馈，不驱动真实设备。
- [ ] 有手柄启动：设备识别、通道调节、保存后重开程序仍保留。
- [ ] 音频触觉：启动、停止、播放增益、默认播放设备变化、进程退出与重连。
- [ ] 六通道节奏/自适应：左右肩键、握把、扳机输出与按住才输出。
- [ ] 先用低强度试扳机。设共用强度 0、左侧独立 15、右侧跟随，确认仅左侧响应，再逐级提高。检查左右握把快速交替和静音后退振。
- [ ] 从节奏切到连续，保存并重开，再切回节奏核对开关。断开并重连手柄，确认退振失败时有提示。
- [ ] 在两个游戏中分别保存不同增益，重启游戏后核对。用相同可执行文件切换方案，再验证 0 dB 可以独立保存。
- [ ] 马达测试与物理按键读取，且与北通智控互斥。
- [ ] KP70C 配置档位：退出北通智控并停止会话，在「环境与设置」读取当前 500/1000Hz；从 1000Hz 切到 500Hz 后重连手柄，设备卡片以份/秒展示 Windows HID 收包率，不简单除以 2 或断言无线真实频率，且其他配置未被改写。本轮仅记录为待验证，不执行真机写入。
- [ ] 预设新增、重命名、删除、导入、导出与多窗口版本冲突。
- [ ] DualSense：驱动就绪、桥接启动、停止后实体手柄恢复；恢复未确认时保持锁。
- [ ] DualSense 自动路由：5190/5191 按键与握把、515F/5160 力反馈、5145/5146 仅握把、5173/5174 六通道回归；逐台记录固件与连接方式。未获真机授权前仅记录为待验证，不勾选。
- [ ] 浏览器控制台无未捕获异常，主要页面在 1440px 与较小窗口可用。

自动化测试不能替代真实手柄、驱动与游戏兼容性验收。未执行的手工项应在 PR 或发布说明中明确写出。

本地候选、CI 硬门禁与必须另做的真机检查见 [历史需求验收契约](acceptance-contract.md)。
