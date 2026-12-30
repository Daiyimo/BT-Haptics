# 架构说明

## 分层

```text
浏览器 WebUI（原生 HTML/CSS/JS，打包到 Rust 可执行文件）
        ↓ 本机 HTTP JSON API（仅 127.0.0.1）
desktop（启动、托盘、路由、请求边界）
        ↓
desktop/src 下的功能模块（设备扫描、配置、会话、桥接环境检测）
        ↓ 内存映射 + 事件/互斥体
Rust worker（WASAPI 音频采集、DSP、HID/XInput 输出）
```

### Web 层

`desktop/src/main.rs`、`tray.rs` 和 `http.rs` 负责单实例启动、托盘、端口解析和本地 API。Axum 从内嵌字节读取静态资源，不依赖外部 Web 服务器。所有请求都校验 Host，携带 Origin 时也校验其来源。修改请求还需 `Content-Type: application/json` 和 `X-BT-Haptics-Request: 1`。只有 `/api/health` 免除 API 令牌校验，健康检查使用 GET 或 HEAD。其他 API 需提供本次启动生成的 `X-BT-Haptics-Token`；启动器把令牌写入配置目录的 `api-token.txt`，并通过页面 URL 片段交给前端。手柄配置、预设替换与导入、DualSense 配置和应用选项写入使用 `If-Match` / ETag 防止多窗口静默覆盖。

前端 `wwwroot/app.js` 是入口，模块划分为：

- `state.js`：共享状态与演示数据
- `api.js`：带访问令牌、超时与取消信号的请求、预设文件下载、ETag 与错误提示
- `token.js`：从启动 URL 片段捕获访问令牌，写入 `sessionStorage` 并清理地址栏
- `routing.js`：hash 路由
- `workspace.js`：权威物理设备清单、选择状态机（含断线展示快照与草稿）、音频源、会话状态与页面刷新
- `hardware-capabilities.js`：设备能力 DTO v1 的归一化、一致性校验与旧版回退；导出 `capabilityControls` 和 `audioRoute`，WebUI 用它决定可用位置、触发类型、共享报告所有权、预览与马达通道，未验证 DTO 只安全降级为双握把
- `gamepad-model.js`：首页、侧栏与原生测试共享的型号/图形选择、无目标 706D 未连接预览、未知/未绑定浏览器输入中性观察、APEX 5 基线布局与可选本地 sidecar 独立几何、显式浏览器观察的非绑定显示边界与只读物理绑定判定
- `profile.js`：参数表单与配置持久化
- `presets.js`：预设管理
- `dualsense.js`：桥接状态与播放格式检查
- `ui.js`、`channels.js`、`audio-controls.js` 和 `session-view.js` 处理通道选择、表单、模式和会话显示
- `events.js`：事件绑定、马达测试与会话启停

游戏方案、扳机、六通道预览和手柄监测都由 ES 模块显式导入。页面只有 app.js 一个入口。模块图测试从入口遍历依赖并检查环路。设备、会话和路由更新仍通过 bth:* 事件通知手柄监测页。

应用设置和设备配置覆盖写入时使用原子替换并保留上一版 .bak。损坏的 JSON 会保留为 .corrupt，优先恢复上一版，没有备份时才载入默认值。锁定或访问失败时拒绝覆盖。最近的提示随 /api/status 返回，持久记录见 configuration.log。

### 设备和会话

- `hardware/` 枚举 HID 接口，匹配 XInput，监测输入和驱动状态。HTTP 响应会移除设备路径。`mapped_input.rs` 只对严格验证的 APEX 5 IG_00..IG_0F 同组实体提供按需、单飞、可取消的只读固件映射输入；实际 `interfaceGroup` 与精确有线/无线 bus 进入证据和缓存身份，`discovery.rs` 的 Configuration Manager 图负责 present/started、直接父链、Container 与到达代际。
- `hardware/capabilities.rs` 从精确型号身份、共享能力表和当次枚举证据生成 `hardwareCapabilities` v1；`config/profile.rs` 的 `Device` 从精确 `20BC:PID` 与实际内部 HID 路径解析同一策略，不信任外部品牌字符串或跨厂商 PID。DTO 与旧顶层字段并存，不单独授权硬件写入。
- `http.rs` 在同一把锁内验证配置版本并提交。设备启动前重新扫描，避免把旧选择用于不同的手柄。
- `config/` 负责旧格式解析、预设合并、原子替换及备份。它与引擎共用 `engine/src/settings.rs` 中的偏移量；工厂默认、归一化、线协议、启动守卫和 `audio_flags` 均按策略能力过滤。`channels[6]` 与 `triggers` 左右旧值保留，但 G4/F4/R4 不支持的顶层开关和 wire 字不会生效。未知型号或跨厂商路径保守回退，不发送原生写入。
- `session.rs` 通过命名内存映射和事件与引擎通信。监视线程独立处理心跳、状态和输出，确认进程退出后释放设备。停止超时会终止子进程并在界面显示错误。
- `padlink/` 管理 DualSense 输入、反馈和独立隔离守护进程。仅在明确启用隔离时才使用 HidHide。恢复未确认时保留恢复记录，下次启动时重试。

### Rust 层

- `win.rs`：连续握把音频 worker、重连与状态行协议。
- `win/native.rs`：所有普通 native 路径（`route_audio`、`drive_modes`、clear/silence/finish/release、CLI 马达测试）都经过真实 policy 报告索引与字节掩码；G4 的 `0x16` 字节 4/5 永远为零，F4 不写肩键。S6/F4 初次进入分区、移交后的重复更新/停止/重连不写 `0x16`；只有应用曾实际激活握把、在仍持有旧归属时交接，才做一次有限清零并确认写入，失败保留旧归属与清理责任。R4 游戏占用握把时释放共享报告。CLI 在打开 handle 前验证 typed 身份和通道。
- `win/rhythm_worker.rs`：六通道节奏/自适应 worker，5 ms 等待，30 ms 状态上报。混合时两套算法复用同一份采集与人声处理结果，按通道做加权平均。节奏脉冲的时长限制只作用于节奏分量，低频阻力按自适应占比缩放。
- `adaptive.rs`、`rhythm.rs`、`dsp.rs`：无状态或有限状态的实时 DSP。
- `protocol.rs`：与桌面程序共享的内存映射设置布局。`SOUND_FLAGS` 的位 13 启用混合，位 16 至 22 保存自适应占比（0 至 100），旧配置默认关闭。
- `win/audio`：WASAPI 渲染格式枚举、进程环回与 PCM 探测。
- `win/ipc.rs`：只读映射、停止事件、父进程退出与有界等待。

## 关键不变量

1. worker 只读设置映射，不持有写权限；停止与父进程退出优先于音频事件。
2. 配置写入检查版本标签，播放增益独立检查当前会话的播放版本。会话启动前重新扫描并校验设备 ID。
3. 静音、暂停、停止与桥接恢复都必须最终释放触觉输出；DualSense 恢复未确认时保留会话锁。
4. 实时路径不读写文件、不等待网络，错误通过状态行交给桌面程序处理。
5. 能力策略是唯一真值：S6=肩 0/1、握把 2/3、力扳机 4/5；F4=握把+力扳机（无肩）；R4=握把+扳机振动共用 `0x16`，无真实机械阻力，且共享扳机仅在明确启用音频握把时可用；G4=仅握把（名义四通道、实际两位置）。所有非 pure 启动必须至少有一个真实有效的已启用音频位置；保存/热更新可关闭全部输出。Pulse 仿真 allowlist 仍为空，DualSense 路由按 typed 身份校验。
6. 显式马达测试是用户单独发起的诊断动作，不继承音频会话的 `0x16` 所有权；WebUI 在 R4 游戏占用握把时禁用扳机测试，但握把测试仍需用户先停止会话并明确发起。

## 已知边界

- 支持设备与能力取决于型号、PID 和连接方式，见 `compatibility.md`。
- 游戏方案是音频调校，不代表游戏原生触觉协议适配。
- 旧 Native 组件不参与构建。随包许可见 `THIRD_PARTY_NOTICES.md`。
