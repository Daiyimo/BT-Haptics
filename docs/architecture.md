# 架构说明

## 分层

```text
浏览器 WebUI（原生 HTML/CSS/JS，嵌入 .NET 程序集）
        ↓ 本机 HTTP JSON API（仅 127.0.0.1）
BT-Haptics.Web（启动、托盘、路由、请求边界）
        ↓
BT-Haptics.Core（设备扫描、配置、会话、驱动管理）
        ↓ 内存映射 + 事件/互斥体
Rust worker（WASAPI 音频采集、DSP、HID/XInput 输出）
```

### Web 层

`src/BT-Haptics.Web` 负责单实例启动、托盘、端口解析和本地 API。静态资源从程序集读取，不依赖外部 Web 服务器。API 对 Host、Origin、修改方法、Content-Type 和自定义请求标记做校验；配置写入使用 `If-Match` / ETag 防止多窗口静默覆盖。

前端 `wwwroot/app.js` 是入口，模块划分为：

- `state.js`：共享状态与演示数据
- `api.js`：请求、ETag 与错误提示
- `routing.js`：hash 路由
- `workspace.js`：设备、音频源、会话状态与页面刷新
- `profile.js`：参数表单与配置持久化
- `presets.js`：预设管理
- `dualsense.js`：桥接状态与播放格式检查
- `drivers.js`：驱动管理
- `events.js`：事件绑定、马达测试与会话启停

`game-*.js`、`trigger-tuning.js`、`six-channel-preview.js` 等经典脚本仍通过 `bth:*` 自定义事件与入口暴露的兼容函数协作。新增跨模块行为优先使用模块导入，避免增加全局变量。

### Core 层

- `StudioService` 组合扫描、配置、会话、驱动与输入监控。
- `HapticSession` 通过 `SemaphoreSlim` 串行化启动/停止，通过内存映射共享设置；停止会等待 worker 退出，超时后强制终止并清理。
- `ProfileStore` 负责配置规范化、原子写入、预设导入与 ETag。
- `DriverManager` 负责 HidHide/USB-IP 状态、互斥与提权安装/卸载。

### Rust 层

- `win.rs`：兼容音频 worker、重连与状态行协议。
- `win/rhythm_worker.rs`：六通道节奏/自适应 worker，5 ms 等待，30 ms 状态上报。
- `adaptive.rs`、`rhythm.rs`、`dsp.rs`：无状态或有限状态的实时 DSP。
- `protocol.rs`：与 C# 共享的内存映射设置布局。
- `win/audio`：WASAPI 渲染格式枚举、进程环回与 PCM 探测。
- `win/ipc.rs`：只读映射、停止事件、父进程退出与有界等待。

## 关键不变量

1. worker 只读设置映射，不持有写权限；停止与父进程退出优先于音频事件。
2. 配置变更带版本标签；会话启动前重新扫描并校验设备 ID。
3. 静音、暂停、停止与桥接恢复都必须最终释放触觉输出；DualSense 恢复未确认时保留会话锁。
4. 实时路径不读写文件、不等待网络，错误通过状态行交给 Core 处理。

## 已知边界

- 支持设备与能力取决于型号、PID 和连接方式，见 `compatibility.md`。
- 游戏方案是音频调校，不代表游戏原生触觉协议适配。
- `Native` 下二进制组件保留各自许可，整体分发须同时满足 GPL-3.0，见 `THIRD_PARTY_NOTICES.md`。
