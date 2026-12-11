//! 剧本模板变量完整性守卫。
//!
//! ## 这条守的是我用工具改剧本时的反复失误（2026-12-11，一晚三次）
//!
//! 用 Python 脚本插步骤、改 `note` 的时候，字符串里的 `${serverId}`
//! 会被当成「Python 的格式化占位符」吃掉，写回去就变成空串：
//!
//! ```text
//! 想写             写出来
//! "${serverId}" -> ""
//! ```
//!
//! 后果：`helper_call` 的 args 变成 `[""]`，游戏回
//! `Validation failed: serverId should not be empty`。
//! 而那一步会一直跑到失败，看起来像「游戏侧不接受参数」——
//! 排查方向完全错。
//!
//! 三次现场：
//!   1. `mainline-buy-software` 的 `ui_scroll_to.inside`（空串）
//!   2. `mainline-act3-files` 的 `GetLoginStatus` args（空串）
//!   3. 同类
//!
//! 这类错误**不会**被剧本解析器抓到 —— `[""]` 是合法的 JSON，
//! 也是个合法的 args。只有跑起来才会发现，而那时错误信息指向游戏。
//!
//! ## 判据
//!
//! 剧本里凡是 `defaults` 声明了某个参数，正文里必须有 `${那个参数}`。
//! 声明了却一次都没用，要么是忘用了，要么是被工具吃掉了。
//!
//! 这条不能证明「所有占位符都完好」，但能抓住最常见的那种：
//! 参数声明了、却没在任何 args 里出现。

use std::path::Path;

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("两级父目录")
        .to_path_buf()
}

fn playbook_paths() -> Vec<std::path::PathBuf> {
    let dir = repo_root().join("playbooks");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut v: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    v.sort();
    v
}

/// 每个 `defaults` 声明的参数，正文里都要有对应的 `${参数}`。
#[test]
fn every_default_is_referenced_somewhere() {
    let mut problems = Vec::new();

    for p in playbook_paths() {
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(defs) = v.get("defaults").and_then(|d| d.as_object()) else {
            continue;
        };
        for key in defs.keys() {
            let needle = format!("${{{key}}}");
            if !raw.contains(&needle) {
                problems.push(format!(
                    "{}: defaults 声明了 `{key}`，但正文里没有 `{needle}`",
                    p.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
    }

    assert!(
        problems.is_empty(),
        "这些剧本声明了参数却没用 —— 大概率是被工具改坏了（`${{x}}` 变成空串）。\n\
         这类错误不会被剧本解析器抓到（`[\"\"]` 是合法 JSON），\n\
         只有跑起来才会发现，而那时错误信息指向游戏侧，排查方向全错。\n\n\
         {}",
        problems.join("\n")
    );
}

/// 不许出现空字符串的 args 元素。
///
/// `"args": [""]` 几乎一定是模板变量被吃掉的产物。
/// 真有「传个空字符串」的需求时，那个参数应该写进 defaults 并给个非空默认值。
#[test]
fn no_empty_string_args() {
    let mut bad = Vec::new();

    for p in playbook_paths() {
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(steps) = v.get("steps").and_then(|s| s.as_array()) else {
            continue;
        };
        for (i, st) in steps.iter().enumerate() {
            let Some(args) = st.get("args").and_then(|a| a.as_array()) else {
                continue;
            };
            for a in args {
                if a.as_str() == Some("") {
                    bad.push(format!(
                        "{} 第 {i} 步: args 里有空字符串",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
            }
        }
    }

    assert!(
        bad.is_empty(),
        "这些步骤的 args 里有空字符串 —— 模板变量很可能被工具吃掉了。\n\
         实测后果：游戏回 `Validation failed: serverId should not be empty`，\n\
         而错误信息指向游戏侧，让人去查协议而不是查剧本。\n\n{}",
        bad.join("\n")
    );
}
