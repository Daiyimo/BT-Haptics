# 测试指南

## 自动化测试

### .NET

```powershell
dotnet test BT-Haptics.sln -c Release
```

- `tests/BT-Haptics.Core.Tests`：配置规范化、频段曲线、配置读写、预设导入/冲突、DualSense 默认值与播放增益。
- `tests/BT-Haptics.Web.Tests`：API 错误映射、Host/Origin 与修改请求边界。

Core 测试会触发 Rust release 引擎构建，因此首次运行需要 Rust 与 C++ 构建工具。

### Rust

```powershell
cd engine
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

覆盖设置布局解码、曲线点校验、播放增益代际、静音门、DSP 释放与自适应路由，以及 rhythm 输出、Timing 分位数、writable ack 偏移、HID 64 字节边界与 bridge decode 的 trigger 边界、快速换侧和 XInput 退振重试。

### 前端

```powershell
node --test "tests/web/*.test.mjs"
```

覆盖请求标记/错误、桥接就绪判断、配置深拷贝、通道分组与预设命名/锁定。Node 测试只运行纯逻辑，不启动浏览器。

### 桥接输出

```powershell
./tools/test-bridge-output.ps1 -Preview src/KunpengBridge.Preview/bin/Release/net8.0/KunpengBridge.Preview.exe -Engine engine/target/release/bt-haptics-engine.exe
```

运行 `--test-output` 的 ack/挂起/终止自测，并解析 `--bench-feedback` 的 request-id 回显分位数。输出为软件 dry-run，不是真机 HID 延迟。

### 真实浏览器 E2E

```powershell
python -m pip install playwright==1.60.0
python -m playwright install chromium --only-shell
python tests/e2e/webui_e2e.py --public-only --candidate artifacts/public-1.3.0-rc.4/player --out artifacts/e2e-public
python tests/e2e/webui_e2e.py --candidate artifacts/bridge-web-lab-local --out artifacts/e2e-bridge
```

需要 Python Playwright 和 Chromium。可用环境变量 `BT_CHROME` 指定本机浏览器可执行文件。断开手柄后运行，脚本检查无设备页面、启动模式冲突和软件回环启停。模拟 706D 的用例拦截设备接口和写请求，验证接口占用提示、连续模式切换、扳机参数跟随和预览环境状态。

## CI

`.github/workflows/ci.yml` 在 Windows runner 上依次执行 Rust 格式/lint/测试、.NET 测试、前端测试、解决方案构建、发布包校验和解压后的普通版 Chromium 测试。完整桥接浏览器用例另在具有已核验 libVIIPER 的本地运行。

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
- [ ] 预设新增、重命名、删除、导入、导出与多窗口版本冲突。
- [ ] DualSense：驱动就绪、桥接启动、停止后实体手柄恢复；恢复未确认时保持锁。
- [ ] 浏览器控制台无未捕获异常，主要页面在 1440px 与较小窗口可用。

自动化测试不能替代真实手柄、驱动与游戏兼容性验收。未执行的手工项应在 PR 或发布说明中明确写出。
