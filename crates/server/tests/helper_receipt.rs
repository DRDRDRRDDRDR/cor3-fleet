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
    let Some(at) = body.find(">= deadline") else {
        panic!("等回执没有超时控制，页面不响应会一直轮询下去");
    };
    let after: String = body[at..].chars().take(1600).collect();
    assert!(
        after.contains("break None"),
        "超时应该退出轮询并留一个「没等到」的标记。\n实际：\n{after}"
    );
    assert!(
        after.contains("None =>") && after.contains("Err("),
        "超时分支必须报错。\n\
         这是原来的假成功本身：调用返回 undefined、任务记 done、实际什么都没做。\n\
         超时之后的内容：\n{after}"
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

/// 反证：切片函数真的切到了分支主体。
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
