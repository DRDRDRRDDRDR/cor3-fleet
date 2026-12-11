//! 节点与服务器共用的数据结构和规则。
//!
//! 这里只有数据定义与纯函数。任何需要网络、文件、进程的逻辑都不放在这个 crate，
//! 这样节点可以脱离服务器单独做单元测试。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// 动作
// ---------------------------------------------------------------------------

/// 节点会执行的全部动作。这是一个封闭集合：任务里出现别的名字，服务器和节点都拒绝。
///
/// 刻意没有「执行任意代码」「执行系统命令」这类动作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// 在游戏终端输入 `status`，读出余额与名望。
    ObserveStatus,
    /// 截图。
    ObserveShot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<String>,
    },
    /// 读取页面上的只读信息。
    ObservePage {
        #[serde(default)]
        fields: Vec<String>,
    },
    /// 打开游戏内的应用。
    AppOpen { app: String },
    /// 关闭游戏内的应用。
    AppClose { app: String },
    /// 关掉**当前所有**打开的应用窗口。
    ///
    /// ## 为什么需要它（2026-12-09 实测）
    ///
    /// `ui_click` 改成真实鼠标 + 遮挡检测之后，第一次跑主线就报：
    /// 「点击失败 TabBarItem-NETWORK_MAP：被「div」挡住」。
    ///
    /// 查 `foreground` 看到挡路的是一个**文件夹窗口**
    /// （`Application-019aea65-b0c2-...`，452x407 @ 406,103）。
    /// 它不是「应用」，`app_close` 按应用名找不到它 ——
    /// 而它偏偏压在任务栏图标上面，把主线脚本卡在第一步。
    ///
    /// 手动一个个数名字关太脆：文件夹窗口的名字是 GUID，每次都不一样。
    /// 所以给一个「全关」动作：把所有可见的 `Application-*` 窗口
    /// 挨个点 `close-app-btn`，最后回读确认一个不剩。
    ///
    /// 关窗口是纯界面操作，不动任何游戏数据。
    AppCloseAll,
    /// 从整页界面退回桌面。    ///
    /// ## 为什么需要它（2026-12-10 实测）
    ///
    /// Loadout 不是弹窗，是**整页路由**：打开之后 `document` 里
    /// 只剩 28 个 Loadout 组件，`TabBarItem-NETWORK_MAP` 这类桌面元素
    /// **全部消失**，而 `url` 仍然是 `https://os.cor3.gg/` —— 从地址栏
    /// 看不出已经换了页面。
    ///
    /// 后果：主线脚本一旦进过 Loadout，后面每一步都会报「找不到元素」，
    /// 而错误信息看着像「界面没打开」，实际是「开着别的页面」。
    ///
    /// 试过但无效的办法：
    /// - `ui_press_key Escape`：Loadout 不响应，组件数仍为 28；
    /// - `app_close_all`：它只关 `Application-*` 弹窗，Loadout 不是弹窗。
    ///
    /// 有效的是点页面自己的「返回」按钮。这个动作就是做那件事，
    /// 并且**回读确认桌面元素回来了**才算成功 —— 否则又是假成功。
    Back,
    /// 往页面发一条 `window.postMessage`。
    ///
    /// ## 为什么需要它（2026-12-10 实测）
    ///
    /// 扩展把一半能力挂在**另一套消息通道**上，不走 `window` 上的函数：
    ///
    /// ```js
    /// window.postMessage({ type: "COR3_AUTOJOB_ENABLE_ICE_WALL_SOLVER" }, "*");
    /// window.postMessage({ type: "COR3_AUTOJOB_ENABLE_DECRYPT_SOLVER" }, "*");
    /// window.postMessage({ type: "COR3_ENABLE_AUTO_JOB" }, "*");
    /// ```
    ///
    /// 这些消息由 `content.js`（isolated world）监听，收到后去注入对应的
    /// solver 脚本。`helper_call` 够不着它们 —— 它只能调 `window[fn]`。
    ///
    /// 现场的诱因：seq5 卡在「ICE WALL 破解」全屏小游戏里，
    /// 显示「等待安全通道_」，`app_close` 关不掉（它不是窗口），
    /// `Escape` 也不响应。而扩展本来就自带 `ice-wall-solver.js`，
    /// 只是没人告诉它「现在该解这个」。
    ///
    /// ## 安全边界
    ///
    /// `type` 是**封闭清单**（见 `POST_MESSAGE_TYPES`），不是自由文本。
    /// 放开任意 type 等于给脚本一个能触发扩展任何内部逻辑的口子，
    /// 那比直接写 JS 还危险 —— 至少 JS 还能被审查。
    PostMessage {
        /// 消息类型，必须在 `POST_MESSAGE_TYPES` 里。
        #[serde(rename = "type")]
        kind: String,
        /// 附加数据，原样放进 `data` 字段。多数开关不需要。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
    /// 在终端输入一条命令。是否允许由护栏 G1 判断。
    TerminalCmd { cmd: String },
    /// 点击一个界面元素。
    UiClick {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// 连点几次，默认 1。
        ///
        /// **为什么必须在同一次动作里连点，而不是写两条 `ui_click`：**
        /// 2026-12-08 实测：桌面上的文件夹 `Chris_Tong_Intel` 需要**双击**才打开。
        /// 写成两条 `ui_click` 时，两次点击之间隔着一次 CDP 往返（几十到几百毫秒），
        /// 浏览器**不认这是双击**，只当成两次单击 —— 结果是文件夹被选中、界面没动。
        /// 截图 `data/evidence/2026-12-08/dbl-seq2-200023.png` 就是这个状态。
        ///
        /// 双击的判定窗口是几百毫秒，只有把两次点击放进同一个 JS 执行里
        /// （间隔由脚本自己控制）才能稳定命中。
        ///
        /// 上限 3：再多就不是「双击」而是连点器了，那属于 G7 该管的事。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u32>,
        /// 点完之后要看到的东西；不给就不检查。
        ///
        /// **为什么需要它**（2026-12-09 加）：
        /// 之前「点成功了」的判据只有「事件派发出去、没抛错」。
        /// 而界面上的点击经常**派发成功、界面没动** ——
        /// 窗口被挡、按钮没绑事件、点了没权限，都会这样。
        ///
        /// 实测连续三次栽在同一件事上：
        /// 点 `TabBarItem-NETWORK_MAP` 报 12 步全成功，截图一看搜索框没被点到。
        /// **假成功比失败更坏**：失败会告警，假成功只让人以为在干活。
        ///
        /// 写法有两种，看前缀区分：
        ///
        /// **CSS 选择器**（默认）：点完等 400ms，检查这个元素**是否出现且可见**。
        /// ```json
        /// {"do":"ui_click","selector":"[data-component-name=\"TabBarItem-MESSENGER\"]",
        ///  "verify":"[data-component-name=\"Application-MESSENGER\"]"}
        /// ```
        /// 意思：点任务栏的信使图标，之后应该能看到信使窗口。
        ///
        /// **文本断言**：以 `text:` 开头，检查页面正文里出现这段话。
        /// ```json
        /// {"do":"ui_click","text":"连接","verify":"text:已连接"}
        /// ```
        /// 适合「点了之后某个状态文字变了」这种 —— 那种变化往往不是新元素出现
        /// （比如网络地图里「访问权限：否」变成「是」）。
        ///
        /// 不给 `verify` 就退回旧行为（只看事件是否派发成功）——
        /// 但主线脚本一律应该给。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        verify: Option<String>,
        /// 只在含某段文字的容器**里面**找目标。        ///
        /// ## 为什么需要它（2026-12-11 实测）
        ///
        /// 市场里所有商品卡片的按钮**同名同选择器**：
        /// `[data-component-name="LotCardCartButton"]` 有 7 个（PSU、GPU、
        /// CPU、Porter-lite、Seeker、RE-nova、D-Badger 各一个）。
        ///
        /// 想买「Porter-lite r4」就必须说清「**那张卡片**里的购物车按钮」，
        /// 否则 `querySelector` 永远返回第一个 —— 那是 PSU 的按钮。
        ///
        /// 而在游戏里点错商品的代价是**真的花钱**：买回来一件用不上的硬件，
        /// 余额少了、主线还卡着。
        ///
        /// ## 写法
        ///
        /// ```json
        /// {"do":"ui_click",
        ///  "inside":"Porter-lite r4",
        ///  "selector":"[data-component-name=\"LotCardCartButton\"]"}
        /// ```
        ///
        /// 意思：先找 innerText 里含 `Porter-lite r4` 的最小容器，
        /// 再在它内部找那个按钮。找不到容器或找不到按钮都算失败。
        ///
        /// 与 `text` 的区别：`text` 是「点这段文字本身」，
        /// `inside` 是「含这段文字的容器里的某个元素」。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inside: Option<String>,
        /// **目标不存在时不算失败，直接跳过。**
        ///
        /// ## 为什么需要它（2026-12-11 实测）
        ///
        /// 扩展的 `simple-decrypt-solver.js` 有个死锁：
        /// 它在游戏还处于「连接中」时就去点解密按钮（点不动），
        /// 轮询 2 分钟超时后进入「等游戏从 DOM 消失」的循环 ——
        /// **永久卡在那里，不再重试点击**。
        ///
        /// 日志证据：
        /// ```text
        /// Decrypt progress: 0%
        /// Simple Decrypt timed out after 2 minutes
        /// Waiting for Simple Decrypt game to close...
        /// Keeping service worker alive!
        /// ```
        ///
        /// 所以编排层要补一次点击。但这一步**不能无条件执行**：
        /// 小游戏已经完成时按钮上写的是「完成」，找不到「解密」。
        /// 那时报错会让整条流程白跑 —— 而状态完全正常。
        ///
        /// `optional: true` 的语义：**找不到目标就跳过，不算失败**。
        /// 它只该给「有则更好、没有也无害」的步骤用。
        ///
        /// 注意：给了 `verify` 的话，验证仍然生效 ——
        /// `optional` 只放宽「找不到目标」这一种失败，
        /// 不放宽「点了但界面没动」。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
    },
    /// 把某个元素**滚进视口**，不做别的。
    ///
    /// ## 为什么需要它（2026-12-11 实测）
    ///
    /// 买软件时 `inside` 已经能正确定位到 Porter-lite 那张卡片了，
    /// 但它在市场列表的第 6 张 —— 屏幕上只能看到前 5 张。
    /// 于是 `ui_click` 报：
    ///
    /// > 元素中心点在视口之外，真实鼠标点不到
    ///
    /// 那个报错是**对的**：真实鼠标点不到就是点不到，
    /// 不能假装成功。正确做法是把它滚进来再点。
    ///
    /// 为什么单独一个动作而不是塞进 `ui_click`：
    /// 滚动是**有副作用的**（改变滚动位置），而且失败方式和点击不同
    /// （元素可能不在任何可滚容器里）。塞进去会让「点不到」和
    /// 「滚不动」两种故障混在一起，排查时分不清。
    ///
    /// 用 `inside` 同样的机制定位目标，然后 `scrollIntoView({block:'center'})`。
    /// 滚完回读一次位置，确认它真的进了视口才报成功。
    UiScrollTo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        /// 与 `ui_click` 的 `inside` 同义：先按文字收窄到某个容器。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inside: Option<String>,
    },
    /// 在输入框里输入文字。先聚焦，再逐字符发送按键。
    UiType { selector: String, text: String },
    /// 按下单个键（`Enter`、`Tab`、`Escape` 等白名单内的名字）。
    ///
    /// 为什么单独一个动作：`ui_type` 只负责「打字」，而很多界面需要打完再提交
    /// （比如游戏内浏览器的地址栏，输入网址后要回车才会导航）。
    /// 把它塞进 `ui_type` 会让「打了一半」这种失败状态更难表达，
    /// 拆开之后脚本里能明确写「先输入、截图确认、再回车」。
    ///
    /// `key` 是封闭集合（见 `Action::PRESS_KEYS`），不接受任意按键名——
    /// 避免有人写出 `F12`、`F5` 之类会刷新或打开调试器的键。
    UiPressKey { key: String },
    /// 调用浏览器扩展提供的函数。
    HelperCall {
        #[serde(rename = "fn")]
        func: String,
        #[serde(default)]
        args: Value,
        /// 等一条 `window.postMessage` 回执，把它的内容当成调用结果。
        ///
        /// ## 为什么必须有这个字段（2026-12-10 实测）
        ///
        /// 扩展里那批 `__cor3AutoJob*` 函数**全部是发一条 WebSocket 帧就返回**，
        /// 返回值恒为 `undefined`：
        ///
        /// ```js
        /// window.__cor3AutoJobGetNetworkMap = function() {
        ///   wsSend('42["event",{"event":{"name":"network-map","action":"get.map"},...}]');
        ///   // 没有 return
        /// };
        /// ```
        ///
        /// 真正的结果由 `content-early.js` 收到 WS 消息后
        /// `window.postMessage({type: "COR3_..._RESULT", ...})` 发出来。
        ///
        /// 于是「调用了」和「成功了」是两件事，而 `helper_call` 原来只报前者。
        /// 主线 Step3「连接服务器」就是死在这里：调用返回 undefined、
        /// 任务记 done、访问权限其实还是「否」。
        ///
        /// 给了 `waitFor` 就装一个 `message` 监听器、等这个 type 的回执，
        /// 超时就报失败并带上已经等了多少毫秒。
        ///
        /// 回执的 `data` / `error` 会原样进 result，脚本下一步能据此判断。
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "waitFor")]
        wait_for: Option<String>,
        /// 回执里带 error 时**不算失败**，继续往下走。
        ///
        /// ## 为什么需要它（2026-12-10 实测）
        ///
        /// `__cor3UnequipSoftware` 对一个**没装**的软件会回
        /// `module-not-found`。那在语义上不是错误，是「本来就没装」。
        ///
        /// 但 `waitFor` 看到回执带 error 就报失败 —— 于是：
        ///
        /// - seq6 没装 Cypher+，脚本要卸它 → `module-not-found` → 任务失败
        /// - 而下一步「装 Porter-lite」本来是可以成功的
        ///
        /// 结果是整条换装流程白跑，还占一次总管额度。
        ///
        /// ## 怎么用
        ///
        /// 只给**幂等操作**用：卸载（没装也算成功）、清理（本来就没有）、
        /// 重复设置某个值（已经是那个值）。**不要给装东西/买东西用** ——
        /// 那些的「失败」都意味着状态不对。
        ///
        /// 开了这个之后，回执里的 error 仍然会进 result（不吞掉），
        /// 只是不中止脚本。
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            rename = "allowError"
        )]
        allow_error: Option<bool>,
        /// 等回执的超时毫秒数。默认 10000。
        ///
        /// 有的动作要等小游戏跑完（`hack.start` 要 30 秒），
        /// 那时脚本要显式给大一点。
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "waitMs")]
        wait_ms: Option<u64>,
    },
    /// 触发浏览器扩展里已经写好的一个工作流。
    ///
    /// `kind` 是封闭集合，只有下面五种，不接受自由文本：
    /// `auto_jobs` 自动接单并解任务、`valuable_seller` 卖值钱物品、
    /// `collect_all` 收远征与佣兵、`refresh_markets` 刷新四个市场数据、
    /// `keep_alive` 防挂机保活。
    ExtTrigger { kind: String },
    /// 执行已审核的脚本。脚本在节点侧展开为基本动作。
    Playbook {
        name: String,
        #[serde(default)]
        args: Value,
    },
    /// 等待。
    Wait { ms: u64 },
    /// **在回执里按某个字段的值查找，把结果记进 result。**
    ///
    /// ## 为什么需要它（2026-12-11 实测）
    ///
    /// 主线要在 `RM7-E1L2CT` 上下载三个文件。文件清单的回执长这样：
    ///
    /// ```text
    /// {"files":[
    ///   {"fileId":"f5_4182","name":"db_4182.bin",...},
    ///   {"fileId":"019d6e10-...","name":"Email: From: Chris_Tong.txt",...},
    ///   ...
    /// ]}
    /// ```
    ///
    /// 而 `file.download` 要的是 `fileId`。问题在于：
    ///
    /// - 文件名是**固定**的（攻略里写死的那三个）
    /// - 文件 id 是**随机**的（每次会话可能不同）
    /// - `fill_args` 只认脚本参数，不能从回执里取值
    ///
    /// 于是在脚本里写 `${fileId}` 填不进去，整步被跳过 ——
    /// 而跳过不是错误，任务照样报 done。又一个假成功。
    ///
    /// 这个动作补上那一环：在 `field` 指的数组里，找 `where` 那个
    /// 键等于 `equals` 的元素，取 `take` 那个键，存成 `saveAs`。
    ///
    /// ```json
    /// { "do": "lookup",
    ///   "field": "COR3_AUTOJOB_SAI_FILES",
    ///   "path": "data.files",
    ///   "where": "name",
    ///   "equals": "Email: From: Chris_Tong.txt",
    ///   "take": "fileId",
    ///   "saveAs": "fileId" }
    /// ```
    ///
    /// 之后 `helper_call` 的 args 里写 `${fileId}` 就能取到。
    ///
    /// 找不到就报错，不许悄悄放过 —— 放过的话后面那步会因为
    /// 参数缺失被跳过，而跳过不报错。
    Lookup {
        /// 从哪个 result 键里找（是前面某个 `helper_call` 的 `waitFor`）。
        field: String,
        /// 在回执里往下钻的路径，点号分隔。空表示回执本身。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// 匹配哪个键。
        #[serde(rename = "where")]
        where_key: String,
        /// 那个键要等于什么（字符串比较）。
        equals: String,
        /// 取命中元素的哪个键。
        take: String,
        /// 存成什么名字，供后续 `${name}` 使用。
        #[serde(rename = "saveAs")]
        save_as: String,
    },
    /// **刷新当前页面。**
    ///
    /// ## 为什么需要它（2026-12-11 实测）
    ///
    /// `mainline-hack` 连跑几次之后，页面上留下一个卡死的
    /// 「简单解密」浮层：`SimpleDecryptApplication` 一直在 DOM 里、
    /// 进度 0%、按钮写「连接中」。它是 `hack.start` 弹出来之后
    /// 没能正常收尾的残留。
    ///
    /// 这个浮层会挡住后续所有操作：
    ///   - `ui_click` 命中测试报「被 div 挡住」
    ///   - `app_close_all` 管不到它（它不是 `Application-*`）
    ///   - `Escape` 无效
    ///
    /// 而它**不该**被当成 hack 小游戏继续解 —— 那是解密加密文件用的，
    /// 主线在 `RM7-E1L2CT` 上要的是协议求解小游戏（matchup）。
    ///
    /// ## 为什么刷新是安全的
    ///
    /// 扩展自己的 ICE Wall 求解器卡住时就会 `location.reload()`
    /// （见 `executor.rs` 里 `auto_jobs` 分支的注释）。游戏的
    /// 装备、余额、进度全在服务器端，刷新只重建前端状态。
    ///
    /// **唯一的代价是丢掉前端还没提交的临时状态**（比如正开着的
    /// 小游戏）。所以这个动作不能随手加进正常流程，
    /// 只在「确认页面卡死」时用。
    ///
    /// 刷新后要等页面重新进游戏（SPA 加载 + 登录），
    /// 所以默认等 15 秒再往下走。
    ReloadPage {
        /// 刷新后等多久让页面重新进游戏。默认 15000。
        #[serde(default, rename = "waitMs", skip_serializing_if = "Option::is_none")]
        wait_ms: Option<u64>,
    },
    /// **断言：把「什么才算成功」写进脚本里。**
    ///
    /// ## 为什么需要它（2026-12-11 实测的假成功）
    ///
    /// `mainline-hack` 跑完所有步骤后报 `done`。而同一时刻读回来的
    /// `activeAccess` 是 `none`、小游戏还卡在「连接中 0%」——
    /// **主线的入侵根本没成功。**
    ///
    /// 结构性原因：剧本引擎只是「按顺序执行步骤，全执行完就成功」。
    /// 它不知道什么算成功。所以任何脚本只要不发错就能报 done，
    /// 而「发错」和「做完」之间隔着整个游戏逻辑。
    ///
    /// 这个动作把判据交给写脚本的人：
    ///
    /// ```json
    /// { "do": "assert", "field": "COR3_AUTOJOB_SAI_LOGIN_STATUS",
    ///   "path": "data.activeAccesses", "notEmpty": true,
    ///   "why": "没有 activeAccesses 就说明没拿到访问权" }
    /// ```
    ///
    /// 不满足就抛错、任务记 failed —— 而不是 done。
    ///
    /// ## 为什么查的是 `result` 而不是页面
    ///
    /// `result` 是前面步骤真实回执的累积。断言它，等于断言
    /// 「我们真的收到了这些东西」，而不是「页面此刻长什么样」。
    /// 后者会被时序骗（截图那一秒恰好对，下一秒就变）。
    Assert {
        /// 要断言的 result 键名（前面某个 `helper_call` 的 `waitFor` 回执）。
        field: String,
        /// 在回执里往下钻的路径，点号分隔。空表示看回执本身。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// 断言这个路径存在且非空（数组非空、对象非空、字符串非空、数字非零）。
        //
        // 显式 `rename`：枚举上的 `rename_all = "snake_case"` 会把这个字段
        // 序列化成 `not_empty`，而剧本里按项目惯例写的是 `notEmpty`
        // （和 `waitFor` / `allowError` / `inside` 一致）。
        // 2026-12-11 实测：不写这个 rename 时剧本里的 `notEmpty: true`
        // 被静默当成未知字段丢掉，于是断言变成空转 —— 而校验器正好抓住它。
        #[serde(
            default,
            rename = "notEmpty",
            skip_serializing_if = "std::ops::Not::not"
        )]
        not_empty: bool,
        /// 断言等于这个值（字符串比较）。
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "equals")]
        equals: Option<String>,
        /// 失败时给的理由 —— 必须写清代价，否则改脚本的人不知道该查什么。
        #[serde(default)]
        why: String,
    },
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::ObserveStatus => "observe_status",
            Action::ObserveShot { .. } => "observe_shot",
            Action::ObservePage { .. } => "observe_page",
            Action::AppOpen { .. } => "app_open",
            Action::AppClose { .. } => "app_close",
            Action::AppCloseAll => "app_close_all",
            Action::Back => "back",
            Action::PostMessage { .. } => "post_message",
            Action::TerminalCmd { .. } => "terminal_cmd",
            Action::UiClick { .. } => "ui_click",
            Action::UiType { .. } => "ui_type",
            Action::UiPressKey { .. } => "ui_press_key",
            Action::UiScrollTo { .. } => "ui_scroll_to",
            Action::HelperCall { .. } => "helper_call",
            Action::ExtTrigger { .. } => "ext_trigger",
            Action::Playbook { .. } => "playbook",
            Action::Wait { .. } => "wait",
            Action::Lookup { .. } => "lookup",
            Action::ReloadPage { .. } => "reload_page",
            Action::Assert { .. } => "assert",
        }
    }

    /// 扩展工作流的封闭清单。
    pub const EXT_TRIGGERS: [&'static str; 6] = [
        "auto_jobs",
        "valuable_seller",
        "collect_all",
        "refresh_markets",
        "keep_alive",
        // 只读：连扩展后台读开关状态与定时器数量，不改任何东西。
        //
        // **为什么需要它**（2026-12-07 补步 7 时发现）：
        // 要证明「六个环境的定时器数量都大于零」，原本只有两条路：
        //   a. 看节点日志里的「扩展开关已维持 alarms=N」——
        //      但那条日志只在节点本机，B 机的看不到，而且只代表那一刻；
        //   b. 用 `auto_jobs` —— 它会 `chrome.alarms.create`，
        //      等于「为了查状态先改状态」，查到的数就不可信了。
        //
        // 观察类动作不能有副作用。所以单独开一个只读的。
        "ext_state",
    ];

    /// `ui_press_key` 允许按的键（封闭清单）。
    ///
    /// 刻意不含 `F5`/`F12`/`F11`：刷新会丢登录态（G10 已经在禁导航），
    /// 调试器不该被脚本打开。
    ///
    /// **`Backspace` 是 2026-12-07 补进来的，之前漏了，代价很大。**
    /// 原先这里写着「实测游戏内浏览器的地址栏只吃字符输入，删除键完全没反应」——
    /// 那句话是错的：`Backspace` 根本没进过这个白名单，脚本**从来没有**删除能力，
    /// 于是「输入框里已有的内容」一直清不掉，地址栏只会越堆越长
    /// （`CORIEcorietech.coriecoretech.corie` 这种）。
    /// 我把「工具做不到」写成了「游戏不让做」，还据此下了「地址栏不可用」的结论。
    /// 用户手动按两下退格就删干净了。
    ///
    /// **教训**：写「实测证明不可行」之前，先确认工具真的能做那个动作。
    /// `key` 是封闭集合。
    ///
    /// 2026-12-09 加了字母键：网络地图里「连到服务器」的入口是星图节点下方的
    /// `[E] 连接` —— 游戏自己提示了按 E 键。原来白名单只有
    /// Enter/Tab/Escape/Space/Backspace，导致这个「游戏都告诉你按 E」的操作
    /// 在脚本里根本表达不出来，只能去点那些浮在星图上的文字标签，
    /// 而星图会缩放平移，坐标不稳。
    ///
    /// 只放游戏界面里**明示过**的键位：
    /// - `E`：连接/交互（星图节点下方写着 `[E] 连接`）
    /// - `A`：登录（连上服务器之后，同一个位置变成 `[A] 登录`）
    /// - `R`：刷新/重置
    ///
    /// **不放开全部字母**：那等于给脚本一个任意键盘输入的口子，
    /// 能力范围会失控。需要新键时再按游戏里真实显示的提示加。
    pub const PRESS_KEYS: [&'static str; 8] = [
        "Enter",
        "Tab",
        "Escape",
        "Space",
        "Backspace",
        "E",
        "A",
        "R",
    ];

    /// `post_message` 允许的消息类型（封闭清单）。
    ///
    /// **只列扩展真的会监听的那些**，一条不多。
    /// 每个都注明了它触发什么，以及为什么需要它。
    ///
    /// 放开任意 type 等于给脚本一个能触发扩展任何内部逻辑的口子 ——
    /// 那比直接写 JS 还危险，因为 JS 至少能被审查。
    pub const POST_MESSAGE_TYPES: [&'static str; 4] = [
        // 让扩展注入并启动 ICE WALL 破解器。
        // seq5 卡在「等待安全通道_」全屏小游戏时用。
        "COR3_AUTOJOB_ENABLE_ICE_WALL_SOLVER",
        // 解密文件小游戏（KRVA_BB.eb52x 那种）。
        "COR3_AUTOJOB_ENABLE_DECRYPT_SOLVER",
        // 简单解密（部分任务是这个变体）。
        "COR3_AUTOJOB_ENABLE_SIMPLE_DECRYPT_SOLVER",
        // 小游戏卡死后让扩展重载页面重试。
        // 只在「solver 已启动但游戏没反应」时用。
        "COR3_AUTOJOB_ICE_WALL_RELOAD",
    ];

    /// `helper_call` 的必需参数个数（按位置）。    ///
    /// **为什么要有这张表**：这些函数的签名是 `(marketId, jobId)` 这种**按位置**传参的，
    /// 少传一个不会抛错——拼出来的 WS 消息只是缺一段，服务端收到一条畸形帧就静默丢弃，
    /// 页面函数照样返回 `true`，于是任务记成 done、账本上什么都没发生。
    /// 2026-12-06 核对真实签名时就是这么发现的：`__cor3AutoJobTake` 原本只传 `["${jobId}"]`，
    /// 单号被塞进 `marketId` 的位置，`jobId` 是 `undefined`——跑了多久都看不出来。
    ///
    /// 表里只写**必需**的个数，可选参数不列。名字不在这张表里的（扩展将来新增的）
    /// 不拦，只在脚本解析时按已知签名校验，避免把新函数堵死。
    pub const HELPER_MIN_ARGS: [(&'static str, usize); 9] = [
        ("__cor3AutoJobGetMarketOptions", 1),
        ("__cor3AutoJobTake", 2),
        ("__cor3AutoJobComplete", 2),
        ("__cor3ValuableFileSearch", 1),
        ("__cor3ValuableLogSearch", 1),
        ("__cor3ValuableGetSellableItems", 1),
        ("__cor3ValuableSellItems", 2),
        ("__cor3RequestMercenaries", 1),
        ("__cor3CollectAll", 1),
    ];

    /// 这个函数至少要有几个位置参数；不认识的名字返回 `None`。
    pub fn helper_min_args(func: &str) -> Option<usize> {
        Self::HELPER_MIN_ARGS
            .iter()
            .find(|(n, _)| *n == func)
            .map(|(_, n)| *n)
    }

    /// 按位置数一下 `args` 给了几个。`null` 算零个，单个非数组值算一个。
    ///
    /// 与执行器里 `Promise.resolve(window[f](...list))` 的拼装规则保持一致：
    /// 它把 `null` 拼成 `[]`、数组展开、其它值包成 `[x]`。这里必须按同一套规则数，
    /// 否则「校验说够了、执行时其实是空的」这种错位比不校验更糟。
    pub fn helper_arg_count(args: &Value) -> usize {
        match args {
            Value::Null => 0,
            Value::Array(a) => a.len(),
            _ => 1,
        }
    }

    /// 校验一条 `helper_call` 的参数够不够，返回给写脚本的人看的错误。
    ///
    /// 只在**参数已经填完**之后调用（`fill_args` 之后）：占位符还没填时步数会被整步跳过，
    /// 那种情况由执行器自己处理，不该在这里报错。
    pub fn check_helper_args(func: &str, args: &Value) -> Result<(), String> {
        let Some(need) = Self::helper_min_args(func) else {
            return Ok(());
        };
        let got = Self::helper_arg_count(args);
        if got < need {
            return Err(format!(
                "{func} 需要 {need} 个位置参数（真实签名如此），这条只给了 {got} 个：\
                 少传不会报错，只会发出一条畸形 WS 消息然后静默什么都不做"
            ));
        }
        Ok(())
    }

    /// 只观察、不改变游戏状态的动作。
    pub fn is_observation(&self) -> bool {
        matches!(
            self,
            Action::ObserveStatus
                | Action::ObserveShot { .. }
                | Action::ObservePage { .. }
                | Action::Wait { .. }
        )
    }

    /// 用于「同一动作重复次数」计数的签名。
    pub fn signature(&self) -> String {
        match self {
            Action::ObserveStatus => "observe_status".into(),
            Action::ObserveShot { tag } => {
                format!("observe_shot:{}", tag.clone().unwrap_or_default())
            }
            Action::ObservePage { fields } => format!("observe_page:{}", fields.join(",")),
            Action::AppOpen { app } => format!("app_open:{app}"),
            Action::AppClose { app } => format!("app_close:{app}"),
            Action::AppCloseAll => "app_close_all".into(),
            Action::Back => "back".into(),
            Action::PostMessage { kind, .. } => format!("post_message:{kind}"),
            Action::TerminalCmd { cmd } => format!("terminal_cmd:{}", cmd.trim().to_lowercase()),
            // 签名里带上 `count`：单击与双击是**不同动作**，
            // 签成一样会让 G6「同一动作重复」把「双击打开文件夹」误判成重复点击。
            Action::UiClick {
                selector,
                text,
                count,
                verify,
                inside,
                // `optional` 刻意不进签名 —— 同一目标点一次和点两次
                // （其中一次目标不在）在语义上是同一件事。
                // 算进签名会让 G6 把「必需点击」和「可有可无点击」
                // 当成两个不同的动作，重复计数就乱了。
                optional: _,
            } => format!(
                // 签名里也要带 `inside`：不然「同一选择器、不同容器」会被
                // G6「同一动作重复」当成同一个动作 —— 而买 PSU 的按钮和
                // 买 Porter-lite 的按钮在语义上完全不同。
                //
                // `optional` 不进签名：同一目标点一次和点两次（其中一次
                // 目标不在）在语义上是同一件事。把它算进去会让
                // 「必需点击」和「可有可无点击」变成两个动作，
                // 而 G6 的重复计数本来就不该区分这个。
                "ui_click:{}:{}:x{}:v{}:in{}",
                selector.clone().unwrap_or_default(),
                text.clone().unwrap_or_default(),
                count.unwrap_or(1),
                verify.clone().unwrap_or_default(),
                inside.clone().unwrap_or_default()
            ),
            Action::UiType { selector, text } => {
                format!(
                    "ui_type:{selector}:{}",
                    text.chars().take(32).collect::<String>()
                )
            }
            Action::UiPressKey { key } => format!("ui_press_key:{key}"),
            Action::UiScrollTo { selector, inside } => format!(
                "ui_scroll_to:{}:in{}",
                selector.clone().unwrap_or_default(),
                inside.clone().unwrap_or_default()
            ),
            Action::HelperCall { func, .. } => format!("helper_call:{func}"),
            Action::ExtTrigger { kind } => format!("ext_trigger:{kind}"),
            Action::Playbook { name, .. } => format!("playbook:{name}"),
            Action::Wait { ms } => format!("wait:{ms}"),
            Action::Lookup {
                field,
                where_key,
                equals,
                save_as,
                ..
            } => format!("lookup:{field}:{where_key}={equals}:->{save_as}"),
            Action::ReloadPage { .. } => "reload_page".to_string(),
            Action::Assert { field, path, .. } => {
                format!("assert:{}:{}", field, path.clone().unwrap_or_default())
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 脚本参数
// ---------------------------------------------------------------------------

/// 把脚本里的 `${名字}` 换成调用方给的参数。
///
/// 三条规则，够用但不多：
/// - 整个字符串就是一个占位符（`"${jobId}"`）时，原样取参数值，数字/数组/对象都保留类型，
///   这样 `helper_call` 的 `args` 才能把单号按原类型传进去。
/// - 占位符夹在文字里（`"接 ${jobId} 这一单"`）时按文字拼接，数字也转成文字。
/// - 取不到的参数 → 返回 `Ok(None)`，由调用方跳过这一步。
///   同一个脚本因此既能「只刷新市场」，也能在总管给了单号时“刷新 → 接单 → 完成”，
///   不用维护两份几乎一样的脚本。
///
/// 参数放在了非文字字段（例如把对象塞进 `text`）会解析失败，返回 `Err` 而不是悄悄跳过，
/// 免得脚本少跑一步却看着像成功。
pub fn fill_args(action: &Action, args: &Value) -> Result<Option<Action>, serde_json::Error> {
    let raw = serde_json::to_value(action)?;
    let Some(filled) = fill_value(&raw, args) else {
        return Ok(None);
    };
    serde_json::from_value(filled).map(Some)
}

fn fill_value(v: &Value, args: &Value) -> Option<Value> {
    match v {
        Value::String(s) => fill_str(s, args),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(fill_value(it, args)?);
            }
            Some(Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, it) in map {
                out.insert(k.clone(), fill_value(it, args)?);
            }
            Some(Value::Object(out))
        }
        other => Some(other.clone()),
    }
}

fn fill_str(s: &str, args: &Value) -> Option<Value> {
    // 整串就是一个占位符：保留原类型
    if let Some(inner) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}')) {
        if !inner.is_empty() && !inner.contains('}') && !inner.contains("${") {
            return args.get(inner).cloned();
        }
    }

    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        let tail = &rest[start + 2..];
        // 没闭合的 `${` 当普通文字，不吞掉后面的内容
        let Some(end) = tail.find('}') else { break };
        let name = &tail[..end];
        out.push_str(&rest[..start]);
        out.push_str(&scalar_text(args.get(name)?));
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(Value::String(out))
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 任务
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Daily,
    Market,
    Mainline,
    Observe,
}

impl TaskKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskKind::Daily => "daily",
            TaskKind::Market => "market",
            TaskKind::Mainline => "mainline",
            TaskKind::Observe => "observe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Running,
    Done,
    Failed,
    Blocked,
    /// 执行到一半出错，无法确定是否已经对游戏产生写入。绝不自动重发。
    Unknown,
    /// 排队中就被撤销，从未下发到节点。不算失败，不进连续无进展计数。
    Cancelled,
}

impl TaskState {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskState::Queued => "queued",
            TaskState::Running => "running",
            TaskState::Done => "done",
            TaskState::Failed => "failed",
            TaskState::Blocked => "blocked",
            TaskState::Unknown => "unknown",
            TaskState::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => TaskState::Queued,
            "running" => TaskState::Running,
            "done" => TaskState::Done,
            "failed" => TaskState::Failed,
            "blocked" => TaskState::Blocked,
            "unknown" => TaskState::Unknown,
            "cancelled" => TaskState::Cancelled,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub request_key: String,
    pub account: String,
    pub kind: TaskKind,
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Value>,
    #[serde(default = "default_max_actions")]
    pub max_actions: u32,
}

fn default_max_actions() -> u32 {
    60
}

impl Task {
    /// 动作数量是否超过任务自带的上限，或超过策略上限。
    pub fn too_long(&self, policy_max: u32) -> bool {
        let limit = self.max_actions.min(policy_max);
        self.actions.len() as u32 > limit
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<String>,
    pub at: i64,
}

// ---------------------------------------------------------------------------
// 账号
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountMode {
    Automation,
    Disabled,
}

impl AccountMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountMode::Automation => "automation",
            AccountMode::Disabled => "disabled",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "disabled" => AccountMode::Disabled,
            _ => AccountMode::Automation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountState {
    Idle,
    Running,
    Blocked,
    Cooldown,
}

impl AccountState {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountState::Idle => "idle",
            AccountState::Running => "running",
            AccountState::Blocked => "blocked",
            AccountState::Cooldown => "cooldown",
        }
    }
}

/// 节点每次心跳上报的一项：某个账号环境现在是否健康。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub account: String,
    pub env_id: String,
    pub cdp_up: bool,
    pub helper_loaded: bool,
    pub alarm_count: u32,
    pub url: String,
    pub at: i64,
}

// ---------------------------------------------------------------------------
// 护栏策略
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardPolicy {
    pub version: u32,
    pub max_actions_per_task: u32,
    pub max_same_action: u32,
    pub max_same_click: u32,
    pub max_keys_per_minute: u32,
    pub max_no_progress: u32,
    /// 终端命令黑名单。命中即拒绝（G1）。默认只有 restore。
    pub deny_terminal: Vec<String>,
    /// 要输入的文字里出现这些词即拒绝（G2）。
    pub danger_words: Vec<String>,
    /// 单独的确认词（G3 的一部分）。
    pub confirm_words: Vec<String>,
    /// 最近页面输出里出现这些词时，确认词被拒（G3）。
    pub warning_words: Vec<String>,
    pub allowed_apps: Vec<String>,
}

impl Default for GuardPolicy {
    fn default() -> Self {
        Self {
            version: 1,
            max_actions_per_task: 60,
            max_same_action: 5,
            max_same_click: 5,
            max_keys_per_minute: 120,
            max_no_progress: 2,
            deny_terminal: vec!["restore".into()],
            danger_words: vec![
                "restore".into(),
                "reset".into(),
                "confirm".into(),
                "delete".into(),
                "wipe".into(),
            ],
            confirm_words: vec![
                "y".into(),
                "yes".into(),
                "确认".into(),
                "确定".into(),
                "ok".into(),
            ],
            warning_words: vec![
                "warning".into(),
                "永久".into(),
                "删除".into(),
                "重置".into(),
            ],
            allowed_apps: vec![
                "TERMINAL".into(),
                "GAME_CENTER".into(),
                "MESSENGER".into(),
                "LOADOUT".into(),
                "MARKET".into(),
                // BROWSER 是桌面任务栏上的浏览器（`TabBarItem-BROWSER`），
                // 2026-12-07 在 seq2 真号上只读确认过存在、可见、点得开。
                //
                // 它没进白名单是个实打实的漏洞：`docs/UI-GUIDE.md` 把
                // 「游戏内 CORIE Browser 访问 corietech.corie」写成主线升级的入口，
                // 而白名单里没有它 —— 于是任何照 UI-GUIDE 写的升级脚本都会在
                // 第 0 步被「应用不在允许列表：BROWSER」拒掉，连试都试不了。
                // 白名单漏一个应用，表现不是「不许点」，是「这类脚本根本写不出来」。
                "BROWSER".into(),
                // UPDATER 与 NETWORK_MAP 是 2026-12-08 补的，原因与 BROWSER 同类：
                //
                // 读 seq2 的服务器列表状态时，桌面被 BROWSER 与 UPDATER 两个窗口挡着，
                // 点 `TabBarItem-NETWORK_MAP` 完全没反应（点击落在被遮住的区域）。
                // 要先把那两个窗口关掉 —— 而 `app_close` 走的是**同一份白名单**，
                // 于是 `{"do":"app_close","app":"UPDATER"}` 直接被入队校验拒掉：
                // 「应用不在允许列表：BROWSER」。
                //
                // 这不是「多给一个应用的权限」，是**没有它就连清理桌面都做不到**。
                // 白名单漏一个应用，表现不是「不许用」，是「某类流程整条走不通」。
                "UPDATER".into(),
                "NETWORK_MAP".into(),
            ],
        }
    }
}

impl GuardPolicy {
    /// G1：终端命令是否被拒绝。只看第一个词，忽略大小写。
    pub fn denied_terminal(&self, cmd: &str) -> Option<String> {
        let normalized = cmd.trim().to_lowercase();
        let first = normalized.split_whitespace().next().unwrap_or("");
        self.deny_terminal
            .iter()
            .find(|w| first == w.to_lowercase() || normalized == w.to_lowercase())
            .cloned()
    }

    /// G2 + G3：要输入的文字是否危险。
    /// `recent` 是最近三步页面上看到的文字。
    pub fn dangerous_typing(&self, text: &str, recent: &[String]) -> Option<&'static str> {
        let normalized = text.trim().to_lowercase();
        if normalized.is_empty() {
            return None;
        }
        // G2
        for w in &self.danger_words {
            if normalized.contains(&w.to_lowercase()) {
                return Some("G2");
            }
        }
        // G3：单独的确认词，且最近输出里有告警字样
        let is_confirm = self
            .confirm_words
            .iter()
            .any(|w| normalized == w.to_lowercase());
        if is_confirm {
            let haystack = recent.join(" ").to_lowercase();
            if self
                .warning_words
                .iter()
                .any(|w| haystack.contains(&w.to_lowercase()))
            {
                return Some("G3");
            }
        }
        None
    }

    pub fn app_allowed(&self, app: &str) -> bool {
        self.allowed_apps
            .iter()
            .any(|a| a.eq_ignore_ascii_case(app.trim()))
    }
}

// ---------------------------------------------------------------------------
// 节点 ↔ 服务器 消息
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum NodeMsg {
    #[serde(rename_all = "camelCase")]
    Hello {
        node_id: String,
        version: String,
        policy_version: u32,
    },
    #[serde(rename_all = "camelCase")]
    Beat {
        at: i64,
        snapshots: Vec<Snapshot>,
    },
    Claim,
    #[serde(rename_all = "camelCase")]
    Progress {
        task_id: String,
        step: u32,
        note: String,
        #[serde(default)]
        evidence: Vec<Evidence>,
    },
    #[serde(rename_all = "camelCase")]
    Receipt {
        task_id: String,
        state: TaskState,
        result: Value,
        #[serde(default)]
        evidence: Vec<Evidence>,
        /// 节点本地的回执序号，服务器用它在 ack 里确认。
        seq: i64,
    },
    #[serde(rename_all = "camelCase")]
    Guard {
        level: String,
        rule: String,
        #[serde(default)]
        task_id: Option<String>,
        #[serde(default)]
        account: Option<String>,
        detail: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// 对 claim 的应答。
    #[serde(rename_all = "camelCase")]
    Task {
        #[serde(default)]
        task: Option<Task>,
        /// 这个账号此刻是否被冻结（`read_only`）。
        ///
        /// **为什么由服务器下发，而不是节点自己查**：节点只认识 `envId`，
        /// 不持有账号表；冻结状态是管理员在服务器上改的，节点看不到。
        ///
        /// **为什么必须下发**（2026-12-07 实测发现的缺口）：
        /// 节点侧 `guard.check(action, frozen)` 的第二个参数原来**写死成 `false`**，
        /// 因为 `Task` 结构里没有这个字段、消息里也不带。
        /// 结果 G4 在节点侧永远不触发 —— 服务器侧 `validate_task` 虽然会拦，
        /// 但那是在**入队时**判的。如果账号是在任务入队之后才被冻结，
        /// 这条任务照样会跑到浏览器上执行写操作。冻结形同虚设。
        ///
        /// 默认 `false` 是为了向后兼容：老节点不认这个字段时行为不变，
        /// 但新节点会真正执行 G4。
        #[serde(default)]
        frozen: bool,
    },
    #[serde(rename_all = "camelCase")]
    Control {
        op: String,
        #[serde(default)]
        task_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Policy { policy: GuardPolicy },
    #[serde(rename_all = "camelCase")]
    Ack { seq: i64 },
    #[serde(rename_all = "camelCase")]
    Error { message: String },
}

// ---------------------------------------------------------------------------
// 工具
// ---------------------------------------------------------------------------

/// 粗略估算 token 数：中文按字符算，英文按四字符一个。只用于「输入太长直接拒绝」。
pub fn approx_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut other = 0usize;
    for ch in text.chars() {
        if ch as u32 >= 0x2E80 {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other / 4 + 1
}

/// 单个动作是否踩到策略红线（G1 终端黑名单、应用白名单、扩展工作流封闭清单、等待上限）。
///
/// 任务与脚本共用这一份：以前只有任务校验，脚本里的 `restore` 要靠节点执行到那一步才被
/// 护栏拦下——部署时少拷一个文件之类的错，能一路跑到任务跑起来才发现。
pub fn check_action(action: &Action, policy: &GuardPolicy) -> Result<(), String> {
    match action {
        Action::TerminalCmd { cmd } if policy.denied_terminal(cmd).is_some() => {
            return Err(format!("终端命令被禁止：{cmd}"));
        }
        Action::AppOpen { app } | Action::AppClose { app } if !policy.app_allowed(app) => {
            return Err(format!("应用不在允许列表：{app}"));
        }
        Action::ExtTrigger { kind } if !Action::EXT_TRIGGERS.contains(&kind.as_str()) => {
            return Err(format!("未知的扩展工作流：{kind}"));
        }
        Action::Wait { ms } if *ms > 60_000 => return Err("等待时间超过 60 秒".into()),
        // `reload_page` 的等待也受 60 秒上限约束 —— 它内部 `.min(60_000)`，
        // 所以这里只需挡「明显写错的超大值」。
        Action::ReloadPage { wait_ms: Some(ms) } if *ms > 60_000 => {
            return Err(format!(
                "刷新后等待超过 60 秒：{ms}。\n\
                 60 秒后还没进游戏，多等也不会好 —— 那是真故障，\
                 应该报错让人查，而不是继续挂着。"
            ));
        }
        Action::UiPressKey { key } if !Action::PRESS_KEYS.contains(&key.as_str()) => {
            return Err(format!(
                "不允许按这个键：{key}（只认 {}）",
                Action::PRESS_KEYS.join(" / ")
            ));
        }
        Action::PostMessage { kind, .. }
            if !Action::POST_MESSAGE_TYPES.contains(&kind.as_str()) =>
        {
            return Err(format!(
                "不允许发这条消息：{kind}（只认 {}）。\n\
                 这是封闭清单：放开任意 type 等于给脚本一个能触发扩展任何内部逻辑的口子。",
                Action::POST_MESSAGE_TYPES.join(" / ")
            ));
        }
        // **`assert` 必须真的断言点什么。**
        //
        // 2026-12-11 加。理由是这条动作的存在意义就是「防假成功」，
        // 而一个既没 `notEmpty` 也没 `equals` 的断言什么都不会检查 ——
        // 它会让剧本看起来「有验证」，实际和没写一样。
        //
        // 这类空转比没写更糟：读剧本的人以为这条已经验过了。
        Action::Assert {
            not_empty,
            equals,
            why,
            field,
            ..
        } => {
            if !*not_empty && equals.is_none() {
                return Err(format!(
                    "`assert {field}` 既没有 `notEmpty` 也没有 `equals` —— \
                     它不会检查任何东西。\n\
                     空转的断言比没有断言更糟：读剧本的人会以为这条验过了。"
                ));
            }
            if why.trim().is_empty() {
                return Err(format!(
                    "`assert {field}` 缺 `why`。\n\
                     断言失败时那条报错是**唯一**的线索，不写代价的话\
                     改脚本的人不知道这步卡住意味着什么。"
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// 校验任务的动作与账号模式是否合法。服务器入队前和节点执行前都会调用。
pub fn validate_task(
    task: &Task,
    policy: &GuardPolicy,
    account_frozen: bool,
) -> Result<(), String> {
    if task.actions.is_empty() {
        return Err("任务没有任何动作".into());
    }
    if task.too_long(policy.max_actions_per_task) {
        return Err(format!(
            "动作数 {} 超过上限 {}",
            task.actions.len(),
            policy.max_actions_per_task.min(task.max_actions)
        ));
    }
    for a in &task.actions {
        check_action(a, policy)?;
        if account_frozen && !a.is_observation() {
            return Err(format!("账号已冻结，不允许动作 {}", a.name()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 脚本
// ---------------------------------------------------------------------------

/// 脚本文件的扩展名。节点执行器只会拼 `<名字>.json`。
pub const PLAYBOOK_EXT: &str = "json";

/// 从文件名取脚本名（去掉 `.json`），只认这一个扩展名，大小写不敏感。
///
/// 服务器列名字给总管看、节点展开脚本，两边必须用同一套规则：服务器多列一个
/// `.yaml`，总管就会派一个节点根本读不到的脚本，跑起来是「跳过 N 步」而不是报错。
pub fn playbook_stem(file_name: &str) -> Option<&str> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if stem.is_empty() || !ext.eq_ignore_ascii_case(PLAYBOOK_EXT) {
        return None;
    }
    Some(stem)
}

/// 一份脚本文件解析出来的全部内容。
///
/// 脚本文件有两种写法，都认：
///
/// ```json
/// [{"do":"observe_status"}]                                  // 裸动作数组（老写法）
/// {"note":"...","pending":["__cor3X"],"steps":[{...}]}       // 带备注与待核实清单
/// ```
///
/// 为什么要有第二种：JSON 没有注释，而脚本库最需要写下来的恰恰是「这些函数名
/// 我没在真实环境验过」。写进 `note` 与 `pending` 之后，`--check` 会把它打出来，
/// 服务器也不会把它派给总管——**没核实过的东西不该自己跑到六个真号上去**。
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybookFile {
    /// 写给人看的备注：这份脚本从哪来、哪里不确定、启用前要做什么。
    pub note: Option<String>,
    /// 待现场核实的函数名（`__cor3*`）。非空 = 这份脚本还没验过，总管不派。
    pub pending: Vec<String>,
    /// 参数默认值。调用方没给的 `${名字}` 用这里补上。
    ///
    /// ## 为什么需要它（2026-12-10 实测）
    ///
    /// `fill_args` 的规则是「取不到参数就整步跳过」—— 那个设计本身没问题，
    /// 一份脚本能当两份用。但它有个致命后果：
    ///
    /// 总管派任务时往往只写 `{"do":"playbook","name":"mainline-hack"}`
    /// 不带 args。于是 `${serverId}` 取不到，**12 步全跳过**，
    /// 任务报 done 而一步都没跑。面板上显示成：
    ///
    /// > mainline-hack（seq1、seq5）连续 3 次在跳：12 步全跳过
    ///
    /// 而错误信息说「多半是总管没把 ${参数} 填进 args」—— 那是在让读日志的人
    /// 去猜到底填什么。主线服务器 id 是固定的（RM7-E1L2CT 永远是那一串 UUID），
    /// 完全没有「每次都得现给」的理由。
    ///
    /// 有了 `defaults`，脚本可以说「你不给就按这个来」，
    /// 同时保留「给了就覆盖」的灵活性。
    pub defaults: serde_json::Map<String, Value>,
    /// 展开后的动作序列。
    pub steps: Vec<Action>,
}

impl PlaybookFile {
    /// 没有任何待核实的函数名，才算「可以交给总管」。
    pub fn is_verified(&self) -> bool {
        self.pending.is_empty()
    }
}

/// `pending` 里最多写几个名字。再多就不是「几处不确定」，是整份脚本都没底。
pub const PENDING_MAX: usize = 16;
/// `note` 最多留几个字符（按字符算）。备注是给人看的，不是写论文。
pub const NOTE_MAX_CHARS: usize = 400;

/// 解析一份脚本正文（`playbooks/<名字>.json` 的全部内容），顺便按动作表校验。
///
/// 纯字符串处理：目录怎么遍历、报错怎么打由调用方决定，服务器测试与节点自检因此共用同一套规则。
///
/// 拒绝的这些情况，都是「不拦就会跑起来才发现」的：
/// - 解析失败 / 空脚本 —— 部署时少拷、拷坏，只会在跑任务时变成「脚本一步都没跑」；
/// - 踩到动作红线（`restore`、不在白名单的应用、未知扩展工作流、等待超 60 秒）；
/// - 脚本里再套脚本：执行器没有递归深度上限，脚本 A 调 A 会一直转，只能等任务超时回收；
/// - 步骤多到离谱（> 60）：护栏按任务算的上限是 60 个动作，脚本展开后直接超标；
/// - `pending` 里写了不像函数名的东西、或者写了一个根本没有步骤去调用的名字
///   （那种备注会一直挂着，让人以为「还没验过」，其实早就验过了）。
pub fn parse_playbook(raw: &str, policy: &GuardPolicy) -> Result<PlaybookFile, String> {
    let value: Value = serde_json::from_str(raw).map_err(|e| format!("解析失败：{e}"))?;
    let (note, pending, steps_value, defaults_value) = split_playbook(value)?;
    let steps = validate_steps(steps_value, policy)?;
    check_pending(&pending, &steps)?;

    let note = note.map(|n| n.chars().take(NOTE_MAX_CHARS).collect::<String>());
    // defaults 的键必须是合法参数名（只允许字母数字下划线），
    // 否则 `fill_args` 里拼 `${名字}` 会拼出认不出的东西。
    let defaults = match defaults_value {
        Value::Null => serde_json::Map::new(),
        Value::Object(m) => {
            for k in m.keys() {
                if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err(format!(
                        "defaults 里的参数名不合法：{k}（只允许字母、数字、下划线）"
                    ));
                }
            }
            m
        }
        _ => unreachable!("split_playbook 已经保证是对象或 null"),
    };
    Ok(PlaybookFile {
        note,
        pending,
        defaults,
        steps,
    })
}

/// 只取动作序列的旧入口。执行器与 `--check` 走的都是这条，行为与以前完全一致。
pub fn validate_playbook(raw: &str, policy: &GuardPolicy) -> Result<Vec<Action>, String> {
    parse_playbook(raw, policy).map(|f| f.steps)
}

/// 把两种写法拆成「备注 / 待核实 / 动作数组」三份。
///
/// 手写 `Value` 而不是 `#[serde(untagged)]`：untagged 认不出来时只会说
/// 「data did not match any variant」，脚本里少个括号也看不出是哪一条——这个仓库的
/// 报错是要能直接照着改的。
fn split_playbook(value: Value) -> Result<(Option<String>, Vec<String>, Value, Value), String> {
    let Value::Object(mut map) = value else {
        if value.is_array() {
            return Ok((None, Vec::new(), value, Value::Null));
        }
        return Err("脚本必须是动作数组，或 {note, pending, steps} 对象".into());
    };

    let steps = map
        .remove("steps")
        .ok_or("脚本是对象形式，但缺少 steps（要写 {\"steps\":[…] }；裸动作数组也可以）")?;

    let note = match map.remove("note") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Some(_) => return Err("note 必须是字符串".into()),
    };

    let pending = match map.remove("pending") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(items)) => {
            if items.len() > PENDING_MAX {
                return Err(format!(
                    "pending 里有 {} 个名字，超过上限 {PENDING_MAX}：那不是几处不确定，是整份脚本都没底",
                    items.len()
                ));
            }
            let mut out: Vec<String> = vec![];
            for it in items {
                let Value::String(s) = it else {
                    return Err("pending 只能是函数名字符串".into());
                };
                let s = s.trim().to_string();
                if s.is_empty() {
                    return Err("pending 里有空字符串".into());
                }
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            out
        }
        Some(_) => return Err("pending 必须是字符串数组".into()),
    };

    // `defaults`：参数默认值。调用方没给的 `${名字}` 用它补上。
    //
    // 为什么需要：`fill_args` 的规则是「取不到参数就整步跳过」。
    // 总管派任务时往往只写 `{"do":"playbook","name":"mainline-hack"}` 不带 args，
    // 于是 `${serverId}` 全取不到、**12 步全跳过**，任务报 done 而一步没跑。
    //
    // 而主线服务器 id 是固定的，没有「每次都得现给」的理由。
    let defaults = match map.remove("defaults") {
        None | Some(Value::Null) => Value::Null,
        Some(v @ Value::Object(_)) => v,
        Some(_) => return Err("defaults 必须是对象（{\"参数名\": 值}）".into()),
    };

    if let Some(extra) = map.keys().next() {
        return Err(format!(
            "脚本里有认不出的字段：{extra}（只认 note / pending / steps / defaults）"
        ));
    }
    Ok((note, pending, steps, defaults))
}

fn validate_steps(value: Value, policy: &GuardPolicy) -> Result<Vec<Action>, String> {
    let steps: Vec<Action> = serde_json::from_value(value).map_err(|e| format!("解析失败：{e}"))?;
    if steps.is_empty() {
        return Err("脚本里一步都没有".into());
    }
    if steps.len() > policy.max_actions_per_task as usize {
        return Err(format!(
            "{} 步，超过单任务动作上限 {}",
            steps.len(),
            policy.max_actions_per_task
        ));
    }
    for (i, step) in steps.iter().enumerate() {
        if let Action::Playbook { name: inner, .. } = step {
            return Err(format!(
                "第 {i} 步又调用脚本 {inner}：脚本不许套脚本（执行器没有递归上限）"
            ));
        }
        // 参数个数按**声明**数：占位符也算给了一个，因为 `fill_args` 会在调用时填上；
        // 没填上的步骤会被整步跳过，那是另一种情况，不该在这里报。
        if let Action::HelperCall { func, args, .. } = step {
            Action::check_helper_args(func, args).map_err(|e| format!("第 {i} 步：{e}"))?;
        }
        check_action(step, policy).map_err(|e| format!("第 {i} 步：{e}"))?;
    }
    Ok(steps)
}

/// `pending` 里每一项都得「说得清是哪一类未核实」，且「真有对应步骤」。
///
/// 两种前缀：
/// - `__cor3` 开头 —— 扩展函数名没在真实环境核对过。要求**真有 `helper_call` 在调它**，
///   否则备注会过期：验完函数、脚本改好了，却忘了删名字，那份脚本永远停在「待核实」，
///   总管永远不派它，而没人知道为什么。
/// - `ui:` 开头 —— **界面流程没验证过**（点某处会不会真的跳、某个页面的选择器是什么、
///   装完要不要二次确认）。这类脚本用的是通用动作（`ui_click`/`ui_type`/`ui_press_key`），
///   没有任何 `helper_call` 可以「对应」，所以不能套用上面那条「必须被调用」的规则。
///
/// 为什么非加 `ui:` 不可：2026-12-07 之前这个机制只认 `__cor3*`，于是主线推进脚本
/// （seq2 升 3.01→3.02 那套）**根本写不进脚本库** —— 它的问题不是函数名没核实，
/// 是「回车之后会发生什么没人见过」。硬塞个假函数名进去会被这里拒掉，
/// 结果就是这份脚本只能躺在 `docs/UI-GUIDE.md` 里当笔记，永远进不了可派清单。
/// 一个只能表达「函数名没核实」的机制，会让整类缺口被藏起来。
fn check_pending(pending: &[String], steps: &[Action]) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }

    /// `ui:` 后面至少要有点内容，光写 `ui:` 等于没写。
    const UI_PREFIX: &str = "ui:";
    const UI_MIN_REST: usize = 3;

    let called: Vec<&str> = steps
        .iter()
        .filter_map(|s| match s {
            Action::HelperCall { func, .. } => Some(func.as_str()),
            _ => None,
        })
        .collect();

    for name in pending {
        if let Some(rest) = name.strip_prefix(UI_PREFIX) {
            if rest.trim().chars().count() < UI_MIN_REST {
                return Err(format!(
                    "pending 里有一条界面待核实项写得太短：{name}（`ui:` 后面要写清楚是哪个流程，\
                     否则过几天没人知道要验什么）"
                ));
            }
            // `ui:` 项不要求「有步骤对应」——它描述的是一次尚未执行过的流程，
            // 正是这条脚本能不能派出去的全部理由。
            continue;
        }
        if !name.starts_with("__cor3") {
            return Err(format!(
                "pending 里的 {name} 不像函数名，也不是界面待核实项：\
                 两种写法——`__cor3Xxx`（扩展函数没核实）或 `ui:某流程`（界面流程没验证）"
            ));
        }
        if !called.contains(&name.as_str()) {
            return Err(format!(
                "pending 里的 {name} 没有任何一步在调用它——核实完就删掉，别留着让整份脚本一直「待核实」"
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 回执里的参数快照
// ---------------------------------------------------------------------------

/// 一份参数快照最多留几个键。再多也没人看，还会把回执撑大。
pub const ARGS_SNAPSHOT_KEYS: usize = 16;
/// 单个字符串值最多留几个字符（按字符算，不按字节，中文不会被劈开）。
pub const ARGS_SNAPSHOT_CHARS: usize = 64;
/// 数组最多留几项。
pub const ARGS_SNAPSHOT_ITEMS: usize = 4;
/// 嵌套深到这个层数就整段折叠成一句话，不再往里走。
const ARGS_SNAPSHOT_DEPTH: usize = 2;

/// 把「脚本实际收到的 args」压成一份可以安全写进回执的快照。
///
/// 为什么要有这个：一份脚本连着三轮在跳，只看得到 `skipped: 2`，
/// 分不清是总管**没写** `jobId`、写成了 `jobID`、还是写了空串——三种在库里长得一模一样。
/// 把 args 带上，就能一路对到「总管到底给了什么」。
///
/// 三条硬要求，缺一条这份快照就不能进回执：
/// 1. **按 key 排序**：两次同样的输入必须给出逐字节相同的快照，否则测试与 diff 都在抖；
/// 2. **截断**：键数、字符串长度、数组项数都有上限，嵌套过深直接折叠；
/// 3. **不含令牌**：key 名像密钥的整条打码，值以 `sk-` / `Bearer ` / `eyJ` 等开头的也打码。
///    节点侧写这份快照时打一次码，服务器侧落库前再打一次——回执是外部输入，不能只信一次。
pub fn args_snapshot(args: &Value) -> Value {
    match args {
        Value::Null => json!({}),
        v => snap(v, 0),
    }
}

fn snap(v: &Value, depth: usize) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::Bool(b) => json!(b),
        Value::Number(n) => json!(n),
        Value::String(s) => json!(snap_string(s)),
        Value::Array(a) => {
            if depth >= ARGS_SNAPSHOT_DEPTH {
                return json!(format!("[{} 项]", a.len()));
            }
            let mut out: Vec<Value> = a
                .iter()
                .take(ARGS_SNAPSHOT_ITEMS)
                .map(|x| snap(x, depth + 1))
                .collect();
            if a.len() > ARGS_SNAPSHOT_ITEMS {
                out.push(json!(format!("…还有 {} 项", a.len() - ARGS_SNAPSHOT_ITEMS)));
            }
            Value::Array(out)
        }
        Value::Object(m) => {
            if depth >= ARGS_SNAPSHOT_DEPTH {
                return json!(format!("{{{} 个键}}", m.len()));
            }
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            let mut dropped = 0usize;
            for k in keys {
                if out.len() >= ARGS_SNAPSHOT_KEYS {
                    dropped += 1;
                    continue;
                }
                if looks_like_secret_key(k) {
                    // 键名本身就是结论（「总管给了 token」），所以名字留着、值打码
                    out.insert(k.clone(), json!("***"));
                    continue;
                }
                out.insert(k.clone(), snap(&m[k], depth + 1));
            }
            if dropped > 0 {
                out.insert("…".into(), json!(format!("还有 {dropped} 个键")));
            }
            Value::Object(out)
        }
    }
}

fn snap_string(s: &str) -> String {
    if looks_like_secret_value(s) {
        return "***".into();
    }
    let n = s.chars().count();
    if n > ARGS_SNAPSHOT_CHARS {
        let head: String = s.chars().take(ARGS_SNAPSHOT_CHARS).collect();
        return format!("{head}…");
    }
    s.to_string()
}

fn looks_like_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    const BAD: [&str; 9] = [
        "token",
        "secret",
        "passwd",
        "password",
        "cookie",
        "authorization",
        "apikey",
        "api_key",
        "credential",
    ];
    BAD.iter().any(|b| k.contains(b))
}

/// 值的形状像令牌就打码。只认几个明确的前缀，不按「够长就算」——
/// 单号、名字、URL 也可能很长，误杀会让这份快照失去诊断价值。
fn looks_like_secret_value(s: &str) -> bool {
    let t = s.trim();
    const PREFIXES: [&str; 7] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "Bearer ",
        "eyJ",
    ];
    PREFIXES.iter().any(|p| t.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_roundtrip() {
        let a = Action::TerminalCmd {
            cmd: "daily".into(),
        };
        let j = serde_json::to_value(&a).unwrap();
        assert_eq!(j["do"], "terminal_cmd");
        assert_eq!(j["cmd"], "daily");
        let back: Action = serde_json::from_value(j).unwrap();
        assert_eq!(a, back);
    }

    #[test]
    fn helper_call_uses_fn_key() {
        let a = Action::HelperCall {
            func: "__cor3RefreshAllMarketsSequential".into(),
            args: Value::Null,
            wait_for: None,
            wait_ms: None,
            allow_error: None,
        };
        let j = serde_json::to_value(&a).unwrap();
        assert_eq!(j["fn"], "__cor3RefreshAllMarketsSequential");
    }

    #[test]
    fn terminal_blacklist_only_restore() {
        let p = GuardPolicy::default();
        assert!(p.denied_terminal("restore").is_some());
        assert!(p.denied_terminal("  RESTORE ").is_some());
        assert!(p.denied_terminal("restore now").is_some());
        assert!(p.denied_terminal("status").is_none());
        assert!(p.denied_terminal("connect 1.2.3.4").is_none());
        assert!(p.denied_terminal("whatever-new-command").is_none());
    }

    /// `ui_press_key` 只能按封闭清单里的键。
    ///
    /// 这是登录态的防线：`F5` 刷新会让游戏重走授权（G10 已经在禁导航），
    /// `F12` 不该被脚本打开调试器。
    ///
    /// **`Backspace` 是 2026-12-07 从「拒绝」挪到「允许」的，这条改动有代价。**
    /// 原先它被拒，理由写的是「实测游戏内浏览器地址栏只吃字符输入，删除键完全没反应」。
    /// 那句话是错的：`Backspace` 根本没进白名单，脚本从来没有删除能力，
    /// 于是地址栏里已有的内容清不掉，只会越堆越长（`CORIEcorietech.coriecoretech.corie`）。
    /// 用户手动按两下退格就删干净了 —— 我把「工具做不到」写成了「游戏不让做」。
    #[test]
    fn ui_press_key_is_a_closed_set() {
        let p = GuardPolicy::default();
        for k in ["Enter", "Tab", "Escape", "Space", "Backspace"] {
            assert!(
                check_action(&Action::UiPressKey { key: k.into() }, &p).is_ok(),
                "{k} 应当允许"
            );
        }
        for k in ["F5", "F12", "F11", "Delete", "enter", "", "Control+W"] {
            assert!(
                check_action(&Action::UiPressKey { key: k.into() }, &p).is_err(),
                "{k} 不该被允许（刷新/调试器都是坑，大小写也不放宽）"
            );
        }
        // 错误信息要把可选值列出来，否则写脚本的人只能试
        let err = check_action(&Action::UiPressKey { key: "F5".into() }, &p).unwrap_err();
        assert!(err.contains("Enter"), "错误信息里应当列出可选键：{err}");
    }

    /// 清空输入框必须有路可走。
    ///
    /// 这条钉的是「工具能力缺口伪装成游戏限制」这一类错误：
    /// 2026-12-07 之前 `Backspace` 不在白名单里，脚本清不掉地址栏已有内容，
    /// 我据此写下「地址栏删不掉」的结论并写进文档 —— 而用户手动按两下就删了。
    ///
    /// 断言方向刻意反过来：**`Backspace` 必须在允许清单里**，
    /// 谁把它删掉，这条就会红，提醒他先想清楚「是游戏不让删，还是我们没这个能力」。
    #[test]
    fn backspace_must_stay_available_for_clearing_inputs() {
        let p = GuardPolicy::default();
        assert!(
            Action::PRESS_KEYS.contains(&"Backspace"),
            "Backspace 被移出白名单了。清空输入框靠它 —— \
             删之前先确认：是游戏真的不处理删除键，还是我们又把自己的能力缺口当成了游戏限制？"
        );
        assert!(
            check_action(
                &Action::UiPressKey {
                    key: "Backspace".into()
                },
                &p
            )
            .is_ok(),
            "Backspace 应当能过校验"
        );
    }

    #[test]
    fn typing_danger_and_confirm() {
        let p = GuardPolicy::default();
        assert_eq!(p.dangerous_typing("restore", &[]), Some("G2"));
        assert_eq!(
            p.dangerous_typing("y", &["WARNING: 此操作将永久删除".into()]),
            Some("G3")
        );
        // 没有告警上下文时，单个 y 是允许的（例如回答普通提问）
        assert_eq!(p.dangerous_typing("y", &["任务完成".into()]), None);
        assert_eq!(p.dangerous_typing("Chris", &[]), None);
    }

    #[test]
    fn task_validation() {
        let p = GuardPolicy::default();
        let mut t = Task {
            id: "t1".into(),
            request_key: "k".into(),
            account: "seq1".into(),
            kind: TaskKind::Daily,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        assert!(validate_task(&t, &p, false).is_ok());
        assert!(validate_task(&t, &p, true).is_ok()); // 观察动作在冻结时也允许

        t.actions.push(Action::TerminalCmd {
            cmd: "restore".into(),
        });
        assert!(validate_task(&t, &p, false).is_err());
    }

    #[test]
    fn message_wire_format() {
        let m = NodeMsg::Beat {
            at: 1,
            snapshots: vec![],
        };
        let j = serde_json::to_value(&m).unwrap();
        assert_eq!(j["t"], "beat");
        let t = ServerMsg::Ack { seq: 7 };
        assert_eq!(serde_json::to_value(&t).unwrap()["t"], "ack");
    }

    #[test]
    fn fill_args_keeps_placeholder_type() {
        let a = Action::HelperCall {
            func: "__cor3AutoJobTake".into(),
            args: serde_json::json!(["${jobId}"]),
            wait_for: None,
            wait_ms: None,
            allow_error: None,
        };
        let out = fill_args(&a, &serde_json::json!({ "jobId": 42 }))
            .unwrap()
            .unwrap();
        match out {
            Action::HelperCall { args, .. } => assert_eq!(args, serde_json::json!([42])),
            other => panic!("动作变了：{other:?}"),
        }
    }

    #[test]
    fn fill_args_interpolates_text() {
        let a = Action::UiType {
            selector: "#search".into(),
            text: "接 ${jobId} 这一单".into(),
        };
        let out = fill_args(&a, &serde_json::json!({ "jobId": "J-9" }))
            .unwrap()
            .unwrap();
        assert_eq!(
            out,
            Action::UiType {
                selector: "#search".into(),
                text: "接 J-9 这一单".into()
            }
        );
    }

    /// 缺参数时整步跳过，而不是把 `${jobId}` 原样送进页面。
    #[test]
    fn fill_args_skips_step_without_arg() {
        let a = Action::HelperCall {
            func: "__cor3AutoJobTake".into(),
            args: serde_json::json!(["${jobId}"]),
            wait_for: None,
            wait_ms: None,
            allow_error: None,
        };
        assert!(fill_args(&a, &serde_json::json!({})).unwrap().is_none());
        assert!(fill_args(&a, &Value::Null).unwrap().is_none());
    }

    /// 没有占位符的步骤必须原样保留，不能被拼坏。
    #[test]
    fn fill_args_leaves_plain_action_alone() {
        let a = Action::TerminalCmd {
            cmd: "daily".into(),
        };
        assert_eq!(
            fill_args(&a, &serde_json::json!({"x": 1})).unwrap(),
            Some(a.clone())
        );
        // 没闭合的 `${` 当普通文字
        let b = Action::UiType {
            selector: "#a".into(),
            text: "价格 ${100".into(),
        };
        assert_eq!(fill_args(&b, &Value::Null).unwrap(), Some(b));
    }

    // --- 脚本校验 ---------------------------------------------------------

    fn policy() -> GuardPolicy {
        GuardPolicy::default()
    }

    /// 脚本名的规则：只有 `.json` 算脚本，大小写不敏感的只是扩展名。
    ///
    /// 服务器拿它列名字给总管，节点拿它判断「这个文件要不要当脚本读」，
    /// 两边必须一模一样，否则就会出现「总管看得到、节点跑不了」。
    #[test]
    fn playbook_stem_takes_only_json() {
        assert_eq!(playbook_stem("daily-ops.json"), Some("daily-ops"));
        assert_eq!(playbook_stem("market.JSON"), Some("market"));
        assert_eq!(playbook_stem("with.dot.json"), Some("with.dot"));
        assert_eq!(playbook_stem("notes.md"), None);
        assert_eq!(playbook_stem("legacy.yaml"), None);
        assert_eq!(playbook_stem("noext"), None);
        assert_eq!(playbook_stem(".json"), None, "只有扩展名没有名字的不算");
    }

    #[test]
    fn playbook_accepts_real_shaped_script() {
        // 参数形状按 2026-12-06 核对到的真实签名：`__cor3AutoJobTake(marketId, jobId)`。
        // 老版本这里写的是单参 `["${jobId}"]`——那是错的，单号会被塞进 marketId 的位置。
        let raw = r#"[
            {"do":"observe_status"},
            {"do":"ext_trigger","kind":"refresh_markets"},
            {"do":"wait","ms":20000},
            {"do":"helper_call","fn":"__cor3AutoJobTake","args":["019d3ea4-85bd-7389-904d-8f7c85841134","${jobId}"]}
        ]"#;
        let steps = validate_playbook(raw, &policy()).expect("合法脚本不该被拒");
        assert_eq!(steps.len(), 4);
        // 解析出来的就是执行器要跑的东西，参数占位原样留着等调用方填
        match &steps[3] {
            Action::HelperCall { args, .. } => assert_eq!(
                args,
                &serde_json::json!(["019d3ea4-85bd-7389-904d-8f7c85841134", "${jobId}"])
            ),
            other => panic!("动作变了：{other:?}"),
        }
    }

    /// 白名单必须覆盖任务栏上真实存在的应用。
    ///
    /// **这条守的是一个被漏掉过两次的漏洞。**
    ///
    /// 2026-12-07 漏了 `BROWSER`：`UI-GUIDE` 把「游戏内 Browser 访问 corietech.corie」
    /// 写成主线入口，而白名单里没有它 —— 任何照文档写的脚本都会在第 0 步被
    /// 「应用不在允许列表：BROWSER」拒掉，连试都试不了。
    ///
    /// 2026-12-08 又漏了 `UPDATER` 与 `NETWORK_MAP`：要读服务器列表得先关掉挡路的窗口，
    /// 而 `app_close` 走的是**同一份白名单**，于是连「把桌面清干净」都做不到。
    ///
    /// 这两次的表现都不是「不许用某个应用」，而是**整条流程走不通**，
    /// 而报错落在第一步、看着像配置写错。所以用测试把「任务栏上的应用」钉住。
    ///
    /// 清单来自 2026-12-08 在 seq2 上实测的 `ui_components`：
    /// `TabBarItem-BROWSER` / `RADIO` / `WEATHER` / `NETWORK_MAP` / `CODEX` /
    /// `DISK_READER` / `MESSENGER` / `UPDATER` / `NOTEBOOK` / `TERMINAL` / `EXPEDITIONS`。
    ///
    /// **不要求全部进白名单** —— 有些应用（RADIO / WEATHER / NOTEBOOK）主线用不到，
    /// 不开也无所谓。这里只钉住「主线真正需要的那几个」，避免清单膨胀成摆设。
    #[test]
    fn allowed_apps_covers_what_the_mainline_needs() {
        let p = GuardPolicy::default();
        // 每一项都附上「为什么需要它」——以后要删的时候能看出代价
        for (app, why) in [
            ("TERMINAL", "终端命令、update reader、daily"),
            ("GAME_CENTER", "Daily Ops 入口"),
            ("MESSENGER", "与 Aurana / Chris 对话推主线"),
            ("LOADOUT", "装备软件（Cypher+ / Porter-lite）"),
            ("MARKET", "接单与买软件"),
            ("BROWSER", "游戏内浏览器，访问 corietech.corie 等站点"),
            ("UPDATER", "更新器：读版本、关掉挡路窗口"),
            ("NETWORK_MAP", "服务器列表 —— 市场能不能用就靠它"),
        ] {
            assert!(
                p.app_allowed(app),
                "{app} 不在白名单里（{why}）。\n\
                 白名单漏一个应用，表现不是「不许用」，是「某类流程整条走不通」，\
                 而报错落在第一步、看着像配置写错。"
            );
        }

        // 反过来：编造的应用名必须被拒，别把白名单做成了「什么都放行」
        assert!(!p.app_allowed("客服中心"));
        assert!(!p.app_allowed("MALWARE"));
        assert!(!p.app_allowed(""));
    }

    /// 脚本里写 `restore` 必须在部署/自检时就报出来，而不是等节点跑到那一步。
    #[test]
    fn playbook_rejects_red_line_actions() {
        let cases = [
            (
                r#"[{"do":"terminal_cmd","cmd":"restore"}]"#,
                "终端命令被禁止",
            ),
            (
                r#"[{"do":"app_open","app":"客服中心"}]"#,
                "应用不在允许列表",
            ),
            (
                r#"[{"do":"ext_trigger","kind":"auto_everything"}]"#,
                "未知的扩展工作流",
            ),
            (r#"[{"do":"wait","ms":90000}]"#, "等待时间超过"),
        ];
        for (raw, want) in cases {
            let err = validate_playbook(raw, &policy()).unwrap_err();
            assert!(err.contains(want), "{raw} 的错误信息不对：{err}");
        }
    }

    #[test]
    fn playbook_rejects_empty_broken_and_nested() {
        assert!(validate_playbook("[]", &policy())
            .unwrap_err()
            .contains("一步都没有"));
        assert!(validate_playbook("不是 JSON", &policy())
            .unwrap_err()
            .contains("解析失败"));
        // 名字写错也会落到「解析失败」，这是封闭动作表的正常代价
        assert!(validate_playbook(r#"[{"do":"click_stuff"}]"#, &policy()).is_err());

        let nested = r#"[{"do":"playbook","name":"daily-ops"}]"#;
        let err = validate_playbook(nested, &policy()).unwrap_err();
        assert!(err.contains("脚本不许套脚本"), "实际：{err}");
    }

    /// 超长脚本也拒：护栏按任务算的上限是 60 个动作，脚本展开后不能偷偷超标。
    #[test]
    fn playbook_rejects_too_many_steps() {
        let one = r#"{"do":"observe_status"}"#;
        let raw = format!("[{}]", vec![one; 61].join(","));
        let err = validate_playbook(&raw, &policy()).unwrap_err();
        assert!(err.contains("超过单任务动作上限"), "实际：{err}");
    }

    // ---- 脚本文件：备注与「待现场核实」 ----

    /// 裸动作数组仍然照旧解析（老脚本一个字都不用改），备注与待核实都是空的。
    #[test]
    fn a_bare_array_is_a_verified_playbook() {
        let f = parse_playbook(
            r#"[{"do":"observe_status"},{"do":"wait","ms":1000}]"#,
            &policy(),
        )
        .expect("老写法不该被拒");
        assert_eq!(f.steps.len(), 2);
        assert!(f.is_verified(), "裸数组没有 pending，应当算已核实");
        assert!(f.note.is_none());
    }

    /// 对象形式：备注与待核实清单都要读出来，`--check` 与服务器靠它决定「派不派」。
    #[test]
    fn annotated_playbook_carries_note_and_pending() {
        // 参数按真实签名给够两个：这条测的是 note/pending 的解析，不该被参数校验绊住
        let raw = r#"{
            "note": "  函数名来自旧交接文档，没在当前版本上验过  ",
            "pending": ["__cor3ValuableSellItems","__cor3ValuableSellItems"],
            "steps": [{"do":"helper_call","fn":"__cor3ValuableSellItems","args":["019d3ea4-85bd-7389-904d-8f7c85841134","${items}"]}]
        }"#;
        let f = parse_playbook(raw, &policy()).expect("对象形式该能解析");
        assert_eq!(f.steps.len(), 1);
        assert!(!f.is_verified());
        // 去重：同一个名字写两遍不算两处不确定
        assert_eq!(f.pending, vec!["__cor3ValuableSellItems".to_string()]);
        assert_eq!(
            f.note.as_deref(),
            Some("函数名来自旧交接文档，没在当前版本上验过")
        );
        // 动作红线在对象形式里同样生效
        let bad = r#"{"steps":[{"do":"terminal_cmd","cmd":"restore"}]}"#;
        assert!(parse_playbook(bad, &policy()).unwrap_err().contains("禁止"));
    }

    /// 备注过期比没写更糟：`pending` 里挂着一个谁都不调用的名字，
    /// 这份脚本就永远停在「待核实」，总管永远不派它，而没人看得出为什么。
    #[test]
    fn pending_must_be_called_and_look_like_a_function() {
        // 名字不在任何 helper_call 里
        let stale = r#"{"pending":["__cor3Gone"],"steps":[{"do":"observe_status"}]}"#;
        let err = parse_playbook(stale, &policy()).unwrap_err();
        assert!(err.contains("没有任何一步在调用它"), "实际：{err}");

        // 不像函数名（helper_call 只认 __cor3 开头）
        let odd = r#"{"pending":["myFunc"],"steps":[{"do":"helper_call","fn":"__cor3X"}]}"#;
        let err = parse_playbook(odd, &policy()).unwrap_err();
        assert!(err.contains("不像函数名"), "实际：{err}");

        // 字段写错要能看出是哪个字段，而不是一句「解析失败」
        let typo = r#"{"steps":[{"do":"observe_status"}],"comment":"说明"}"#;
        let err = parse_playbook(typo, &policy()).unwrap_err();
        assert!(err.contains("认不出的字段：comment"), "实际：{err}");

        // 缺 steps 也要说清楚
        let missing = r#"{"note":"只有备注"}"#;
        assert!(parse_playbook(missing, &policy())
            .unwrap_err()
            .contains("缺少 steps"));
    }

    /// `ui:` 前缀让「界面流程没验证」能进脚本库。
    ///
    /// 这是补一个真实缺口：2026-12-07 之前 `pending` 只认 `__cor3*`，而 seq2 升级那套
    /// 主线脚本的问题根本不是函数名没核实，是「回车之后会发生什么没人见过」。
    /// 它硬塞不进脚本库，只能躺在 `docs/UI-GUIDE.md` 里当笔记 ——
    /// **整类缺口因此被藏起来**，而藏起来的东西不会被修。
    #[test]
    fn ui_pending_marks_an_unverified_flow() {
        // 一份主线脚本：点浏览器 → 输地址 → 回车。全是通用动作，没有任何 helper_call。
        let raw = r#"{
            "note":"seq2 升 3.01→3.02",
            "pending":["ui:回车之后是否真的导航","ui:固件列表的选择器"],
            "steps":[
                {"do":"app_open","app":"BROWSER"},
                {"do":"ui_type","selector":"[data-component-name=\"AddressBarInput\"]","text":"corietech.corie"},
                {"do":"ui_press_key","key":"Enter"}
            ]
        }"#;
        let book = parse_playbook(raw, &policy()).expect("ui: 项应当被接受");
        assert!(!book.is_verified(), "有未验证的界面流程，就不该算已核实");
        assert_eq!(book.pending.len(), 2);
        assert_eq!(book.steps.len(), 3);
    }

    /// `ui:` 后面必须写清楚要验什么，否则过几天没人知道这条待办指什么。
    #[test]
    fn ui_pending_needs_a_readable_description() {
        let vague = r#"{"pending":["ui:"],"steps":[{"do":"observe_status"}]}"#;
        let err = parse_playbook(vague, &policy()).unwrap_err();
        assert!(err.contains("太短"), "实际：{err}");

        let vague2 = r#"{"pending":["ui:ab"],"steps":[{"do":"observe_status"}]}"#;
        assert!(parse_playbook(vague2, &policy())
            .unwrap_err()
            .contains("太短"));
    }

    /// `ui:` 项**不需要**有步骤调用它；但 `__cor3` 项仍然需要。
    /// 混在同一份脚本里时两种规则各管各的，不能互相放宽。
    #[test]
    fn ui_and_function_pending_use_different_rules() {
        // ui: 项没有对应步骤 —— 合法
        let ui_only =
            r#"{"pending":["ui:点完之后会弹确认框吗"],"steps":[{"do":"observe_status"}]}"#;
        assert!(parse_playbook(ui_only, &policy()).is_ok());

        // __cor3 项没有对应步骤 —— 仍然不合法
        let fn_only = r#"{"pending":["__cor3Gone"],"steps":[{"do":"observe_status"}]}"#;
        assert!(parse_playbook(fn_only, &policy())
            .unwrap_err()
            .contains("没有任何一步在调用它"));

        // 两者混写：ui 项不救 __cor3 项
        let mixed = r#"{"pending":["ui:某流程","__cor3Gone"],"steps":[{"do":"observe_status"}]}"#;
        assert!(parse_playbook(mixed, &policy())
            .unwrap_err()
            .contains("__cor3Gone"));
    }

    // ---- 参数快照 ----

    /// 快照要稳定：同一份 args 不管 key 原本怎么排，出来的字节必须一样，
    /// 否则「两次一样的输入」在测试和 diff 里会一直抖。
    #[test]
    fn args_snapshot_sorts_keys_and_keeps_values() {
        let a = json!({"jobId":"FREEL_9A1","market":"ore","limit":3,"dry":false});
        let b = json!({"limit":3,"dry":false,"market":"ore","jobId":"FREEL_9A1"});
        assert_eq!(args_snapshot(&a), args_snapshot(&b));
        let snap_a = args_snapshot(&a);
        let keys: Vec<&String> = snap_a.as_object().unwrap().keys().collect();
        assert_eq!(keys, vec!["dry", "jobId", "limit", "market"], "按 key 排序");
        assert_eq!(args_snapshot(&a)["jobId"], "FREEL_9A1");
        assert_eq!(args_snapshot(&a)["limit"], 3);
        // 空串要原样留着：「写了空串」正是要诊断的三种情况之一
        assert_eq!(args_snapshot(&json!({"jobId": ""}))["jobId"], "");
    }

    /// 令牌不能进回执：key 名像密钥的、值像令牌的，一律打码。
    #[test]
    fn args_snapshot_never_carries_tokens() {
        let snap = args_snapshot(&json!({
            "token":"abc123",
            "api_key":"xyz",
            "Authorization":"Bearer deadbeef",
            "note":"Bearer sk-live-123",
            "pat":"ghp_abcdefghijklmnop",
            "jobId":"FREEL_1"
        }));
        assert_eq!(snap["token"], "***");
        assert_eq!(snap["api_key"], "***");
        assert_eq!(snap["Authorization"], "***");
        assert_eq!(snap["pat"], "***");
        assert_eq!(snap["note"], "***", "值像令牌也要打码");
        assert_eq!(snap["jobId"], "FREEL_1", "正常值不能被误杀");
        let text = serde_json::to_string(&snap).unwrap();
        for bad in ["abc123", "deadbeef", "ghp_", "xyz"] {
            assert!(!text.contains(bad), "快照里漏了令牌片段 {bad}：{text}");
        }
    }

    /// 截断：键数、字符串、数组、嵌套都封顶，否则一条回执能被 args 撑到几百 KB。
    #[test]
    fn args_snapshot_truncates_long_inputs() {
        let long = "号".repeat(200);
        let many: serde_json::Map<String, Value> =
            (0..30).map(|i| (format!("k{i:02}"), json!(i))).collect();
        let snap = args_snapshot(&json!({
            "note": long,
            "list": [1,2,3,4,5,6],
            "deep": {"a":{"b":{"c":1}}},
            "many": Value::Object(many),
        }));
        let note = snap["note"].as_str().unwrap();
        assert_eq!(
            note.chars().count(),
            ARGS_SNAPSHOT_CHARS + 1,
            "64 个字符 + 省略号"
        );
        assert!(note.ends_with('…'));
        // 中文按字符截，不按字节
        assert!(note.chars().all(|c| c == '号' || c == '…'));
        let list = snap["list"].as_array().unwrap();
        assert_eq!(list.len(), ARGS_SNAPSHOT_ITEMS + 1, "4 项 + 一条省略");
        assert!(list.last().unwrap().as_str().unwrap().contains("还有 2 项"));
        assert_eq!(
            snap["deep"]["a"], "{1 个键}",
            "第二层对象整段折叠，不再往里走"
        );
        let many_keys = snap["many"].as_object().unwrap();
        assert_eq!(
            many_keys.len(),
            ARGS_SNAPSHOT_KEYS + 1,
            "16 个键 + 一条省略"
        );
        assert!(many_keys["…"].as_str().unwrap().contains("还有 14 个键"));
    }

    /// 没给参数就是空对象，不是 `null`：面板要能区分「没给」和「给了空串」。
    #[test]
    fn args_snapshot_of_missing_args_is_empty_object() {
        assert_eq!(args_snapshot(&Value::Null), json!({}));
        assert_eq!(args_snapshot(&json!({})), json!({}));
    }

    /// 位置参数数不对必须当场拒，不能发一条畸形 WS 消息然后静默无事发生。
    ///
    /// 这是 2026-12-06 在真号页面上核对签名时才发现的：`__cor3AutoJobTake(marketId, jobId)`
    /// 原来只传了 `["${jobId}"]`，单号被塞进 `marketId` 的位置、`jobId` 是 `undefined`，
    /// 拼出来的帧服务端直接丢弃，页面函数还照样返回 `true`——任务记成 done，账本上一个数都没动。
    #[test]
    fn helper_call_rejects_too_few_positional_args() {
        // 两个必需参数，只给一个：拒
        let err = Action::check_helper_args("__cor3AutoJobTake", &json!(["JOB-1"])).unwrap_err();
        assert!(err.contains("需要 2 个位置参数"), "{err}");
        assert!(
            err.contains("畸形 WS"),
            "要说清后果，否则看的人以为只是风格问题：{err}"
        );
        // 给够两个：过
        assert!(Action::check_helper_args("__cor3AutoJobTake", &json!(["M", "JOB-1"])).is_ok());
        // null / 缺失 = 零个
        assert!(Action::check_helper_args("__cor3AutoJobTake", &Value::Null).is_err());
        // 单个非数组值按一个算，与执行器 `[{}]` 的拼法一致
        assert!(Action::check_helper_args("__cor3AutoJobGetMarketOptions", &json!("M")).is_ok());
        assert!(Action::check_helper_args("__cor3ValuableSellItems", &json!("M")).is_err());
        // 不认识的函数不拦：扩展将来加新函数时，别把它堵死
        assert!(Action::check_helper_args("__cor3SomethingNew", &Value::Null).is_ok());
        // 无参函数不在这张表里，也就不拦
        assert!(Action::check_helper_args("__cor3RequestExpeditions", &Value::Null).is_ok());
    }

    /// 脚本在**解析阶段**就要拦参数不够的 `helper_call`，不能等到真跑。
    ///
    /// `--check` 与节点执行器走的是同一个 `validate_playbook`，所以这条绿了，
    /// 部署时 `--check` 也会当场点名，而不是等六个号跑一轮才发现什么都没发生。
    #[test]
    fn playbook_parse_rejects_helper_call_with_missing_args() {
        let bad = r#"{"steps":[
            {"do":"observe_status"},
            {"do":"helper_call","fn":"__cor3AutoJobTake","args":["${jobId}"]}
        ]}"#;
        let err = parse_playbook(bad, &GuardPolicy::default()).unwrap_err();
        assert!(err.contains("第 1 步"), "要指出是第几步：{err}");
        assert!(err.contains("需要 2 个位置参数"), "{err}");

        // 给够两个（含占位符）就过：占位符在解析时算「给了一个」，执行时才决定填不填
        let good = r#"{"steps":[
            {"do":"observe_status"},
            {"do":"helper_call","fn":"__cor3AutoJobTake","args":["019d3ea4-85bd-7389-904d-8f7c85841134","${jobId}"]}
        ]}"#;
        assert!(parse_playbook(good, &GuardPolicy::default()).is_ok());
    }

    /// 仓库里**每一份**脚本都必须过格式检查。
    ///
    /// 这条是 2026-12-08 补的。原来只校验 3 份 `-steps` 脚本（见下面那条），
    /// 而仓库里有 11 份 —— 剩下 8 份（含两个主线脚本）写错了没人发现，
    /// 要等节点在真号上跑到那一步才报错。
    ///
    /// 04 文档 §8.3 步 11 的完成标志原文就是：
    /// **「每个新脚本上线前通过格式检查」**。只查三份不够格叫「每个」。
    ///
    /// 自动遍历目录而不是写死清单：**新加的脚本自动被覆盖**，
    /// 否则每加一个都要记得回来改这行 —— 那正是「上线前检查」形同虚设的原因。
    #[test]
    fn every_repo_playbook_passes_format_check() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let mut checked = 0;
        let mut names: Vec<String> = Vec::new();

        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| {
            panic!("读不到 playbooks 目录 {}：{e}", dir.display());
        }) {
            let path = entry.expect("目录项读失败").path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            // `-steps` 系列由下面那条专门的测试带着真实参数形状校验，
            // 这里也照样过一遍基础格式 —— 两条测试各有分工，不冲突。
            let raw = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("读不到 {}：{e}", path.display()));
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_string();
            if let Err(e) = parse_playbook(&raw, &GuardPolicy::default()) {
                panic!("{name} 不合规：{e}");
            }
            names.push(name);
            checked += 1;
        }

        // 目录是空的、或者路径写错了，上面会全绿 —— 那才是最坏的情况：
        // 一个「检查全部脚本」的测试，实际一个都没检查。
        assert!(
            checked >= 11,
            "只查到 {checked} 份脚本（{names:?}）。\
             数量明显变少说明扫描路径失效了 —— \
             这种测试最坏的结果不是红，是「扫了个空目录却全绿」"
        );
    }

    /// 仓库里那三份 `-steps` 脚本的参数形状必须与真实签名对得上。
    ///
    /// 这条钉的是**已经核过的事实**：2026-12-06 在 seq1 真号页面读出的签名是
    /// `__cor3AutoJobTake(marketId, jobId)` 这类两参形式。谁把它们改回单参、
    /// 或者把 `marketId` 换成一个不像 ID 的东西，这里会先失败。
    #[test]
    fn repo_step_scripts_pass_helper_arg_check() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        for name in [
            "market-refresh-steps",
            "valuable-sell-steps",
            "expedition-collect-steps",
        ] {
            let raw = std::fs::read_to_string(dir.join(format!("{name}.json")))
                .unwrap_or_else(|e| panic!("读不到 {name}.json：{e}"));
            parse_playbook(&raw, &GuardPolicy::default())
                .unwrap_or_else(|e| panic!("{name}.json 不合规：{e}"));
        }
    }
}
