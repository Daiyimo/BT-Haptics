---
name: BT-Haptics WebUI
description: BT-Haptics 社区版本地控制台，红白产品语言参考官网与游戏厅，但使用独立社区品牌标识。
colors:
  red: "#ce3d3e"
  red-dark: "#ae2f3e"
  red-bright: "#e6002d"
  red-soft: "rgba(206, 61, 62, .1)"
  red-softer: "rgba(206, 61, 62, .045)"
  red-ink: "#b52f35"
  red-shadow: "rgba(120, 20, 20, .12)"
  ink: "#1b1b1b"
  body: "#55575c"
  muted: "#666975"
  faint: "#737682"
  line: "#e7e8ec"
  line-strong: "#d4d6dc"
  bg: "#f5f6f8"
  panel: "#ffffff"
  panel-2: "#fafafa"
  panel-3: "#f0f1f4"
  green: "#1f9d68"
  green-ink: "#147a50"
  green-bright: "#8ff0bf"
  green-bright-soft: "rgba(143, 240, 191, .14)"
  amber: "#b77900"
  amber-ink: "#8a5a00"
  danger: "#c53b46"
  danger-bright: "#ffd0d4"
  placeholder: "#d8d3d3"
  product-shadow: "rgba(60, 35, 35, .12)"
  community-mark-shadow: "rgba(80, 10, 10, .16)"
typography:
  display:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "32px"
    fontWeight: 800
    lineHeight: 1.18
  display-mobile:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "26px"
    fontWeight: 800
    lineHeight: 1.18
  compact:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "13px"
    fontWeight: 600
    lineHeight: 1.4
  headline:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "15px"
    fontWeight: 750
    lineHeight: 1.4
  title:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "14px"
    fontWeight: 700
    lineHeight: 1.4
  body:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.55
  label:
    fontFamily: "Microsoft YaHei, Source Han Sans CN, PingFang SC, Segoe UI, sans-serif"
    fontSize: "12px"
    fontWeight: 650
    lineHeight: 1.4
  mono:
    fontFamily: "Cascadia Code, Consolas, monospace"
    fontSize: "11px"
    fontWeight: 400
    lineHeight: 1.4
rounded:
  xs: "4px"
  sm: "6px"
  md: "10px"
  lg: "16px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  xxl: "32px"
components:
  button-primary:
    backgroundColor: "{colors.red}"
    textColor: "{colors.panel}"
    rounded: "{rounded.pill}"
    padding: "0 18px"
    height: "40px"
  button-secondary:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.body}"
    rounded: "{rounded.pill}"
    padding: "0 18px"
    height: "40px"
  panel:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
    padding: "20px"
  input:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink}"
    rounded: "{rounded.sm}"
    height: "38px"
---

# Design System: BT-Haptics WebUI

## Overview

**Creative North Star: "Community Product Console"**

界面的红白产品语言参考北通官网与北通游戏厅：红色作为唯一强调，白与浅灰构成产品化工作区，粗黑中文标题和真实手柄大图建立设备识别。项目品牌使用独立的 BT-Haptics Community 标识，不使用北通官方 Logo、标语或官方隶属暗示。本地控制台保留工具所需的密度和状态反馈，不照搬营销页结构。

核心特征是顶部红色品牌栏、独立社区标识、白色设备侧栏、产品 hero、圆角参数面板和红色胶囊主操作。所有视觉都围绕“当前手柄、当前状态、当前参数”展开。

**Key Characteristics:**

- 社区红与白/浅灰产品化配色。
- 真实手柄产品图和设备型号识别。
- Microsoft YaHei / 思源黑体中文界面。
- 红色胶囊主按钮与轻量圆角面板。
- 明确、诚实、可操作的运行状态。

## Colors

 palette is a light product system with community red as the only brand accent.

### Primary

- **Community Red** (`{colors.red}`): 顶部品牌栏、主按钮、当前选中、开关和关键数值。
- **Community Red Dark** (`{colors.red-dark}`): 主按钮悬停。
- **Signal Red** (`{colors.red-bright}`): 高优先级状态强调。
- **Community Red Soft** (`{colors.red-soft}`): 当前设备、导航选中和轻量强调。

### Neutral

- **Canvas** (`{colors.bg}`): 主工作区浅灰底。
- **Surface** (`{colors.panel}`): 侧栏、面板和输入框白色底。
- **Subtle Surface** (`{colors.panel-2}`): 设备行、设置块和预设行。
- **Hairline** (`{colors.line}`): 默认边框和分隔线。
- **Strong Hairline** (`{colors.line-strong}`): 输入框和需要强调的边界。
- **Ink** (`{colors.ink}`): 标题和关键内容。
- **Body** (`{colors.body}`): 控件标签和正文。
- **Muted** (`{colors.muted}`): 次级说明和元信息。

### Semantic

- **Success** (`{colors.green}`): 服务运行、驱动就绪、设备可写。
- **Warning** (`{colors.amber}`): 等待绑定、重连、未保存和缺失驱动。
- **Danger** (`{colors.danger}`): 停止、异常和破坏性操作。

**The Community Red Rule.** 红色只用于社区品牌、主操作、当前状态和焦点；不大面积铺设渐变或霓虹。

## Typography

**Display Font:** Microsoft YaHei / Source Han Sans CN / PingFang SC / Segoe UI  
**Body Font:** Microsoft YaHei / Source Han Sans CN / PingFang SC / Segoe UI  
**Label/Mono Font:** Cascadia Code / Consolas

**Character:** 中文产品界面使用厚重、直接的无衬线字重，数字信息使用等宽字体保持稳定。

### Hierarchy

- **Display** (800, 32px, 1.18): 当前设备名称。
- **Headline** (750, 15px, 1.4): 面板标题和重要状态。
- **Title** (700, 14px, 1.4): 区块标题。
- **Body** (400, 14px, 1.55): 正文与主控件。
- **Label** (650, 12px, 1.4): 字段标签和导航。
- **Mono** (400, 11px, 1.4): PID、端口、数值和时间轴。

**The Product Type Rule.** 标题优先使用粗黑中文产品字重，不用装饰性展示字体或等宽字体伪装技术感。

## Layout

- 顶部 64px 社区红品牌栏，包含独立社区标识和本地服务状态。窄屏在品牌栏显示页面导航。
- 社区标识提炼鲲鹏 70 6D 的银白外壳、错位双摇杆、金色摇杆环和切面方向键。网页与 Windows 图标使用同一套图形。 [网页图标](src/BT-Haptics.Web/wwwroot/favicon.svg)
- 桌面为 250px 白色设备侧栏 + 自适应浅灰主区。
- 首屏为当前设备 hero：左侧型号、连接状态和启动操作，右侧真实产品大图。
- 实时波形与六通道电平位于 hero 下，参数面板按握把、扳机、肩键、音频处理分组。
- 900px 以下侧栏变为顶部区域；640px 以下 hero 和参数网格变为单列。
- 间距以 4/8/12/16/24/32px 为主。

## Elevation & Depth

使用轻量阴影和 tonal layering 表达产品卡片层级。面板默认只有极轻阴影，hero 略强；不使用玻璃模糊、重发光或硬偏移阴影。

**The Product Surface Rule.** 白色表面、浅灰画布和轻阴影构成层级，品牌红不承担装饰性深度。

## Shapes

- 面板圆角 10px，设备 hero 16px，控件 6px，主按钮和开关使用胶囊形。
- 边框默认 1px hairline，焦点使用 2px Community Red 外轮廓。
- 产品图保持原始透明背景，不强制裁切或加容器边框。

## Components

### Buttons

- **Shape:** 胶囊形，40px 高，水平内边距 18px。
- **Primary:** Community Red 背景、白字，用于启动、停止和唯一主操作。
- **Secondary:** 白底、body 文字、strong hairline 边框，用于保存、导入、导出和驱动操作。
- **Hover / Focus:** 主按钮转 red-dark；焦点显示 2px Community Red 外轮廓。

### Chips

- **Style:** 胶囊形、白底、hairline 边框。
- **State:** running 使用 success，waiting/starting 使用 warning，error 使用 danger。

### Cards / Containers

- **Corner Style:** 10px，hero 16px。
- **Background:** white。
- **Shadow Strategy:** 轻量产品阴影。
- **Border:** 1px hairline。
- **Internal Padding:** 20px。

### Inputs / Fields

- **Style:** 白底、strong hairline、6px 圆角。
- **Focus:** Community Red 外轮廓。
- **Disabled:** 降低不透明度并保留可读标签。

### Navigation

- 桌面端将三个页面入口集中在白色设备侧栏。切换入口同步更新当前页面指示与地址栏。
- 当前设备使用 red-soft 背景和红色边框。
- 窄屏下导航可横向滚动，不换行挤压。

### Signature Component

- **Device Hero:** 真实产品大图 + 当前型号 + 连接状态 + 启动操作，取代通用后台标题区。

## Do's and Don'ts

### Do:

- **Do** 使用社区红、白/浅灰和真实产品图建立品牌识别。
- **Do** 让当前设备、连接状态和主操作在首屏同时可见。
- **Do** 为保存、启停和驱动操作提供明确反馈。
- **Do** 保持功能文字 11px 下限和 AA 对比度。

### Don't:

- **Don't** 使用蓝色 SaaS 后台、玻璃模糊或装饰性霓虹。
- **Don't** 用假波形、假指标或通用仪表盘填充页面。
- **Don't** 把营销页的大段文案和轮播结构搬进本地控制台。
- **Don't** 用颜色作为唯一状态编码。
