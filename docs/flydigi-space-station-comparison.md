# 飞智空间站 5.1.0.12 对照：多来源触觉研发与验收边界

依据本机用户指定的合法安装资源静态核对、公开许可代码和 BT-Haptics 源码。**不运行官方客户端/第三方适配器，不复制私有预设、游戏数据或录音，不测试实体控制器/虚拟驱动**。已验证软件路径不等同真机效果。Astra 6.2 Ultra 独立审核，DSH 按模块实现并回归；仅本地中文提交，不推送。最终一次整体软件验收后再构建候选。

## 静态证据与架构对应

- `C:\Program Files\Flydigi Space Station\Configs\Controller\Trigger\adapterTriggerGames.json` 141321 字节，SHA256 `849A23F7EFA23233395347D0A6ED0B4566C3B658D86F18F14D19055388E47C35`，95唯一Id；80带Mod标记、23带PS5标记、36有Vibration标记、44标记需下载Mod、81非空Scenes。它是本机游戏/适配元数据，不能证明BT已支持95个游戏、完整私有适配包或授权分发；不复制其效果参数、图片、安装路径、账号/运行记录或下载链接。
- `C:\Program Files\Flydigi\xHapticsEngine` 的 launch/install-contract/VERSION、XAudioSplit 与 XDualSense broker/pad-host、Silero模型、Forza telemetry manifest及独立 profiles。实际 engine config/games 不含具体游戏适配文件；另一 Fusion-XHaptics 本地参考的37个游戏文件以audio 35/dualsense1/native1为默认类型，不与新版混同。
- 独立 `config/processing/audio/dsp_profiles` 中 grip HPSS、trigger HPSS、fusion native-first、auto_gain 与 voice_vad；结构分别具有谱创新、占用/平坦度/窄带、分域攻放、native mismatch/补充、历史分位/静音冻结、握把扳机各自VAD，以及硬件composer独立限幅/位移。空间站 default-audio-profile 的runtime包括独立触发攻放、hold、握把duck、融合释放。只吸收因果分层、优先路由与安全输出的工程思想，不复制私有参数；APEX5 幅值与机械阻力不能硬套6Pro VCM载波。

| 场景 | 官方结构启示 | 本项目独立实现与真实性 |
| --- | --- | --- |
| 全量音频深感 | 分层DSP/动态范围/低延迟 | 有线APEX5已有左右短脉冲和停止的历史用户实感；早期音乐曾反馈0dB揉成一团。独立层次DSP软件通过，但当前最新版有线连续音乐、手感和性能仍未真机验收。RC24另有无线接收器一次限时30秒实感通过，仅限该候选与指定音源。 |
| 纯净 | 游戏传统反馈直接控制 | 不启动应用马达worker，不写零抢占；仍取决于物理游戏兼容。 |
| 全感 | Native优先/补充分区与交接 | BT已知S6/F4分区协同，不等于同马达叠加；APEX5没有已证原生游戏/软件同执行器仲裁，不冒称全感。可在单一虚拟owner回传可验证后软件融合。 |
| 分轨精选/丰富 | 可独立的真实组/事件/采集端混音 | 仅支持明确授权provider真实PCM/组、稳定ID及父子排重，不把WASAPI整段/频带估算冒充真独立轨。无源时明确等待或经用户选择退到全量。 |
| 分轨原声 | 确认授权游戏触觉专用PCM | 仅真实后置触觉PCM或专用provider，不把普通音乐/音效组称原生触觉；后续实体/驱动证据另验。 |
| XDS | 虚拟DS标准输入和独立原生反馈 | 已有VIIPER ASB14虚拟软件桥、独立合成输入验证；真实raw/USBIP设备/游戏识别、机械映射未验，保持真实gate。 |
| UDP | 可文档化赛车遥测 | 原有FH5解析，FH6/FM独立官方格式和显式型号映射；软件合成验证，滑移推断并非游戏真实ABS位。 |
| 游戏库 | 目录、运行适配和预设解耦 | 本机目录只读可选元数据；分级 unknown/catalog-metadata/format-verified/software-replay/device-accepted。不能凭游戏名/Mod标志判真轨。 |

## 开放接口与后续软件阶段

ApexAudio 上游 MIT © 2026 gray-raven-star，固定 `fc6a7af89fc12e351514d465b4c392ee9bbdc022`：[协议 V1](https://github.com/gray-raven-star/ApexAudio/blob/fc6a7af89fc12e351514d465b4c392ee9bbdc022/docs/reference/adapter-protocol.md)、[架构](https://github.com/gray-raven-star/ApexAudio/blob/fc6a7af89fc12e351514d465b4c392ee9bbdc022/docs/development/architecture.md)、[许可](https://github.com/gray-raven-star/ApexAudio/blob/fc6a7af89fc12e351514d465b4c392ee9bbdc022/LICENSE)、[第三方边界](https://github.com/gray-raven-star/ApexAudio/blob/fc6a7af89fc12e351514d465b4c392ee9bbdc022/THIRD-PARTY.md)。可独立实现公开IPC消费；独立PCM、全量混音、realtimeMix必须分别宣告。用户手动选择已运行可信provider，不自动运行、下载或注入外部游戏程序；组语义由provider证明，不因名字猜测。QPC、身份/出生/epoch、单调序列、过期、父子包含去重、多组同tick对齐、断开零化和禁止旧脉冲重放均独立回归。

Forza官方 [FH6 Data Out](https://support.forza.net/hc/en-us/articles/51744149102611-Forza-Horizon-6-Data-Out-Documentation)、[Motorsport Data Out](https://support.forza.net/hc/en-us/articles/21742934024211-Forza-Motorsport-Data-Out-Documentation)。显式选择布局；FH5与FH6均324B，不按长度猜游戏。只使用公开 UDP 和本机端口，不与游戏进程内核/保护交互。

阶段计划：A 飞智专属双握层次与UI；B 现有许可 Sound/VAD/Harmonics/Gain 复用及原创因果频谱特征、角色与参数；C 真来源路由（系统、进程、专用rear PCM、公开遥测与授权外部provider IPC/ring）、优先/补充混合及明确回退；D DS/机械软件链、typed input/output intents、单owner raw恢复；E 元数据目录、清晰分级UI和全量软件验收。当前不得让用户反复拔插、启动真机探针或安装驱动；未证明协议/驱动/真实物理绑定即保留对应gate。

验收包含多带背景/短冲击/持续语音样/同相抵消与弱击漏检/车辆持续低频、左右独立、0/-6与极端增益、静音过期、P50/P95/P99与CPU/有界队列、身份/格式/多source/切源零间隔、跨session无重放、恶意组父子重复/循环/未知、跨品牌原测试、真实软件回环与完全隔离Web E2E。只在最终授权范围内构建候选，真实感受、机械独立性、原生游戏与真设备未测必须明确报告。
