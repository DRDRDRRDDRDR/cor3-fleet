# Chromium 本地 DOM 采集

普通脚本加载 `capture.js`，选择器示例对应 `fixture.html`。

```js
const selectors = { account: '.id', conversation: 'article', contact: '.contact',
  incoming: '.incoming', replies: 'section' };
const frame = fleetCapture(selectors, 1);
const element = fleetReplyTarget(selectors);
```

`seq` 用递增的正安全整数。`account` 指向只含匿名标识的单个可见节点，读取 `textContent` 并去掉首尾空白。缺失、遮挡或重复时返回空串。会话应唯一，后三个选择器相对会话查询。最新消息不可见时保留空串。可见性按 Chromium 的 `checkVisibility`、尺寸和中心点命中判断，透明且穿透鼠标的遮罩等情况需另行校准。地图内部的锁标记要求类名或组件名精确匹配 `LockIcon` 或 `IconLock`。仅出现 `block`、`unlocked` 等含有 `lock` 的字符串时保留未知。标记来自合成样例，真实页面仍需校准。

`fleetReplyTarget` 每次重新读取，要求身份、前台会话、联系人、最新消息齐全，回复区只有一个 `ChamferedButton` 且可见、启用、有文字。它只检查 DOM，错号时仍可能有可用元素。调用方需复核当前帧的账号、消息、回复文案及 Rust 决策。脚本不触发点击。

在 `v2` 目录用 Windows PowerShell 重跑。每次使用独立临时目录，结束后清理该目录。`target/browser-smoke-*` 保存报告、DOM 和 Edge 错误流。

```powershell
powershell.exe -NoProfile -File .\browser\smoke.ps1
```

参考 [Chrome Headless](https://developer.chrome.com/docs/chromium/headless)、[Chromium 用户目录](https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md)、[CSSOM View](https://www.w3.org/TR/cssom-view-1/)。

## 只读校准

首次接入先核实窗口及标签页归属，确认目标为 `https://os.cor3.gg/` 的顶层页面。在隔离环境加载 `capture.js`，调用 `fleetSurvey()`。该入口只检查组件名称、层级和可见性，无需传入选择器。返回值只含固定字段的计数、布尔值和 `null`。

- `overview`、`messenger`、`map` 分别统计账号面板、Messenger 和地图项。`count` 包含隐藏节点，`visible` 只计中心点可见的节点。账号面板数量不能用来确定账号归属。
- 只在前台、唯一且可见的 Messenger 位于侧栏之外时返回 `scope`。其他情况返回 `scope: null`。`cards` 和 `sidebarMessages` 统计侧栏卡片及其中的消息。`messages` 和 `contents` 排除侧栏，`inMessage` 统计位于 `Message` 内的 `MessageContent`，不区分收发方向。
- `lists` 统计侧栏外的 `MessageTemplatesList`。只有一个列表时，`replies` 统计其内部的模板项和按钮，`inItem` 统计位于模板项内的按钮。空列表的按钮数为 `0`，列表缺失或重复时 `replies` 为 `null`。按钮归属和当前联系人仍需独立核实。

### 复核选择器

加载 `capture.js` 后调用 `fleetCalibrate(selectors)`。结果只含计数、布尔值和 `null`。检查 `conversations.count` 是否为 1，`sidebarIncoming` 是否暴露了混入的 `DialogCard` 摘要，以及 `latestVisible` 是否为真。会话不唯一时不统计会话内证据，回复区不唯一时不统计按钮。

`targetContact` 表示唯一可见会话内的唯一联系人是否精确匹配 Aurana。`mapCount` 统计地图项，`mapLocked` 为 `true` 表示带锁，为 `false` 表示内外均无锁且未禁用。页面在后台、对应目标缺失、重复、被遮挡或锁信号冲突时，相应判断为 `null`。请显式比较布尔值。单帧状态只用于校准，剧情验收需要独立核实账号及前后帧变化。

校准、采集和点击前复核共用定位规则。会话须唯一且位于 `DialogCard` 外，账号、联系人、消息、回复区和按钮均排除卡片自身及其后代。若 `sidebarIncoming` 非零，应缩小会话或消息选择范围。计数本身只描述页面结构，账号归属、消息方向和剧情进度仍需独立核实。

### 只读核对同一账号的地图变化

Browse 的隔离调用可在同一次 `eval` 内加载 `capture.js` 并返回 `await fleetObserveMap(selectors)`。先核实获准的顶层标签页、账号和选择器。工具的超时时间应长于观察时间。观察默认等待 15 秒，可通过第二个参数指定 1 至 15000 毫秒。仅当前台 Aurana 的首帧带锁时才监听变化。地图内部出现明确无锁信号后，在接下来的两次绘制前分别复核。整个过程只读，超时自动清理。

判读返回对象的顶层 `unlockObserved`。只有 `true` 表示三帧观察成功，`false` 表示已无锁基线或复核时仍带锁，`null` 表示证据不足。`timedOut` 表示到达等待上限，`frames` 保留采样记录。账号或联系人内容变化、原节点被移除、两次无锁复核间地图结构再次变化都会终止观察。即使是同名重绘，也需重新取得带锁基线。工具中断或页面跳转导致结果丢失时，放弃本轮。该入口只观察页面自然变化，不会主动推进剧情。

地图直接父节点上的锁标记也算附近的锁信号。锁从地图内移到父节点时，采集端保留冲突，Rust 返回 `Conflicting`。单次观察期间，会话容器自身的属性变化会终止观察。两次无锁复核间，地图父节点的类名、组件名或直接子节点变化也会终止观察，即使变化随后恢复。普通消息正文更新仍可继续观察。

### 手动分帧核对

先独立确认窗口、标签页和账号节点归属。只在同一文档的隔离环境中加载 `capture.js`，保留 `const check = fleetMapCheck(selectors)` 返回的对象。每次只返回 `check.read()` 的结果。核对结束或中途放弃时调用 `check.stop()`。跨调用丢失对象时重新建立基线。

1. 在 Aurana 前台取第一帧。带锁时 `pending` 为真。首次已无锁时 `unlockObserved` 为假，核对结束。
2. 观察到地图变化后取第二帧。若 `sameAccount === true`、`mapLocked === false` 且 `pending === true`，等页面绘制稳定后再取第三帧。只有第三帧仍为同账号无锁时才返回 `unlockObserved === true`。
3. 每帧时间须严格递增，`seq` 仅在此次核对中有效。身份不唯一、可见文字与节点文本不符、切号、联系人变化、锁信号不明或时间倒退时终止。`unlockObserved === null` 表示缺证据或待复核。页面切到后台、离开页面或核对结束后，后续 `read()` 直接返回 `null`。

核对只比较采样时的匿名标识，页面内存之外仅返回计数、时间、布尔值和 `null`。不轮询、不点击、不写账本。采样间发生又恢复的切换可能漏检。该诊断独立于 Rust 的 `verified_unlock`，真实验收还需要同账号路由和账本证据，见 [运行审计](acceptance.md)。

## 单窗口只读常驻通道

独立诊断目录下用 `fleet-core init ROOT/observe-demo` 建立空账本，再启动 `fleet-core observe ROOT demo`。启动行返回 `mode=observe`、`account` 和 `next`。每行输入一个 `fleetCapture` 帧，含换行最多 65536 字节，严格使用下一序号。成功回执只含模式、账号、序号、地图和对话判读。身份错误、超时、时间倒退、跳号或写盘失败时结束进程，重连从新的启动行恢复。诊断账本使用 `Ledger::review`，仅用于分析，不计入真实剧情验收。原始帧含页面文字，仅在可信本机通道传输，禁止记录原始输入。

`fleetObservePort` 接收可信宿主交付的专用 `MessagePort`、启动行 `ready`、独立核实的 `account`、`selectors` 和 `onError`。在隔离环境加载 `capture.js` 和 `watch.js` 即可。宿主须在断线时发出 `{error:'disconnect'}`，默认在途回执超时为 5000 毫秒。页面离开、手动调用返回的停止函数或错误都会释放端口。只读模式仅采集，跳过按钮绑定和点击。

Rust 另支持 Chromium Native Messaging。专用程序副本旁的 `observe.json` 仅含 `extension` 和 `account`，分别绑定自有采集扩展 ID 和独立核实的账号，账本位于同目录的 `observe-账号`。原生宿主清单的 `allowed_origins` 须限定到同一扩展。原生管道采用本机字节序的四字节长度前缀，消息体最多 65535 字节。`cargo test --locked --test native` 用独立程序副本测试该格式，`local_flow` 用合成页面和测试端转发验证 `MessagePort` 与逐行进程。两项测试均不注册原生宿主。正式扩展仍须在服务工作线程核实顶层来源、绑定目标标签，并桥接扩展端口和原生端口。参考 [Chromium 原生消息](https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging)。

## 单步联调

`capture.js` 后加载一次 `guard.js`。每次用 `const sample = fleetSample(selectors, seq)` 取得一份观测，把 `sample.frame` 送入 `step`。收到同一账号、同一序号的完整响应时仅调用一次 `sample.apply(response)`。只有可见页面的最新采样有效，新采样、`visibilitychange` 或 `pagehide` 都会使先前的采样失效。执行前再次核对页面和采样时效，使用 DOM `click()`。返回 `true` 表示已调用点击，后续仍需新的证据。脚本对接的选择器仅用于合成页面。

在 `guard.js` 后加载一次 `watch.js`，调用 `const stop = fleetWatch({ selectors, account, next, send, onError })`。每个文档只启动一个采集器。`send(frame)` 用预先绑定的账号路由向 `fleet` 提交观测并返回完整响应的 Promise。传输层负责超时和断线报错。重连从采集端和账本 `next` 中较大的序号开始。

页面可见时先采一帧，后续由 DOM 变化、窗口尺寸、滚动或可见性变化唤醒。同一时刻只发送一帧。证据相同时跳过发送，首次 `prepared` 允许下一动画帧自动复核一次。连续返回 `prepared` 时等待证据变化，避免空转。`stop()` 和 `pagehide` 会停止采集并丢弃迟到的响应，传输异常或错投会停止并通知 `onError`。`local_flow` 用合成页面和常驻 Rust 进程验证这些行为。

以下命令在 `v2` 目录运行，各自启动全新配置的无头 Edge。测试通过回环端口只连接刚启动的浏览器，在空白页加载 `flow.js`。`FLEET_BROWSER` 可指定已有 Chromium 可执行文件。`tungstenite` 仅是测试依赖。

```console
cargo test --locked --test browser local_flow -- --exact --ignored --nocapture
cargo test --locked --test browser six_profiles -- --exact --ignored --nocapture
cargo test --locked --test browser eight_profiles -- --exact --ignored --nocapture
```

Windows GNU 工具链若提示缺 `dlltool.exe`，且自带该工具，可在 PowerShell 中为本次构建指定位置。

```powershell
$bin = (rustc --print target-libdir) -replace '\\lib$','\bin\self-contained'
$dll = (Get-Item "$bin\dlltool.exe").FullName.Replace('\','/')
cargo --config "build.rustflags=['-Cdlltool=$dll']" test --locked --test browser local_flow -- --exact --ignored --nocapture
```

首先运行 `watch` 事件采集。单开逐个测试正常、停止、离页、错投和重复准备。多开先全员正常，再混合上述五种情形，每轮所有窗口共用一个常驻进程。逐窗口检查页面采样数、点击数和落盘账号归属。正常窗口要求五帧、两次点击、第五帧记录解锁。故障窗口要求两帧、零点击、账本未解锁。

随后同一批浏览器运行主动取帧对照组，先逐帧重启 `step`，再每场景共用一个常驻进程 `fleet`。每种方式每实例运行八个场景，共 27 帧。正常场景要求两次点击、一次解锁。切号、替换同文案按钮、投错账号、可见性变化、页面离开、旧响应迟到和超时七种故障都要求零点击。页面事件和超时由合成脚本模拟。保留 `target/flow-*` 内的合成账本并清理临时配置。下列延迟指标仅覆盖主动取帧对照组，累计 CPU 包括事件采集。

`frame_p95_us` 从等待动画帧到页面响应，`dispatch_p95_us` 从发送观测到收到判定，包含逐帧启动或常驻进程的排队时间。`elapsed_ms` 包含各场景准备和进程启停。CPU 是两轮结束时浏览器所报在运行进程的累计 CPU 秒数，Windows 私有内存为这些进程在结束前的一次采样。运行顺序固定，短测指标仅适用于本地合成页面。
