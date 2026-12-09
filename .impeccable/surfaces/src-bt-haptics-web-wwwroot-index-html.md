---
version: 1
slug: "src-bt-haptics-web-wwwroot-index-html"
primary_target: "src/BT-Haptics.Web/wwwroot/index.html"
related_targets: []
---

# BT-Haptics WebUI

Mode: Operate

Audience: Windows 北通手柄用户。Job: 在游戏前后快速确认设备状态、调整触觉参数并启停会话。Success: 双击 EXE 后无需脚本即可进入页面，状态与配置在数秒内可读可改。

Constraints: 只监听 127.0.0.1；视觉语言参考北通官网与本地北通游戏厅，但项目使用独立 BT-Haptics Community 标识，不使用北通官方商标；保留既有配置文件和设备协议；不提供调试工作台。

## Direction contract

THESIS: 以社区产品页的“产品优先 + 红色识别”承载本地控制台，拒绝通用深色 SaaS 后台。

OWN-WORLD: 社区红 #ce3d3e/#e6002d、白与浅灰分层、Microsoft YaHei/思源黑体、5–12px 圆角、红色胶囊主按钮、真实手柄产品大图；项目标识为 BT-Haptics Community。

STORY: 用户先看到当前手柄产品与连接状态，再进入实时触觉和分组参数；所有保存、启停、驱动状态都有明确反馈。

FIRST VIEWPORT: 顶部红色品牌栏；左侧白色设备轨；主区顶部当前设备标题、产品大图、状态与启动操作；其下实时波形和参数面板。

FORM: brief-pinned community identity with official-site/Game Center visual reference; seed: none (brief-pinned).

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
