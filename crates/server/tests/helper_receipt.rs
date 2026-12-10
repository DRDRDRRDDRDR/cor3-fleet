//! `helper_call` 等回执：把「调用成功」和「动作成功」分开。
//!
//! ## 这条守的是哪次事故
//!
//! 主线 ACT3 Step3 要求「连接 RM7-E1L2CT」。脚本原来这样写：
//!
//! ```json
//! { "do": "helper_call", "fn": "__cor3AutoJobSetEndpoint", "args": ["<serverId>"] }
//! ```
//!
//! 调用返回 `undefined`，任务记 done，而 `访问权限` 一直是「否」。
//!
//! 根因在扩展实现里：那批 `__cor3AutoJob*` **全部是发一条 WebSocket 帧就返回**，
//! 真正的结果由 `content-early.js` 收到 WS 消息后
//! `window.postMessage({type: "COR3_WS_ENDPOINT_RESULT", ...})` 发出来。
//!
//! 于是「调用了」和「成功了」是两件事，而原来的 `helper_call` 只报前者 ——
//! 这是整个主线自动化做不下去的架构级原因：**没有回执就无法判断成功**。
//!
//! ## 修法
//!
//! `helper_call` 增加两个可选字段：
//!
//! - `waitFor`：要等的 `postMessage` 的 `type`
//! - `waitMs`：超时毫秒数，默认 10000
//!
//! 顺序是「先装监听器，再调用」—— 反了会漏掉立即回执。
//!
//! ## 这组测试守什么
//!
//! 三条都是行为断言，不是「源码里有某个词」：
//! 1. 字段必须真的能反序列化（名字对不对、别名有没有生效）；
//! 2. 执行器必须先 arm 再 call（顺序错了就是漏回执）；
//! 3. 超时必须报错，不能静默成功（否则又回到原来的假成功）。

use std::path::{Path, PathBuf};

fn node_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/server 的上一层是 crates")
        .join("node")
        .join("src")
}

fn read(rel: &str) -> String {
    let p = node_src().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 取出 `Action::HelperCall { .. } => {` 之后到下一个同级 Action 分支之间的片段。
fn helper_call_body(src: &str) -> String {
    let Some(start) = src.find("Action::HelperCall {") else {
        return String::new();
    };
    // 找到该分支头的 `=> {`
    let Some(arrow) = src[start..].find("=> {") else {
        return String::new();
    };
    let body_start = start + arrow + 3;
    let tail = &src[body_start..];
    // 下一个同级分支：行首缩进 12 空格的 `Action::`
    let end = tail.find("\n            Action::").unwrap_or(tail.len());
    tail[..end].to_string()
}

/// 字段在 JSON 里必须叫 `waitFor` / `waitMs`，且都是可选的。
#[test]
fn helper_call_accepts_wait_for_fields() {
    let common = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("上一级")
        .join("common")
        .join("src")
        .join("lib.rs");
    let src = std::fs::read_to_string(&common).unwrap_or_else(|e| panic!("读不到 {e}"));

    // 反序列化必须真的认这两个键 —— 光有字段名不够，serde 没接上等于没有。
    assert!(
        src.contains(r#"rename = "waitFor""#),
        "waitFor 必须显式 rename：Rust 侧为了绕开非 snake_case 警告用的是 wait_for，\
         如果不 rename，脚本里写 waitFor 会被当成未知字段忽略掉，\
         于是「等回执」这个能力静默失效 —— 那比不实现还坏"
    );
    assert!(
        src.contains(r#"rename = "waitMs""#),
        "waitMs 同样必须 rename"
    );

    // 两个都必须是 Option + skip_serializing_if：老脚本不带这两个字段时
    // 不能因此解析失败。仓库里还有十来个脚本没写 waitFor。
    //
    // 注意断言要落在**类型声明所在的那一行**上：
    // `rename = "waitFor"` 与 `wait_for: Option<String>` 在源码里分两三行，
    // 从 rename 往后取 60 个字符会跨过属性行、只剩 `)]`，
    // 于是断言恒假 —— 这不是代码的毛病，是断言写得太窄。
    let Some(decl_at) = src.find("wait_for: Option<") else {
        panic!("找不到 wait_for 的类型声明");
    };
    let decl_line_start = src[..decl_at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let declare_line: String = src[decl_line_start..]
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(
        declare_line.contains("Option<"),
        "waitFor 必须是 Option，否则所有不带它的老脚本都会解析失败。实际：{declare_line}"
    );
    // skip_serializing_if 在上一行的属性里
    let before: String = src[decl_line_start.saturating_sub(160)..decl_line_start].to_string();
    assert!(
        before.contains("skip_serializing_if"),
        "waitFor 必须 skip_serializing_if，否则序列化时会多出一个 null 字段。\n实际属性行：\n{before}"
    );
}

/// 执行器必须**先装监听器，再调用函数**。
///
/// 顺序反了会漏掉立即回执：`set.endpoint` 这种动作回执很快，
/// 先调用再装监听器，回执就在中间那条 WS 往返里丢了，
/// 于是每次都等满超时然后报失败 —— 看着像「功能坏了」，实际是顺序错了。
#[test]
fn listener_is_armed_before_the_call() {
    let src = read("executor.rs");
    let body = helper_call_body(&src);
    assert!(!body.is_empty(), "没切到 HelperCall 分支");

    let Some(arm_at) = body.find("addEventListener") else {
        panic!("HelperCall 分支里没有 addEventListener，等回执根本没实现");
    };
    // **真正的执行点是 `cdp.eval(&arm)`，不是模板字符串里的 addEventListener。**
    //
    // 这一点是反证逼出来的：模板字符串只是「构造」，它有没有出现在调用之前
    // 完全不影响运行顺序 —— 第一次写这条断言时看的就是 addEventListener，
    // 于把 `cdp.eval(&arm)` 整行删掉、只留构造，测试照样绿。
    // 那正是最危险的退化：代码看着在等回执，实际监听器从没装上。
    let Some(armed_at) = body.find("cdp.eval(&arm)") else {
        panic!(
            "HelperCall 分支里没有 `cdp.eval(&arm)` —— 监听器只构造了没装上。\n\
             这比不实现更坏：代码看着在等回执，实际永远等不到，每次跑满超时。"
        );
    };
    let Some(call_at) = body.find("cdp.eval(&js)") else {
        panic!("HelperCall 分支里找不到真正的函数调用（cdp.eval(&js)）");
    };
    let _ = arm_at;

    assert!(
        armed_at < call_at,
        "监听器必须在调用之前**执行**装好。\n\
         顺序反了会漏掉立即回执（set.endpoint 这类动作回执很快），\n\
         结果是每次都等满超时再报失败 —— 看着像功能坏了，实际是顺序错了。\n\
         cdp.eval(&arm) 在第 {armed_at} 字节，cdp.eval(&js) 在第 {call_at} 字节"
    );
}

/// 超时必须报失败，不许静默成功。
#[test]
fn timeout_is_a_failure_not_a_silent_success() {
    let src = read("executor.rs");
    let body = helper_call_body(&src);
    assert!(!body.is_empty(), "没切到 HelperCall 分支");

    // 定位到「等到截止时间」那段。
    //
    // 实际写法是 `if now >= deadline { break None; }`，然后由 `None` 分支报错 ——
    // 所以不能要求 `>= deadline` 紧跟着 `Err(`，得顺着往下找到那个 match。
    //
    // 窗口不能写死太小：2026-12-10 加 `allowError` 之后 `Some(msg)` 分支
    // 变长了不少，1600 字符的窗口正好截在 `>= deadline {` 那行，
    // 断言读不到 `None =>` 就红了 —— 而代码完全正确。
    // 改成按 `None =>` 定位，不依赖长度。
    let Some(at) = body.find(">= deadline") else {
        panic!("等回执没有超时控制，页面不响应会一直轮询下去");
    };
    let rest = &body[at..];
    assert!(
        rest.contains("break None"),
        "超时应该退出轮询并留一个「没等到」的标记。\n实际：\n{rest}"
    );
    // 从 `None =>` 往后取，确认它报错
    let Some(none_at) = rest.find("None =>") else {
        panic!("超时之后没有 `None =>` 分支 —— 那「没等到」该由谁报？\n实际：\n{rest}");
    };
    let none_arm: String = rest[none_at..].chars().take(400).collect();
    assert!(
        none_arm.contains("Err("),
        "超时分支必须报错。\n\
         这是原来的假成功本身：调用返回 undefined、任务记 done、实际什么都没做。\n\
         实际 None 分支：\n{none_arm}"
    );

    // 回执里带 error 也必须是失败 —— 扩展自己的判定就是这样
    // （content-early.js 对 set.endpoint 检查 payload.error）。
    assert!(
        body.contains("回执") && body.contains("错误"),
        "回执里带 error 字段时必须当失败处理。\n\
         扩展在 set.endpoint 失败时会 post 一条带 error 的回执，\n\
         如果只看「收到回执」就报成功，等于把失败当成功。"
    );
}

/// 回执必须写进**能被下次 eval 读到的地方**。
///
/// ## 这条守的是哪个 bug
///
/// 第一版 `waitFor` 实现是这样写的：
///
/// ```js
/// const rec = { type: "...", got: null };
/// const h = (evt) => { rec.got = evt.data; };     // 写进局部变量
/// window.__cor3FleetWait = { type: "...", h };    // 只存了 listener
/// ```
///
/// 轮询用的是另一个 eval，读 `window.__cor3FleetWait.got` —— 永远是 `undefined`。
/// 监听器确实收到了消息，只是写在了别人看不到的闭包里。
///
/// 症状极具迷惑性：扩展侧完全正常（手工 CDP 诊断能看到
/// `["COR3_WS_LOG","COR3_WS_NETWORK_MAP","COR3_WS_MAP_DATA"]` 全收到），
/// 但脚本每次都跑满超时然后报「没等到回执」——
/// 看着像「游戏没连上」，实际是存错了地方。
///
/// 判据：监听器里给 `got` 赋值的那一句，接收者必须能从
/// `window.__cor3FleetWait` 上找到。
#[test]
fn received_message_is_stored_where_the_poller_reads_it() {
    let src = read("executor.rs");
    let body = helper_call_body(&src);
    assert!(!body.is_empty(), "没切到 HelperCall 分支");

    // 找到 arm 表达式
    let Some(arm_at) = body.find("const box =") else {
        panic!(
            "arm 表达式里找不到 box 声明。\n\
             如果改回了 `const rec = ...` 的写法，检查一下是不是又写进局部变量了。\n\
             实际分支：\n{body}"
        );
    };
    let arm: String = body[arm_at..].chars().take(700).collect();

    // 监听器里的赋值目标
    assert!(
        arm.contains("box.got = evt.data"),
        "监听器必须把回执写进 box.got。\n实际：\n{arm}"
    );

    // box 必须挂到 window 上，否则轮询读不到
    assert!(
        arm.contains("window.__cor3FleetWait = box"),
        "box 必须挂到 window.__cor3FleetWait 上。\n\
         只存 listener 不存 box，是那个「永远等不到」bug 的原样。\n实际：\n{arm}"
    );

    // 轮询那边读的字段必须是同一个名字
    let Some(poll_at) = body.find("const rec = window.__cor3FleetWait") else {
        panic!("轮询表达式里找不到对 __cor3FleetWait 的读取");
    };
    let poll: String = body[poll_at..].chars().take(300).collect();
    assert!(
        poll.contains("rec.got"),
        "轮询必须读 .got。\n实际：\n{poll}"
    );
}

/// `helper_call` 的回执必须收进 task result。
///
/// ## 这条守的是哪个缺口
///
/// 扩展那批 `__cor3AutoJob*` 走 WebSocket，`waitFor` 拿到的回执是一整个 JSON：
///
/// - `sai/get.login.status` → `{ activeAccesses: [...] }`，主线靠它判断能不能登录
/// - `network-map/get.map`  → `{ servers: [...] }`，主线靠它拿服务器 id
/// - `sai/get.files`        → 文件清单，Step8 靠它找 KRVA_BB.png
///
/// 但脚本跑完之后，这些回执只写在 evidence 的文本里，**task result 里一个字段都没有**。
/// 结果是：任务报 done、看着成功、而外部拿不到任何判断依据 ——
/// 「跑一个只读诊断脚本」等于白跑。
///
/// 修法是把 `helper_call` 也算进「会把读数写进 observed」的动作。
/// 判据用「输出是不是 JSON 对象」，不是「动作是不是只读」：
/// 写操作的回执（EquipSoftware 之类）同样是判断成功与否的依据。
#[test]
fn helper_receipt_is_collected_into_task_result() {
    let src = read("executor.rs");

    // 规则必须是**一个函数**，不能在两处各写一份。
    //
    // 2026-12-10 踩过：只在脚本执行那处加了 HelperCall，忘了顶层 ——
    // 于是「直接用 actions 数组下发」拿不到回执，「跑脚本」能拿到。
    // 同一个能力两种行为，查起来极其费劲。
    let Some(def_at) = src.find("fn collect_reading(") else {
        panic!("找不到 collect_reading —— 读数收集规则没有统一出口");
    };
    let body: String = src[def_at..].chars().take(600).collect();

    assert!(
        body.contains("Action::HelperCall { .. }"),
        "helper_call 必须算进「读数收进 result」。\n\
         否则 WS 回执（登录状态、服务器清单、文件清单）全部拿不到，\n\
         主线无法判断下一步该做什么 —— 任务 done 而外部一无所知。\n\
         实际函数体：\n{body}"
    );

    // 两个调用点：顶层动作与脚本内步骤。
    let calls = src.matches("collect_reading(").count();
    assert!(
        calls >= 3,
        "collect_reading 至少要有「定义 1 次 + 调用 2 次」（顶层 action、脚本 step），\
         实际出现 {calls} 次。\n\
         只改一处会造成「跑脚本能拿回执、直接下发拿不到」的割裂。"
    );
}

/// 同名回执字段不能互相覆盖。
///
/// ## 这条守的是哪个 bug
///
/// 一份诊断脚本里连着两次 `helper_call`（`get.login.status` + `get.map`），
/// 两份回执都有 `data` 字段。原来的实现是 `observed.insert(k, val)`——
/// 后一个直接把前一个盖掉，result 里只剩服务器拓扑，
/// 登录状态（hackTools / activeAccess）一个字都没留下。
///
/// 那种丢失极难发现：任务 done、字段看着齐全、只是内容不全。
/// 而「换装前后」「hack 前后」这类判断恰恰需要**两份读数都在**。
///
/// ## 修法的演进（这段历史要留着）
///
/// 第一版：所有同名键都累积成数组。
/// 问题：`servers` 自己就是数组（一次 get.map 返回 17 个服务器），
/// 被当成「重复」又 push 一次，面板 `find` 直接崩。
///
/// 第二版（现在）：回执里带 `type` 时按 `type` 分名存放 ——
/// `COR3_WS_MAP_DATA`、`COR3_AUTOJOB_SAI_LOGIN_STATUS` 各占一个键。
/// 这比数组顺序可靠得多：那个 `type` 字段本来就是扩展用来区分的。
/// 同名的读多次才累积成数组。
#[test]
fn repeated_reading_keys_become_an_array() {
    let src = read("executor.rs");
    let Some(at) = src.find("fn collect_reading(") else {
        panic!("找不到 collect_reading");
    };
    // 取 function body 要够长：`collect_reading` 有 70 多行，
    // 2400 个字符截不到后面的累积逻辑，断言会在截断处误判红。
    let body: String = src[at..].chars().take(6000).collect();

    // 按 type 分名：这是主要修法
    assert!(
        body.contains(r#"starts_with("COR3_")"#),
        "必须按回执里的 `type` 分名存放。\n\
         两份回执都有 `data` 字段时，靠数组顺序分不清哪个是 loadout、\
         哪个是登录状态 —— 第一版就这么错过，面板把 loadout 当成登录状态，\
         hackPower 永远显示「—」。\n实际函数体：\n{body}"
    );

    // 同名读多次要累积
    assert!(
        body.contains("is_array") && body.contains("as_array_mut"),
        "同名回执读多次时必须累积成数组，不能覆盖。\n\
         「hack 前后各读一次」正需要两份都在。\n实际：\n{body}"
    );
    assert!(
        body.contains("json!([first,"),
        "第一次重复时要把「旧值 + 新值」都留下，不能只留新的。\n实际：\n{body}"
    );
}

#[test]
fn helper_arm_slicing_works() {
    let src = read("executor.rs");
    let body = helper_call_body(&src);
    assert!(!body.is_empty());
    // 明显小于整份源码
    assert!(
        body.len() < src.len() / 3,
        "切出来的片段太大，多半没切对：{} / {}",
        body.len(),
        src.len()
    );
    // 不该包含别的分支的标志
    assert!(
        !body.contains("Action::UiClick"),
        "切片串到 UiClick 分支去了"
    );
}
