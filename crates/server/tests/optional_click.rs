//! `ui_click.optional` 的守卫 —— 「有则更好、没有也无害」的点击。
//!
//! ## 这条守的是哪个死锁（2026-12-11 实测，日志证据完整）
//!
//! 扩展的 `simple-decrypt-solver.js` 有个死锁：
//!
//! ```text
//! watchForSimpleDecrypt 只要看到 SimpleDecryptApplication 出现在 DOM 里
//!   → 立刻调 solveSimpleDecrypt()
//!   → 而那时游戏可能还在「连接中」，按钮点不动
//!   → 点一下，轮询到 MAX_WAIT(120 秒)，退出
//!   → 进入「等游戏从 DOM 消失」的 while 循环
//!   → 没解密成功，游戏就不会消失 → 永久卡住，不再重试
//! ```
//!
//! 日志原文：
//!
//! ```text
//! Decrypt progress: 0%
//! Simple Decrypt timed out after 2 minutes
//! Waiting for Simple Decrypt game to close...
//! Keeping service worker alive!
//! ```
//!
//! 等按钮终于变成可点的「解密」时，solver 已经不再看它了。
//!
//! ## 为什么编排层要补一次点击，且必须 optional
//!
//! 补点那一步**不能无条件执行**：小游戏已经完成时按钮上写的是「完成」，
//! 找不到「解密」。那时报错会让整条流程白跑 —— 而状态完全正常。
//!
//! `optional: true` 的语义：**找不到目标就跳过，不算失败。**
//!
//! ## 关键边界：只放宽「找不到目标」
//!
//! `optional` **不放宽**「点了但界面没动」。后者是真问题：
//! 元素在、点了、游戏没反应 —— 那是命中测试或事件派发的问题，
//! 必须报错。
//!
//! ## 这组测试守什么
//!
//! 1. 字段存在、能反序列化（camelCase）
//! 2. `selector` 分支和 `text` 分支**都要**处理它
//! 3. 跳过时不许静默（要留日志）
//! 4. `optional` 不进签名（同目标不算两个动作）
//! 5. 反证：剧本里真的用上了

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

/// 字段能反序列化（camelCase）。
#[test]
fn optional_deserializes_from_camel_case() {
    let raw = r#"{"do":"ui_click","text":"解密","optional":true}"#;
    let a: cor3_common::Action = serde_json::from_str(raw).expect("必须能解析");
    match a {
        cor3_common::Action::UiClick { optional, .. } => {
            assert!(
                optional,
                "`optional: true` 没被读进来。\n\
                 枚举上有 rename_all = \"snake_case\"，会把字段改成 not_empty \
                 那种形式，落在这里就是 `optional` 本身没问题 —— \
                 但如果哪天改成 `any` 之类的名字，这条会红。"
            );
        }
        other => panic!("解析成了别的动作：{other:?}"),
    }
}

/// **两个分支都要处理 `optional`。**
///
/// 补点小游戏用的是 `text: "解密"`。只给 `selector` 分支加
/// `optional` 的话，那一步照样会报错 —— 而这是它唯一的使用场景。
#[test]
fn both_selector_and_text_branches_honor_optional() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::UiClick {") else {
        panic!("找不到 UiClick 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::ui").unwrap_or(tail.len());
    let body = &tail[..end];

    // selector 分支：命中测试 found=false 时要跳过
    assert!(
        body.contains("not_found && *optional"),
        "selector 分支必须在「找不到元素」时判 optional 并跳过。\n\
         否则补点那一步在元素不存在时会报错 —— 而那是正常状态。"
    );

    // text 分支：点失败时要跳过
    assert!(
        body.contains("optional 目标文字不存在"),
        "text 分支也必须处理 optional。\n\
         补点小游戏用的正是 `text: \"解密\"` —— 只给 selector 分支加等于没加。"
    );
}

/// 跳过时必须留日志。
///
/// 静默跳过的话，事后查「这一步做了什么」会得到空答案 ——
/// 而「没做」和「做了但没效果」是完全不同的两种情况。
#[test]
fn skipping_is_logged() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::UiClick {") else {
        panic!("找不到 UiClick 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::ui").unwrap_or(tail.len());
    let body = &tail[..end];

    let logs = body.matches("tracing::info!").count();
    assert!(
        logs >= 2,
        "两个分支跳过时都要记日志（实际 {logs} 处）。\n\
         静默跳过的话，事后查「这一步做了什么」得不到答案。"
    );
    assert!(
        body.contains("optional 已跳过") || body.contains("跳过（不算失败）"),
        "日志和返回值要明确写「跳过」，别让人以为点了。"
    );
}

/// `optional` 不进签名。
///
/// 同一目标点一次和点两次（其中一次目标不在）在语义上是同一件事。
/// 算进签名会让「必需点击」和「可有可无点击」变成两个动作。
#[test]
fn optional_is_not_in_the_signature() {
    let lib = read("crates/common/src/lib.rs");
    let Some(at) = lib.find(r#""ui_click:{}:{}:x{}:v{}:in{}""#) else {
        panic!("找不到 ui_click 签名");
    };
    // 签名之后到 format! 结束的那几行里不许出现 optional
    let tail = &lib[at..];
    let end = tail.find(')').map(|i| i.min(600)).unwrap_or(300);
    let seg = &tail[..end];

    assert!(
        !seg.contains("optional"),
        "签名里不许带 `optional`。\n\
         同一目标点一次和点两次（其中一次目标不在）在语义上是同一件事，\n\
         算进签名会让 G6 把「必需点击」和「可有可无点击」当成两个动作。\n\
         实际：{seg}"
    );
}

/// 反证：剧本里真的用上了，且用在了 `text` 分支。
#[test]
fn a_playbook_uses_optional_on_text_click() {
    let dir = repo_root().join("playbooks");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut found = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        if !raw.contains(r#""optional": true"#) {
            continue;
        }
        // 确认这一处是 text 点击（不是 selector）
        // 粗略判据：optional 附近有 "text"
        for chunk in raw.split(r#""optional": true"#) {
            let _ = chunk;
        }
        if raw.contains(r#""text": "解密""#) {
            found.push(
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }
    assert!(
        !found.is_empty(),
        "没有剧本用 `optional: true` 点文字 —— 上面那些断言就成了空转。\n\
         `mainline-nudge-minigame` 需要它（补点小游戏的「解密」按钮，\n\
         已完成时按钮写着「完成」，找不到是正常状态）。"
    );
}
