//! 幂等错误码的守卫 —— 「目标状态已经达成」不等于失败。
//!
//! ## 这条守的是哪次误判（2026-12-11 实测）
//!
//! 主线推进到「入侵 RM7-E1L2CT」这一步时，实际状态是：
//!
//! ```text
//! activeAccess    = regular          ← 访问权真的拿到了
//! activeAccesses  = [{type:regular}] ← 有一条
//! ```
//!
//! 而 `mainline-hack` 报失败：
//!
//! > __cor3AutoJobHackStart 调用后收到 COR3_AUTOJOB_SAI_HACK_START 回执，
//! > 但里面是错误：sai-hack-already-granted
//!
//! 那条「错误」的意思是「你已经有权了，不用再 hack」——
//! **目标恰恰达成了**。
//!
//! 后果很荒诞：修好了解密、真的拿到了 access，任务却记 failed。
//! 而总管看到 failed 会再派一次，每次都被同一个错误拦下 ——
//! 面板上看起来像「一直失败」，实际早就成功了。
//!
//! 这类误判最坏的地方：**它让人去修已经好了的东西。**
//!
//! ## 修法
//!
//! 加一份封闭的幂等错误码清单。命中清单的错误码：
//!   - 不中止脚本
//!   - 回执原样返回（`error` 字段还在，脚本下一步能看到）
//!   - 记一条 info，说明为什么放行
//!
//! ## 为什么不按「含 already 就算」判
//!
//! 那会把 `already-failed`、`already-in-use-by-another-session`
//! 这类真错误也放过去。清单必须封闭，只列确认过的。
//!
//! ## 这组测试守什么
//!
//! 1. 清单存在且封闭（数组常量，不是正则）
//! 2. `sai-hack-already-granted` 在里面
//! 3. 放行时回执仍带 error 字段（不吞证据）
//! 4. 清单外的错误码仍然报错
//! 5. 反证：不许退回「含 already 就放行」

use std::path::Path;

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("两级父目录")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let p = repo_root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 清单必须存在，且是封闭数组。
#[test]
fn idempotent_list_exists_and_is_closed() {
    let node = read("crates/node/src/executor.rs");
    assert!(
        node.contains("const IDEMPOTENT_ERRORS"),
        "必须有 `IDEMPOTENT_ERRORS` 清单"
    );
    assert!(
        node.contains("const IDEMPOTENT_ERRORS: [&str;"),
        "必须是固定长度的数组常量，不是 `Vec` 也不是运行时拼出来的。\n\
         开放集合会让「今天放过一个、明天放过十个」，\
         而每一个放过的错误码都可能在掩盖真故障。"
    );
    assert!(
        node.contains("sai-hack-already-granted"),
        "`sai-hack-already-granted` 必须在清单里。\n\
         它就是「已经有访问权」，而主线要的正是这个状态。"
    );
}

/// 不许按子串匹配。
///
/// `contains("already")` 会把 `already-failed`、
/// `already-in-use-by-another-session` 这类真错误也放过去。
#[test]
fn no_substring_matching_on_already() {
    let node = read("crates/node/src/executor.rs");

    // 只在判定逻辑附近查，不查整份文件（注释里会出现这个词）
    let Some(at) = node.find("let idempotent = ") else {
        panic!("找不到幂等判定");
    };
    let line_end = node[at..].find('\n').map(|i| at + i).unwrap_or(node.len());
    let line = &node[at..line_end];

    assert!(
        !line.contains("contains(\"already\")"),
        "不许按子串 `already` 判。\n\
         那会把 `already-failed`、`already-in-use-by-another-session`\n\
         这类真错误也放过去 —— 而它们意味着真的出了问题。\n\
         实际：{line}"
    );
    assert!(
        line.contains("IDEMPOTENT_ERRORS.contains"),
        "判定必须是「在封闭清单里」，实际：{line}"
    );
}

/// 放行时回执仍要带 error，不许吞证据。
///
/// 「放行」和「抹掉」是两件事。抹掉的话：
///   - 脚本下一步看不到这条错误，无法据此判断
///   - 日志里查不到当时到底发生了什么
#[test]
fn passing_does_not_swallow_the_error() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("let idempotent = IDEMPOTENT_ERRORS") else {
        panic!("找不到幂等判定");
    };
    let tail = &node[at..];
    let end = tail.find("None => {").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        !body.contains("msg.remove"),
        "不许把 `error` 字段从回执里删掉。\n\
         放行不等于抹掉 —— 脚本下一步和日志都需要看到它。"
    );
    assert!(
        body.contains("serde_json::to_string(&msg)"),
        "回执要原样返回（含 error 字段）"
    );
    assert!(
        body.contains("目标状态已经达成"),
        "日志要说清为什么放行。\n\
         只写「继续往下走」的话，事后查日志分不清\
         是「真成功」还是「错误被吞了」。"
    );
}

/// 清单外的错误码仍然报错。
#[test]
fn errors_outside_the_list_still_fail() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("let idempotent = IDEMPOTENT_ERRORS") else {
        panic!("找不到幂等判定");
    };
    let tail = &node[at..];
    let end = tail.find("None => {").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("return Err"),
        "清单外的错误码必须报错 —— 否则这份清单就成了「什么错都放行」。"
    );
    assert!(
        body.contains("!idempotent && *allow_error != Some(true)"),
        "判定条件必须是「不在清单里 **且** 没标 allowError」才报错。\n\
         少任何一个条件都会让另一条放行路径失效。"
    );
}

/// 反证：清单里只有两个，别随手加。
///
/// 每加一个都意味着「这个错误不报」。加错了就是掩盖真故障。
#[test]
fn the_list_stays_small() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("const IDEMPOTENT_ERRORS: [&str;") else {
        panic!("找不到清单");
    };
    let tail = &node[at..];
    let end = tail.find("];").map(|i| at + i).unwrap_or(node.len());
    let body = &node[at..end];

    let quoted = body.matches('"').count();
    assert_eq!(
        quoted / 2,
        2,
        "清单应该只有 2 条。每多一条都意味着「这个错误不报」，\
         加之前先问：这条错误真的等价于成功吗？\n\
         实际内容：{body}"
    );
}
