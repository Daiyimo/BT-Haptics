# 测试指南

## 自动化测试

### .NET

```powershell
dotnet test BT-Haptics.sln -c Release
```

- `tests/BT-Haptics.Core.Tests`：配置规范化、频段曲线、配置读写、预设导入/冲突、DualSense 默认值、播放增益，以及会话停止超时/释放路径的异常安全。
- `tests/BT-Haptics.Web.Tests`：API 错误映射、Host/Origin、修改请求与访问令牌边界、启动清理步骤，以及隔离守卫的有界退出与互斥释放。

Core 测试会将内嵌 Rust 引擎的 `--device-layouts` 输出与 C# 原生设备表逐项核对，包含 PID、通道和扳机类型。Core 测试会触发 Rust release 引擎构建，因此首次运行需要 Rust 与 C++ 构建工具。

### Windows 桌面启动

退出已有实例后，在仓库根目录运行以下测试。它们会用临时配置目录和新的 .NET 解包目录启动根目录的完整版 EXE，检查 Explorer 托盘注册、浏览器访问（默认浏览器或 Edge 重试）、图标和桥接文件，然后结束测试实例。浏览器会留下测试标签页，测试结束后可关闭。

```powershell
python tests/e2e/desktop_launcher.py
python tests/e2e/desktop_launcher.py --startup
```

在需要保留根目录原版时，可运行 `./tools/publish.ps1 -DesktopCandidate -OutputRoot "$PWD/artifacts/desktop-check"`。它只为当次完整版候选使用与根目录安装相同的同盘暂存和哈希校验，不替换根目录 EXE。优先在输出目录检查 Windows 本机区域，继承受限标记时才需要同盘可写的普通父目录。桌面测试还需确认 Python 和 .NET 测试宿主自身没有继承低完整性标记。可通过 `-Python` 指定系统 Python 的绝对路径。测试脚本退出时会停止临时服务，请关闭遗留测试标签页，实际使用时从启动器重新打开。

运行 `tests/e2e/webui_e2e.py` 时，如果电脑仍接着手柄，可在测试终端设置 `$env:BT_HAPTICS_E2E_DEMO = '1'`。这会让浏览器在演示场景使用空设备列表，报告中标记 `simulated_empty_scan`。模拟手柄场景会单独检查基础配置和专业配置共享运行模式、隔离开关与驱动检测、浏览器记忆、取消和接受双输入确认、两种会话的顶部停止按钮及移动端布局。启动与停止请求由测试拦截，不验证真机反馈。

手柄测试的原生图和 DS 兼容图随完整版页面一起加载。浏览器门禁模拟两种异常，包括页面载入后图片请求不可用和 PS5 图片主路径返回空内容，反复切换模式后检查 SVG 中手柄图片的实际解码像素。此检查只覆盖示意图，联网状态、测试数据与设备连接请分别确认。

若双击无反应，先运行 `icacls .\BT-Haptics.exe`。继承低完整性标签的程序可能在进入启动器之前就无法写入 .NET 解包目录，或无法与当前桌面交互。请将已核验的完整版放到普通用户目录。仓库父目录为普通目录时，也可用 PowerShell 7 执行 `./tools/publish.ps1 -InstallRoot` 后重测。不要更改整个仓库、系统临时目录或资源管理器的权限。

在有资源管理器和交互桌面的 Windows 会话中，可单独运行托盘测试。测试会短暂创建托盘图标，通过 Windows 查询图标注册和移除结果。

```powershell
$env:BT_HAPTICS_TEST_TRAY = '1'
try {
    dotnet test tests/BT-Haptics.Web.Tests -c Release --filter FullyQualifiedName~DesktopTrayTests
} finally {
    Remove-Item Env:BT_HAPTICS_TEST_TRAY
}
```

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

### 前端

```powershell
node --test "tests/web/*.test.mjs"
```

覆盖请求令牌/超时/取消与下载、ETag/错误、桥接就绪判断、配置深拷贝、通道分组与预设命名/锁定、未保存修改确认与扳机预设模式校验。Node 测试只运行纯逻辑，不启动浏览器。

### 桥接输出

```powershell
./tools/test-bridge-output.ps1 -Preview src/KunpengBridge.Preview/bin/Release/net10.0/KunpengBridge.Preview.exe -Engine engine/target/release/bt-haptics-engine.exe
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
