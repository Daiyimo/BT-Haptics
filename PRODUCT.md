# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

delegated: 沿用现有 C#/.NET 8 与 Rust 引擎，WebUI 使用内嵌 HTML/CSS/JS，由 Windows EXE 启动本地回环服务。

## Users

Windows 北通鲲鹏/盘古手柄用户，在游戏前后调整音频触觉、扳机、握把、DualSense 兼容与预设。

## Product Purpose

双击 EXE 后自动启动本地配置服务并打开浏览器，提供接近 Fusion-XHaptics Release 的即开即用控制台，同时复用现有设备协议、配置文件和引擎。

## Positioning

无需手动启动脚本或开发环境；桌面 EXE 只负责本地服务、浏览器入口和托盘生命周期，配置与实时状态在 WebUI 中完成。

## Operating Context

- 用户解压到可写目录后双击 `BT-Haptics.exe`。
- 默认监听 `127.0.0.1:18821`，只开放本机回环地址。
- 托盘可重新打开页面或退出服务；关闭浏览器不停止触觉会话。
- 设置与日志继续存放在 `%LOCALAPPDATA%\BT-Haptics`。

## Capabilities and Constraints

- 设备扫描、型号识别、六通道调节、预设导入导出、DualSense、驱动管理与音频会话沿用现有实现。
- 保留旧版 `<PID>.json`、`<PID>.presets.json`、`<PID>.dualsense.json` 数据兼容。
- 不发布 WPF 桌面程序；旧 WPF 源码仅作为迁移参考，不在解决方案中构建。
- 当前没有实体手柄在线验收环境，硬件输出仍需真机验证。

## Brand Commitments

- 视觉语言参考北通官网 `https://www.betop-cn.com` 与本地北通游戏厅 `E:\betopgame\gGnlhoaw`：白/浅灰底、红色强调、粗黑中文标题、产品大图、圆角卡片和红色 CTA。
- 项目品牌标识必须是独立的 BT-Haptics Community，不使用北通官方 Logo、标语或暗示官方隶属关系。
- 北通、鲲鹏、盘古等名称仅用于兼容设备说明；产品图片仅用于型号识别，权利归原权利方。
- 保留本地工具的信息密度和真实状态，不照搬营销页结构，不使用通用蓝紫后台模板。

## Evidence on Hand

- 现有 WPF 业务实现与 Rust/原生引擎协议。
- `BT-Haptics-reference/Fusion-XHaptics-v3.2-Release-Windows-x64-20261123-all-formal` 的启动模型与 Release WebUI 样式。
- 现有设备、配置、音频和 DualSense 验证记录见 `docs/reverse-engineering.md`。

## Product Principles

1. 打开即用：EXE 启动后直接进入可操作页面。
2. 状态诚实：未连接、等待绑定、驱动缺失和运行错误必须明确区分。
3. 本机优先：服务只监听回环地址，配置留在本机。
4. 兼容优先：沿用既有协议、文件格式与引擎，不重写真实设备链路。
