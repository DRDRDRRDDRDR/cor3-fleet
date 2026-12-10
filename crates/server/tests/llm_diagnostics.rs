//! 网关调用失败的诊断守卫。
//!
//! ## 这条守的是哪种「查不动」
//!
//! 2026-12-11 总管连续失败，`lastError` 是：
//!
//! ```text
//! 网关响应里没有 choices[0].message.content
//! ```
//!
//! 这句话把人引向「模型坏了」「提示词不对」「max_tokens 太小」，
//! 全是白费。而真相是**响应体只有两个字符 `{"`** ——
//! 连接被中断或代理截断。
//!
//! 判据在这：**错误信息里必须能看到「实际收到了什么」**。
//! 没有原始响应就没法判断是网关问题、网络问题还是模型问题。
//!
//! ## 这组测试守什么
//!
//! 1. 解析失败时必须带上原始响应（截断预览）
//! 2. 取不到 content 时必须带上响应的「形状」
//!    （空 choices / content 是 null / 有 tool_calls —— 三种处理完全不同）
//! 3. 反证：删掉原始响应 → 变红

use std::path::Path;

fn llm_src() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("llm.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 解析失败必须带原始响应。
#[test]
fn parse_failure_shows_the_raw_body() {
    let src = llm_src();

    assert!(
        src.contains("preview("),
        "必须有一个把原始响应截成预览的函数。\n\
         没有它，报错只剩「不是合法 JSON」—— 而真相可能是响应只有两个字节。"
    );
    assert!(
        src.contains("网关返回的不是完整 JSON"),
        "解析失败的文案要明确说「不是完整 JSON」，而不是笼统的「不是 JSON」。\n\
         「不完整」三个字直接指向截断，那是排查方向的分水岭。"
    );
    assert!(
        src.contains("{} 字节") || src.contains("raw.len()"),
        "必须报出实际收到的字节数。\n\
         两个字节和两万字节是完全不同的故障，不报长度就分不出来。"
    );
}

/// 取不到 content 时要说清响应的形状。
#[test]
fn missing_content_explains_the_response_shape() {
    let src = llm_src();

    for needle in [
        "没有 choices 字段",
        "choices 是空数组",
        "finish_reason",
        "tool_calls",
    ] {
        assert!(
            src.contains(needle),
            "取不到 content 时必须区分「{needle}」这种情况。\n\
             空 choices / content 是 null / 有 tool_calls 三种的处理方式完全不同：\n\
             - 空 choices：模型没产出，重试可能就好\n\
             - content 是 null 但有 tool_calls：模型在用工具调用格式，要改请求\n\
             - finish_reason=length：被 max_tokens 截断\n\
             都报「没有 content」的话，这三种查起来一模一样。"
        );
    }

    // 也要带原始响应
    assert!(
        src.contains("原始响应"),
        "取不到 content 时也要打出原始响应 —— 那是唯一的直接证据"
    );
}

/// 反证：`preview` 真的被用在两个错误分支里。
#[test]
fn preview_is_used_in_both_error_paths() {
    let src = llm_src();
    let cnt = src.matches("preview(").count();
    assert!(
        cnt >= 3,
        "`preview(` 至少出现 3 次（定义 1 次 + 解析失败 1 次 + 缺 content 1 次），\
         实际 {cnt} 次。\n\
         只在一个分支里用，另一个分支报错时还是查不动。"
    );
}

/// **截断必须能被认出来，并且翻倍重试。**
///
/// ## 这条守的是哪次故障（2026-12-11）
///
/// 加了 `max_tokens: 2048` 之后还是失败。而新的诊断信息救了命：
///
/// ```text
/// 网关响应里取不到 content：choices 有 1 项，finish_reason=length,
/// message.content 是 null=true, 有 tool_calls=false
/// 原始响应：... "content":null,"reasoning_content":"Let me analyze..."
/// ```
///
/// **模型是推理型的**：它先写 `reasoning_content`（内部思考），
/// 再写 `content`（正文）。2048 全被思考吃掉，正文一个字没出来。
///
/// 光把固定值调大只是降低概率 —— 提示词再长一点又会撞上。
/// 正确做法是**认出截断、翻倍重试**。
#[test]
fn truncation_is_recognized_and_retried() {
    let llm = llm_src();
    assert!(
        llm.contains("pub fn is_truncated"),
        "必须有一个独立的截断判定函数。\n\
         判据用 `finish_reason == \"length\"` —— 那是网关明确给出的信号，\n\
         比在错误串里找关键词可靠。"
    );
    assert!(
        llm.contains("finish_reason=length"),
        "判定要基于 `finish_reason=length`，那是截断的权威信号"
    );

    let planner = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("planner.rs"),
    )
    .expect("读 planner.rs");
    assert!(
        planner.contains("is_truncated"),
        "planner 必须在截断时走重试分支。\n\
         只判定不重试，等于认出来了还是失败。"
    );
    assert!(
        planner.contains("saturating_mul(2)"),
        "重试时预算要翻倍。\n\
         不翻倍的话同一个长度还是会截断，重试没有意义。"
    );
    // 只重试一次 —— 无限重试会烧光额度
    assert!(
        planner.contains("只重试一次") || planner.contains("再截断说明"),
        "必须写明「只重试一次」。\n\
         无限重试在提示词本身有问题（某段无限增长）时会烧光额度还不解决。"
    );
}

/// 反证：真的用 `text()` 先拿原文，而不是直接 `json()`。
#[test]
fn raw_text_is_fetched_before_parsing() {
    let src = llm_src();
    assert!(
        src.contains("resp\n") || src.contains(".text()"),
        "必须先 `.text()` 拿原文再解析。\n\
         直接 `.json()` 的话，解析失败时原始内容已经丢了，\n\
         永远说不出「实际收到了什么」。"
    );
    assert!(
        src.contains("serde_json::from_str(&raw)"),
        "应当用 `from_str(&raw)` 解析已经拿到的原文 —— 这样两个错误分支都能引用 `raw`"
    );
}
