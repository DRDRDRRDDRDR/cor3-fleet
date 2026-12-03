//! 两条硬规矩的源码守卫。
//!
//! README 写着「绝不刷新、绝不导航、绝不自己打开环境」，但规矩写在文档里是拦不住人的——
//! 顺手补一个 `Page.reload` 调试，跑起来就把登录态刷掉了。所以这里直接扫节点源码：
//! 导航、刷新、关闭环境这三类 CDP / 指纹浏览器调用，一个都不许出现在 `crates/node/src` 里。
//!
//! 为什么是扫字面量而不是查类型：这些调用都是拼字符串发给 CDP 的
//! （`rpc("Page.navigate", ...)`），编译期没有痕迹，只能按文本守。
//! 已知的代价是注释里也不能出现这几个词，改了它们会连带改注释——那正好，提醒改的人这是红线。

use std::path::{Path, PathBuf};

/// 禁用调用：字面量 + 它会造成什么。
const FORBIDDEN: &[(&str, &str)] = &[
    ("Page.navigate", "导航到别的地址，会重走授权"),
    ("Page.reload", "刷新页面，会重走授权"),
    ("browser-close", "关闭指纹浏览器环境，会丢登录态"),
];

fn node_src() -> PathBuf {
    // CARGO_MANIFEST_DIR = crates/server
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/server 的上一层是 crates")
        .join("node")
        .join("src")
}

/// 递归收集 .rs 文件。
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// 找出含有该字面量的行，返回 `文件:行号`。
fn hits(dir: &Path, needle: &str) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(dir, &mut files);
    let mut out = Vec::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            if line.contains(needle) {
                out.push(format!("{}:{}", f.display(), i + 1));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn node_never_navigates_reloads_or_closes_environments() {
    let src = node_src();
    assert!(src.is_dir(), "找不到节点源码目录 {}", src.display());

    let mut bad = Vec::new();
    for (needle, why) in FORBIDDEN {
        for hit in hits(&src, needle) {
            bad.push(format!("{hit}  <- {needle}（{why}）"));
        }
    }
    assert!(
        bad.is_empty(),
        "节点源码里出现了硬规矩禁止的调用，删掉它：\n{}",
        bad.join("\n")
    );
}

#[test]
fn scanner_is_not_always_empty() {
    // 反证：扫描器本身要是坏的，上面那项永远通过，等于没守。
    let dir = std::env::temp_dir().join("cor3-hard-rules-scan");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    std::fs::write(
        dir.join("nested").join("fake.rs"),
        "let x = rpc(\"Page.reload\", json!({}));\n",
    )
    .unwrap();

    let found = hits(&dir, "Page.reload");
    assert_eq!(found.len(), 1, "应该正好抓到一行，实际 {found:?}");
    assert!(found[0].ends_with("fake.rs:1"), "要带行号，实际 {found:?}");
    assert!(hits(&dir, "Page.navigate").is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
