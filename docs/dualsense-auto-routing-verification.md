# DualSense 自动路由离线验证记录（2026-12-28）

基板提交 `f9c1c53ead5398eb0822be3ecd6bb79660bdaa8f`，分支 `feature/ds-auto-layout`。本轮仅执行离线构建与自动化测试；未连接物理手柄、未启动游戏、未安装/修改驱动、未推送、未移动标签。以下“通过”均指离线自动化；“未执行”项需按 [测试指南](testing.md) 与 [兼容性范围](compatibility.md) 在获得授权后真机验收。

## 变更清单

- 共享能力模块 `engine/src/capability.rs`：50 个鲲鹏 PID 的 S6/F4/R4/G4 策略、布局/报告索引/操作码/扳机类型/体感/隔离派生、四位 PID 与 HID 路径边界校验；由 engine、padlink、desktop 以 `#[path]` 复用。新增 `tests/fixtures/dualsense-auto-routing.matrix.json` 作为独立测试预期，生产代码不读取。
- 桌面：`dsBridge` DTO 与原因码、发现/冲突/输入/控制口判定、`sessionAttached` 与 demo 数据；`triggerVibration` 配置兼容；统一有效参数函数 `ds_route`；控制映射有效增益/所有权/体感；热保存所有权预检；HTTP 启动事务统一校验与隔离拒绝。
- padlink：目标策略/路径/隔离前置校验（保持父进程与租约检查顺序）；Motion 可选且仅 S6；首个 neutral 与后续帧统一有效游戏扳机条件；R4 P1 旧式脉冲起点检查与强制脉冲保护；B2 布局不变。
- engine：策略裁剪与最终报文校验；R4 P1 脉冲幅值转换与预算计时语义；R4/G4 合包 16 ms 限速、释放优先、32 ms 重试、握把短峰、连续上限；记录型 HID sink 与模拟时钟测试；诊断限频摘要（`BT_HAPTICS_DIAGNOSTICS=1`）。
- WebUI：无 DOM 判定模块 `ds-bridge.js`；S6/F4/R4/G4 可见控件与三套扳机文案互斥；四通道隐藏肩部/体感入口；隔离禁用原因与显式关闭；迟到异步结果保护；E2E 夹具补齐 `dsBridge`。
- 文档：`docs/compatibility.md`、`docs/testing.md`、`docs/open-bridge.md` 与本记录。

## 离线命令与结果

| 命令 | 结果 |
|---|---|
| `./tools/build-engine.ps1` | 通过（release 构建，路径脱敏检查通过） |
| `cargo fmt --manifest-path engine/Cargo.toml --all -- --check` | 通过 |
| `cargo clippy --locked --manifest-path engine/Cargo.toml --all-targets -- -D warnings` | 通过 |
| `cargo test --locked --manifest-path engine/Cargo.toml` | 通过（127 项） |
| `cargo test --locked --manifest-path padlink/Cargo.toml` | 通过（52 单元 + 5 worker 集成） |
| `cargo test --locked --manifest-path desktop/Cargo.toml --features full` | 通过（121 项，1 项 live 枚举忽略） |
| `node --test "tests/web/*.test.mjs"` | 通过（52 项） |
| `python tests/test_source_pack.py` | 通过 |
| `git diff --check` | 通过 |

## 用例编号状态

| 编号 | 状态 | 离线证据 / 说明 |
|---|---|---|
| CAP-01 | 通过 | `capability.rs` 遍历全部 u16 PID 对照 JSON；engine/padlink/desktop 三处独立消费；`--device-layouts` 与目录旧分类一致 |
| CAP-02 | 通过 | DTO 策略矩阵：5190/5191=R4，515F/5160=F4，5173/5174=S6，5145/5146=G4，5125 KP20A=G4 |
| CAP-03 | 通过 | 20DD/PG01A/未知 PID/错误 Usage/输出长度 63/只读/仅标准接口均不建立 DS；控制集合错误不静默回退 |
| CAP-04 | 通过 | 小写 PID、路径去重与边界、两只同 PID 歧义、不同 PID 并存、容器冲突、0/2 XInput 计数与零写入准入 |
| API-01 | 通过（离线） | 启动请求拒绝未知字段/伪造能力，服务端重扫精确匹配；令牌/Origin/ETag/sessionId 既有测试保持 |
| API-02 | 部分离线 | 现有并发操作锁与互斥测试保持；拔插与 USB/IP 不可用真机路径未执行 |
| API-03 | 通过（离线） | 四通道隔离请求、强制隔离与 padlink 直接指定隔离均返回 `isolation_unsupported`；拒绝发生在 Guard/HidHide/USB 重枚举/虚拟设备前 |
| CFG-01 | 通过 | 旧配置缺 `triggerVibration` 默认 false 且不重写磁盘；类型校验、备份恢复；R4 忽略旧 `triggerEffects=true`；四通道肩部有效零且保存偏好不清零 |
| CFG-02 | 通过 | 热保存所有权切换用启动时音频快照预检；无有效音频或快照缺失拒绝且不改磁盘/ETag/有效值；保存成功才发布 |
| IN-01 | 部分离线 | 循环条件已解耦 Motion：非 S6 不创建 Motion 且继续读写/映射/提交/输出；1000 帧真进程级模拟未单独执行 |
| IN-02 | 通过 | 现有输入映射黄金向量（Start/Back/ABXY/LB/RB/LT/RT/触摸/摇杆 4999/5000/5001）保持 |
| OUT-01 | 通过 | 12 组 JSON 向量逐字节比对；每个 PID 注入最大槽值经记录型 HID sink 核对允许集外为 0；R4 P0 与 G4 后两位为 0 |
| OUT-02 | 通过 | 119 ms 合法 / 120 ms 与未来 tick 失败；非法 mode/force/param/激活组合拒绝；合法但策略外请求裁零 |
| OUT-03 | 通过 | R4 P1 左右侧/释放/分区外/无分区起点/模式 1、3/349–350 ms 过期与强制脉冲保护；音频振幅不再转换 |
| MIX-01 | 通过 | 游戏握把 [30,40] + 音频 [60,10] 得 [60,40]；来源切换无遗留；120 ms 音频过期恢复游戏握把 |
| MIX-02 | 通过 | R4 10 秒跨来源/变频/交替/耗尽模拟，各侧滚动 1 秒不超过 650 ms，阻断后同次连续请求不恢复；4 ms 步进保护保持 |
| SCH-01 | 通过 | 第 6.2 节时间线：t=4 释放优先 [30,40,0,0]，t=16 正常更新，t=36 用当前值重试；重按取消旧重试；退出全零且无 56/76/35 |
| ERR-01 | 部分离线 | ACK 999/1000 ms、锁超时、HID 写超时、音频生产者失败不阻塞 DS 等既有测试保持；父进程/租约既有 worker 测试通过 |
| UI-01 | 部分离线 | Node 判定测试覆盖策略切换/断开/占位/驱动刷新/旧隔离偏好/缺 DTO 阻断；真实浏览器 E2E 夹具已补齐，未在本机执行 Playwright |
| UI-02 | 部分离线 | 公共构建禁用、demo 不发真实会话、无 DOM 判定与模块循环测试通过；已用内置浏览器对模拟 R4 数据检查专业配置面板（仅握把两列、隔离开关禁用原因、无 JS 异常），未做完整 390/1024/1440 矩阵截图 |
| REG-01 | 通过 | S6 报文与基板预期一致；独立音频、split 所有权、马达测试、设备监控、保活与源码打包测试保持 |

## 代表性报文（64 字节，右侧补零）

- S6 5174：`02 76 01 04 0A` / `02 76 01 05 14` / `02 16 1E 28 00 00` / `02 56 00 02 00 28 28 0C` / `02 56 01 00`
- F4 515F：`02 16 1E 28 00 00` / `02 56 00 02 00 28 28 0C` / `02 56 01 00`
- R4 5191 P0：`02 16 1E 28 00 00`（注入游戏占用位与 level=255 仍不输出扳机）
- R4 5190 音频：`02 16 3C 28 0C 18`
- R4 5191 P1 测试分支：`02 16 3C 28 30 00`（force=40、level=255、raw=128 → 48）
- G4 5145：`02 16 3C 28 00 00`

## 已知局限与待授权真机矩阵

- 所有 F4/R4/G4 型号及 20EB 四字段报文仅完成离线协议与模型验证；未做同 PID 真机端到端、游戏 DS 回传或逐通道手感确认。
- R4 P1 不开放任何 PID，`pulseEmulation=false`；需要按型号完成真机行程、退振与固件核对后再单独开放。
- 四通道隔离、USB 重枚举、体感（S6 回归）、具体游戏内菜单/双输入优先级、长时间稳定性与驱动安装/卸载未执行。
- 若真机出现 1/96 满幅、左右颠倒、松开不释放或需额外配置，按 Spec 立即禁用对应 PID 的 DS 扳机输出并降为 G4。

## 审核问题修复（2026-12-28）

| 编号 | 修复 | 回归验证 |
|---|---|---|
| R1 | `discovery` 区分 `Missing`/`Ambiguous`：唯一可写控制接口 + 唯一实时 XInput 且无容器冲突时允许缺少可选标准 HID 输入集合；监控路径缺失单独降级，不再误报 `input_unavailable` | 5191/5174 有/无标准 HID 集合、容器冲突、0/2 XInput 均走到宿主 `ds_device_error` 检查 |
| R2 | R4/G4 合包仅在**同侧非零实际成功写出**后清除旧停振重试；未写出的限速短请求不再吞掉 32 ms 重试，重试用当前合包且不覆盖另一侧 | 左右对称时间线 `[48,0,0]`、另一侧保持非零、退出全零边界 |
| R3 | 启动音频映射按静态硬件能力写入可用扳机槽；有效所有权只用于预检与动态屏蔽，引擎在 DSP 前按游戏占用屏蔽/恢复，G4 永久屏蔽 | S6/F4 的 rhythm/adaptive 启动映射 `TRIGGER=1`，热保存交还控制后偏移 20 归零且音频槽可恢复；引擎双向交接不重放旧样本 |
| R4 | R4 未开放 P1 时使用独立“可叠加音频扳机振动，当前未开放游戏扳机模拟”提示；G4 才提示仅握把且音频扳机不输出；F4 力反馈提示移除体感文字 | Node 文案一致性断言（R4 开/关、G4、F4） |
| R5 | 定义受控诊断字段 `BRIDGE_POLICY/EFFECTIVE/REJECT/ENGINE/DIAG/FAIL/EXIT`；padlink 在运行和退出阶段转发，引擎错误仅输出受控错误码；desktop 解析并保留首错、最近错误与退出摘要，默认关闭 | 模拟子进程行测试正常/失败/退出、路径脱敏与默认关闭；padlink 受控行过滤测试；引擎错误码映射测试 |
| R5-A | 诊断启用时，停止中、停止后及异常结束的终态快照继续通过 `session.status()`/`session.diagnostics()` 与导出端点可读；保留 `runId` 与 bridge 首错/退出摘要；新会话启动（含启动失败）清空旧结果，默认关闭仍返回 null；WebUI 终态仍显示导出入口 | 真实走 `stop` + 注入 `BRIDGE_EXIT`/`BTH_LOOPBACK_CLOSED` + `finish(true)`、注入 `BRIDGE_FAIL` + `finish(false)`、启动失败清空旧结果、默认关闭，以及 WebUI 面板可见性测试 |
| R5-B | `padlink --test-output` 的样本读取在固定总超时内跳过并转发受控诊断元数据，真实错误、未知输出和样本不符仍失败 | release engine + debug padlink 在 `BT_HAPTICS_DIAGNOSTICS=0` 与 `=1` 下均退出码 0 并输出 PASS |
