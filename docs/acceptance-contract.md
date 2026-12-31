# 历史需求如何成为发布门禁

[可执行索引](../tests/acceptance-contract.json) 定义九组行为：三处设备图、输入与 M 键、通道/传输、每设备标称 0 dB、显式音源/分组、游戏识别、DS/扳机、开箱教程与图标、独立无线验证授权与边界。它引用**实际执行通过的测试名**。Rust 必须精确匹配 crate 对应的完整模块名；同名短测试不能顶替。删掉、跳过、改名而未同步合同都失败。不单靠总数、正则扫描产品源码、截图文件存在或测试进程返回 0。改名时应证明新断言同样严格。

## 运行与阻断

- Windows 源码回归：先运行 `./tools/build-engine.ps1`，再 `python -X utf8 -B tools/acceptance_contract.py source`。Rust engine / desktop / padlink 和 Node 全套按构建特性分别只运行一次并校验关键用例；普通 desktop default/full/lab 均须保留生产合同，独立 full+wireless-receiver-lab 与 lab-receiver-grip 校验各自的受控制验证边界。单元测试的数据只进临时夹，不等价于安装位置通过。门禁自测随 source 一次执行，亦可单独运行 `python -B tests/test_acceptance_contract.py`；PadLink 来源负测试必须有具名通过记录，跳过/删掉不算通过。
- 游戏识别独立页：`python -X utf8 tests/e2e/game_detection_static.py`。仅使用浏览器本地拦截及合成进程/ICO，不需要游戏、手柄或网络。三处设备图与有线/接收器回归使用同一套 UI 用例：`python tests/e2e/device_contract_static.py`；有获准本机图片可附加 `--local-photo local-art/apex5.png`，先测缺图再测原图，绝不把图片带入发布包。与 CI 一致使用 Python 3.12、Playwright 1.60.0 及对应 Chromium headless shell；可通过 `BT_CHROME` 指定已有浏览器路径。
- 单文件完整版：既有 PE 审计必须在成品中发现与源构建逐字节相同的 engine、PadLink、libVIIPER **各一次**；已知厂家 APEX5 原 PNG 的逐字节嵌入会被拒绝（不代表自动判定所有变体或素材授权，来源仍需审核）。RC17 为 12,041,728，RC18 为 12,082,176，RC19 为 12,104,192 字节；普通及独立日用候选共同上限 12 MiB（12,582,912 字节），仅独立实验版可单列解释超限。超预算必须明确解释，不靠删功能。完整发行还需 BUILD-INFO、SHA256SUMS 与当前干净提交对上。
- GitHub Actions 的 `verify` 在无设备 Windows runner 执行源码、游戏识别页、发行包真实 Chromium E2E 和验收用例对账；必须绑定该次实际 EXE 的 SHA-256，任一失败都不会进入现有 tag 草稿发布步骤。公共 runner 明确要求无本地 OEM 图，已安装空间站的用户可用 `--local-apex5-art` 明确要求正确原图；不传时只接受逐字节验证过的图或 404。通过 CI 不等于已在 GitHub 启用“禁止合并”：维护者可将 `verify` 设为分支保护的必需状态检查。
- 本地打包仍用 `tools/publish-local.ps1 -ViiperDll ... -Python ...`，先跑软件合同、游戏页与实物包审计，再在普通临时数据目录内访问本地启动页，并用空载荷确认普通版不存在准备、启动、取消这三个独立无线验证 API（404、会话仍停，绝不指定设备或源）。使用新的输出目录与干净签入版本；不覆盖旧的成功记录。默认不动根 EXE；只有主动传 `-InstallRoot` 才在同目录暂存并复验目标。不会去父目录寻找可绕过限制的位置，不改 ACL、完整性标签或系统安全区。
- 诊断已有根 EXE（无浏览器、保活关闭、无手柄接口）：`python tools/verify_local_launcher.py .\BT-Haptics.exe --same-as <已审计候选EXE> --startup`。Zone 0 与“字节相同”都不能排除 Low 文件标签造成的“拒绝访问 (os error 5)”。URLMON 路径映射非 0 本身只是警告；明确的 Zone.Identifier、低完整性或无法安全核实则停止，不自动解除。已运行的实例不会被停止或唤起。检查必须在**最终路径**和非 Low 临时数据上成功；不能拿特殊 Low 数据目录的启动成功当作普通用户可用。发现 Low 时停下报告具体文件，不自动修权限。

## 不可由绿色 CI 代签

| 真机记录 | 必须分开记载 |
|---|---|
| 设备/路由 | 型号、PID 消歧、固件、有线/无线、接收器休眠及断开；分别记录物理位置、直接可控输出、是否实测。 |
| 触觉/音源 | 北通与八爪鱼5各自 0 dB 音乐/进程/分轨；记录左右、高低频、持续与瞬态，不能仅凭数学上有动态就写“手感通过”。 |
| 游戏/DS | 具体游戏版本、音频或专用原生数据来源、独立轨道/模拟效果；游戏内灯光、机械扳机、退游戏清零要分别核实。目录命中、假数据、UI 可点击不算实测。 |
| 日常体验 | 不插设备、缺图时无假热点；首次教程、基础/高级、按键映射与烟测。触摸右摇杆启用体感只能是用户主动配置，不能擅自设成默认。 |

未验证的格子写“未验证/未开放”，不可冒充支持；飞智无线具名实验测试只使用模拟传输与自建互斥锁，覆盖独立 owner 在音频线程冻结950ms时的同 owner 单次清零、短忙严格时限、abandoned 永久拒绝与高频单槽 latest-only，不调用实体探针，也不能解锁生产无线写入。最终普通 engine 对短脉冲、持续无线、宿主 IPC fixture、只读进程捕获诊断以及新的无线日用指定进程五个独立入口均明确拒绝，之后还核对 EXE 内嵌的正是这份 engine；CI 与本地 publish 在完全不同 target 目录从当前源码编译独立实验 engine，并执行两个只进 fake 的 `--software-self-test` 自测及单个显式 `--ignored --exact` 宿主软件集成（真正 Desktop monitor、两个 pipe、命名 lease/IPC、endpoint generation 与合成 DSP，正常报告与致命故障两个模式分别产生非零及停止归零，后者必须实际撤销原 lease）。集成绑定实际 lab 引擎 SHA-256 并验证执行前后未变化；额外对真链接的精确位置10秒及进程零位30秒合成PCM模型校验批次/跨度/左右组合/变化上限与终止归零。结合RC24真实受控音乐触感验收，新增30秒中2秒连贯新鲜SILENT PCM的模型：安静原owner清零、会话保持、仅新鲜PCM恢复、后段持续变化并在硬截止同一原owner再归零；必须检查链接产物的具体合成证据而非只计非零。该实物记录仅绑定当次候选SHA，不作为后续候选或普通模式的实体授权。零位资格、QPC局部+累计时序、高水位与异常释放、真实积压判定、系统/后置/北通旧策略不变，均为两种构建的具名强制回归。独立诊断入口只测试缺确认与非法目标的拒绝，不传合法PID:出生时间，不进行捕获；不会运行全部 ignored 测试或实体入口。见 [无线握把边界](flydigi-wireless-grip-lab.md)。已完成的一次左右低幅真机试验见 [无线实物证据](flydigi-wireless-evidence.md)，不自动提高正式版开放等级。验收记录指明候选 SHA、实际机器与测试边界。不提交硬件特征、账号凭证、私有厂家图片、原始音频或绝对用户路径。

### RC25 三变体发布边界与实际成品浏览器合同

- 普通 full 默认不含无线实物入口；独立日用 receiver-runtime + full,wireless-receiver-process 只允许显式进程、一次性授权及真实唯一接收器，15分钟/26限幅；独立 lab-receiver-grip + full,wireless-receiver-lab 不支持真实日用。各引擎的入口拒绝及实际链接标志互斥均在软件 gate 验证。900秒虚拟时钟与真实双reader合成 host normal/fatal 不代替实物长时验收。普通 EXE 保持12MiB预算；两个非发行候选只报告大小且剔除确切OEM图、审计三组件各一次。
- tests/e2e/bundled_contract_isolated.py 在真实成品提供的嵌入页面/资源上运行 Chromium，数据目录独立、keepAwake=false、全部浏览器控制API及下载拦截合成，实际服务仅测试未授权空/不完整请求与GET session，真实会话始终stopped。每变体独立报告绑定成品SHA及明确隔离标记，逐名验证历史浏览器断言、普通拒绝及两候选隔离和候选倒计时控件；不能拿静态源码浏览器、另一SHA、或 source 测试代替。无设备远端仍额外运行完整旧E2E和桥接回环。
- tools/publish-local.ps1 自动编译并核实普通及两个分离引擎；tools/build-wireless-candidates.ps1 从同源干净提交及固定哈希的 VIIPER DLL 分别链接两候选、逐变体真实浏览器与PE审计，产物只进明确指定非发行目录。独立engine实际链接时生成源码commit、版本、特性、干净状态、目标相对路径、大小及SHA的构建清单；候选脚本必须核对当前clean HEAD和待嵌入文件的原始清单，不可将任意外部/旧引擎误标为当前源码。PadLink 必须通过同一冻结源码重新编译后嵌入；BridgeDir 仅提供已固定哈希的 VIIPER DLL，旁边任何外来 PadLink EXE 或自报清单均不采用。真实 PadLink 构建清单记录 commit、干净状态、版本、default 特性、相对文件名、大小及 SHA-256，链接前后和最终嵌入 PE 审计同时核对。CI 特意传入外来惰性 EXE 验证不会误用；解包无 Git 源码的本地重建只能记录未知 commit/dirty。CI验证三套但只将普通成品用于GitHub Releases，候选上传的是验收报告/清单，不是候选播放器。任何具名合同缺失、跳过或验证不符失败；报告必须分开列出真实执行的source/host/browser锚数及人工实体验收，不能把合同总数写成实际执行数。

RC26 终态安全：独立原owner先执行有界清零而非等待观察器，故障采集再在有界观察窗口保留已知故障，未完成观察不能报告正常停止。普通显式STOP与真实故障、USB写零结果、物理停止回执必须独立。在独立引擎源码 runtime/lab 两变体强制六项并发及终态观察测试，实际链接的 lab 纯软件自测必须有唯一 `receiver_terminal_stop_race_selftest=passed hardware=false zero_priority=true fault_preserved=true`。日用 Desktop 强制真实共享lease/STOP与双管道（含子进程已成功退出后的晚到尾部）两项软件夹具，覆盖14个正常、取消、故障、未确认及矛盾报告向量；与另行真实独立lab引擎的四个软件宿主IPC模式区分，均不触碰实体设备。前述197具名合同不删，新增14个并发锚及1个来源负测试具名锚。


RC26后续实物证据约117秒属于独立日用候选的特定SHA；用户确认震动和最终完全停止，但测试工具的空Stop请求400，未获得正常Stop/原owner归零日志，暂停恢复亦未单独确认。为避免测试工具重犯，STOP-ID-01强制真实HTTP处理器对缺失/非法ID、已结束的旧ID分别400/409，不能改变下一会话的状态、租约或STOP事件；匹配正确当前ID才触发合成worker退场。Web真实handler模拟旧ID冲突后不得自动停止替代会话，另一次明确点击才可停止新观察ID。三变体实际隔离空闲API拒绝无效ID，日用成品浏览器的停止点击完全拦截并检查当前模拟ID。测试实际执行数与219个定义的具名锚必须分别记录，所有实体证据以候选SHA及范围单列。


BUILD-SIZE-02：日用候选的实际打包门禁与普通版共用12MiB上限；独立实验版保留单列体积。源门禁用惰性文件强制验证普通/日用超限失败、实验可单列但仍拒绝错误引擎类型。RC26被冻结的日用播放器为12,454,912字节，未启用额外预算；实验为12,771,328字节，不进入正式发行。
