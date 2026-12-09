//! `post_message` 动作：给扩展的 isolated world 发消息。
//!
//! ## 为什么需要这个动作
//!
//! 扩展把能力分成两套通道：
//!
//! | 通道 | 谁监听 | 怎么触发 |
//! |---|---|---|
//! | `window[fn]`（MAIN world） | 扩展的 `content-early.js` | `helper_call` |
//! | `window.postMessage` | `content.js`（isolated world） | **`post_message`** |
//!
//! `helper_call` 够不着第二套。而 ICE WALL、解密小游戏这些 solver
//! 全部挂在第二套上。
//!
//! 现场的诱因：seq5 卡在「ICE WALL 破解」全屏小游戏里，显示「等待安全通道_」。
//! `app_close` 关不掉（它不是窗口）、`Escape` 不响应。
//! 而扩展本来就自带 `ice-wall-solver.js`，只要发一条
//! `COR3_AUTOJOB_ENABLE_ICE_WALL_SOLVER` 就会注入并启动。
//!
//! ## 这组测试守什么
//!
//! 1. `type` 必须是封闭清单里的值 —— 放开任意 type 等于给脚本一个
//!    能触发扩展任何内部逻辑的口子，比直接写 JS 还危险。
//! 2. 清单里的每个名字都必须在扩展源码里真实存在 ——
//!    写错一个字母不报错、只是永远不生效，是最难查的一类。
//! 3. 执行器必须真的发出 postMessage，而不是假装成功。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/server 应该有两级父目录")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let p = repo_root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// `type` 必须是封闭清单，且清单要在 Action 校验里被真正用上。
#[test]
fn post_message_types_are_a_closed_set() {
    let src = read("crates/common/src/lib.rs");

    assert!(
        src.contains("POST_MESSAGE_TYPES"),
        "必须有一张封闭清单。放开任意 type 等于给脚本一个能触发扩展任何内部逻辑的口子"
    );
    // 校验必须真的用清单挡。
    //
    // 不能按整行匹配：`cargo fmt` 会把
    //   Action::PostMessage { kind, .. } if !Action::POST_MESSAGE_TYPES.contains(...
    // 拆成三行（模式一行、guard 一行、`{` 一行）。
    // 断言写死换行位置，fmt 一跑就红，而代码本身完全正确 ——
    // 这是「测试在测格式而不是测行为」的典型，必须避免。
    //
    // 正确的找法：先定位 `POST_MESSAGE_TYPES.contains`，
    // 再往前看一小段确认它挂在 PostMessage 分支上。
    let Some(guard_at) = src.find("POST_MESSAGE_TYPES.contains") else {
        panic!(
            "找不到 postMessage 的清单校验。\n\
             有清单但没人用，等于没有：任意 type 都能发出去，\
             那等于给脚本一个能触发扩展任何内部逻辑的口子。"
        );
    };
    let before: String = {
        let start = guard_at.saturating_sub(300);
        src[start..guard_at].to_string()
    };
    assert!(
        before.contains("Action::PostMessage"),
        "清单校验必须挂在 PostMessage 分支上，不能是别的地方。\n实际前置内容：\n{before}"
    );

    // `type` 用 rename 映射到 JSON 的 `type` 键（Rust 里 kind 是关键字外的自由名）。
    assert!(
        src.contains(r#"#[serde(rename = "type")]"#),
        "字段必须 rename 成 `type`，脚本才写得顺手"
    );
}

/// 清单里的每个消息类型都必须在扩展源码里真实存在。
///
/// 写错一个字母不会报错，只会永远不生效 —— 那种失败最难查：
/// 消息发出去了、任务报成功、界面一点反应没有。
#[test]
fn every_post_message_type_exists_in_the_extension() {
    let lib = read("crates/common/src/lib.rs");

    // 从 Rust 常量表里抠出所有 COR3_* 字符串
    let Some(start) = lib.find("pub const POST_MESSAGE_TYPES") else {
        panic!("找不到 POST_MESSAGE_TYPES");
    };
    let block: String = lib[start..].chars().take(1200).collect();
    let types: Vec<String> = {
        let mut out = Vec::new();
        let mut rest = block.as_str();
        while let Some(i) = rest.find('"') {
            let after = &rest[i + 1..];
            let Some(j) = after.find('"') else { break };
            let s = &after[..j];
            if s.starts_with("COR3_") {
                out.push(s.to_string());
            }
            rest = &after[j + 1..];
        }
        out
    };
    assert!(
        types.len() >= 3,
        "清单里应当至少有三个消息类型，实际解析出 {types:?}"
    );

    // 扩展源码目录：仓库外，由部署脚本同步过来。不存在就跳过这条检查，
    // 但在 CI 上它应当存在 —— 不存在时给出明确提示而不是假绿。
    let dir = Path::new(r"C:\cor3-helper-dist");
    if !dir.is_dir() {
        eprintln!(
            "跳过：没找到扩展源码目录 {}。\
             这条测试在部署了扩展的机器上才有意义。",
            dir.display()
        );
        return;
    }

    // 把所有 js 拼成一份文本再查
    let mut all = String::new();
    fn walk(d: &Path, out: &mut String) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().and_then(|s| s.to_str()) == Some("js") {
                if let Ok(t) = std::fs::read_to_string(&p) {
                    out.push_str(&t);
                    out.push('\n');
                }
            }
        }
    }
    walk(dir, &mut all);

    let mut missing = Vec::new();
    for t in &types {
        if !all.contains(t.as_str()) {
            missing.push(t.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "这些消息类型在扩展源码里根本不存在：{missing:?}\n\
         写错一个字母不会报错，只会永远不生效 ——\
         消息发出去了、任务报成功、界面一点反应没有。\n\
         清单里的值必须逐字来自扩展源码。"
    );
}

/// 执行器必须真的发 postMessage，且带上 `'*'` 的 origin。
#[test]
fn executor_actually_posts_the_message() {
    let src = read("crates/node/src/executor.rs");
    let Some(at) = src.find("Action::PostMessage { kind, data } =>") else {
        panic!("执行器里没有 PostMessage 分支");
    };
    let body: String = src[at..].chars().take(900).collect();

    assert!(
        body.contains("window.postMessage"),
        "必须真的调用 window.postMessage。\n实际：\n{body}"
    );
    assert!(
        body.contains("'*'"),
        "必须给 origin 参数，否则 Chrome 会抛 TypeError。\n实际：\n{body}"
    );
    // 不能只拼一条就完事：`data` 有值时要带上，否则需要参数的开关拿不到值。
    assert!(
        body.contains("Some(d)") && body.contains("data:"),
        "带 data 的分支必须存在。\n实际：\n{body}"
    );
}

/// `post_message` 必须登记进 name() 与 signature()。
#[test]
fn post_message_is_registered() {
    let src = read("crates/common/src/lib.rs");
    assert!(
        src.contains(r#"Action::PostMessage { .. } => "post_message""#),
        "name() 里必须有它，否则日志里显示成空串"
    );
    assert!(
        src.contains(r#"Action::PostMessage { kind, .. } => format!("post_message:{kind}")"#),
        "signature() 里必须带上 kind，否则 G6 会把不同消息当成同一个重复动作"
    );
}
