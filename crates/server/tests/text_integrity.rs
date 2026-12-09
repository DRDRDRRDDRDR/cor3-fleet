//! 中文不许被写坏成问号的守卫。
//!
//! ## 这条守的是哪次事故
//!
//! 2026-12-09 查「脚本失败信息为什么不带底层原因」，翻源码才发现
//! `crates/node/src/executor.rs` 里有 58 行中文变成了 `???`。
//!
//! 坏的不是注释，**用户能看到的错误信息也一起坏了**：
//!
//! ```text
//! format!("??????{want}?")        // 本该是「文本里出现「{want}」」
//! reason:'???'                    // 本该是「元素不存在」
//! "?? {sel} ???????? 3 ??{what}?" // 本该是「点击 {sel} 之后没有生效：等 3 秒仍…」
//! ```
//!
//! 这就是为什么错误串一直显示成一串问号。前几轮我以为是二进制没重编，
//! 反复重建、反复部署到两台机器，全白费 —— **源头在字节层就是坏的。**
//!
//! ## 根因
//!
//! 改文件时用了 `$code | & python.exe -`：把一段含中文的 Python 源码
//! 通过 PowerShell 管道喂给 python。PowerShell 管道按控制台代码页转码，
//! 非 ASCII 字符在到达 python 之前就变成了 `?`，python 忠实地把 `?` 写进文件。
//!
//! 这种损坏**编译器不会报错**：`?` 在 Rust 字符串和注释里都是合法字符。
//! 它安静地发布、安静地部署、安静地让日志变成天书。
//!
//! ## 判据
//!
//! 连续三个问号。正常中文写作里不会出现这种串（省略号是 `…` 或 `。。。`，
//! 问句是单个 `？`）。它只会出现在两种场合：被转码毁掉的文本，
//! 或者故意写出来占位的 `???` —— 后者在本仓库里没有正当理由。
//!
//! ## 为什么要连 JSON 和 Markdown 一起扫
//!
//! 脚本（`playbooks/*.json`）里的 `note` 和 `text` 也全是中文，
//! 一样会经过这条管道。文档里的中文同样会坏，而文档坏了比代码坏更隐蔽：
//! 没人会去核对历史文档的字。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/server 应该有两级父目录")
        .to_path_buf()
}

/// 递归收集指定扩展名的文件，跳过 `target/`。
fn collect(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if p.is_dir() {
            // `target/` 里是构建产物，中文被怎么处理都不关源码的事。
            if name == "target" || name == ".git" {
                continue;
            }
            collect(&p, exts, out);
        } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
            if exts.contains(&ext) {
                out.push(p);
            }
        }
    }
}

/// 找出所有含连续三个问号的行，返回 `相对路径:行号  行首片段`。
///
/// 抽成独立函数是为了让反证测试能直接喂假数据，
/// 而不是靠「改坏真文件再改回来」这种会留下痕迹的做法。
fn damaged_lines(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    // **跳过本文件。**
    //
    // 本文件必须写出 `???` 才能说明它在守什么（反证测试甚至要造一个
    // 含 `???` 的临时文件）。扫描规则本身出现在被扫范围里，
    // 就会永远报红 —— 这个仓库已经踩过三次同类坑，
    // 判据是同一句：检测规则不能落在检测范围之内。
    let skip = root.join("crates/server/tests/text_integrity.rs");
    for f in files {
        if *f == skip {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            if line.contains("???") {
                let rel = f.strip_prefix(root).unwrap_or(f);
                let head: String = line.trim().chars().take(70).collect();
                out.push(format!("{}:{}  {head}", rel.display(), i + 1));
            }
        }
    }
    out.sort();
    out
}

/// 源码、脚本、文档，一个 `???` 都不许有。
#[test]
fn no_text_is_mangled_into_question_marks() {
    let root = repo_root();
    let mut files = Vec::new();
    for dir in ["crates", "playbooks", "docs"] {
        let p = root.join(dir);
        if p.is_dir() {
            collect(&p, &["rs", "json", "md"], &mut files);
        }
    }
    assert!(
        !files.is_empty(),
        "一个待检文件都没找到，扫描器本身坏了：{}",
        root.display()
    );

    let bad = damaged_lines(&root, &files);
    assert!(
        bad.is_empty(),
        "有 {} 行中文被写坏成问号：\n{}\n\n\
         这类损坏编译器不会报错 —— `?` 在 Rust 字符串和注释里都合法。\n\
         典型成因是把含中文的脚本通过 `$code | python -` 管道喂给解释器，\n\
         PowerShell 按控制台代码页转码，非 ASCII 字符在到达解释器之前就变成了 `?`。\n\
         改文件请用写入工具或带 BOM 的 UTF-8 文件，不要走管道。",
        bad.len(),
        bad.join("\n")
    );
}

/// 反证：扫描器不能永远返回空。
///
/// 如果 `damaged_lines` 本身写坏了（比如判断条件恒假），
/// 上面那条测试永远绿，等于没守。这里喂一个已知含 `???` 的临时文件，
/// 要求正好抓到它、带行号、且不误报干净文件。
#[test]
fn scanner_detects_and_does_not_over_report() {
    let dir = std::env::temp_dir().join("cor3-text-integrity-scan");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("nested")).unwrap();

    // 一条被转码毁掉的注释、一条被毁掉的错误串
    std::fs::write(
        dir.join("nested").join("broken.rs"),
        "fn f() {\n    // ????????\n    let e = \"???\";\n}\n",
    )
    .unwrap();
    // 干净文件：单个问号、中文省略号、正常问句，都不该被抓
    std::fs::write(
        dir.join("clean.rs"),
        "fn g() {\n    // 这是正常的中文，可以吗？\n    let s = \"等待…\";\n}\n",
    )
    .unwrap();

    let mut files = Vec::new();
    collect(&dir, &["rs"], &mut files);

    let found = damaged_lines(&dir, &files);
    assert_eq!(
        found.len(),
        2,
        "应该正好抓到 broken.rs 的两行，实际：{found:?}"
    );
    assert!(
        found.iter().all(|l| l.contains("broken.rs")),
        "不许误报干净文件，实际：{found:?}"
    );
    assert!(
        found[0].contains("nested") && found[0].contains(":2"),
        "要带相对路径与行号，实际：{}",
        found[0]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 用户能看到的错误串必须是中文，不能是空壳。
///
/// 这条守的是比 `???` 更隐蔽的一类退化：字符串还在，但内容被换成了
/// 没有信息量的占位（`"error"`、`"failed"`、`""`）。
/// 2026-12-09 之前执行 agent 判不出失败类型，就是因为错误串只有
/// 「脚本 X 第 N 步失败」而没有底层原因，于是全部落进 Unknown 不解封。
///
/// 判据：节点侧给用户看的错误必须带 `{e:#}` 或具体原因，
/// 不能只有 `format!("...失败")` 这种光秃秃的一句。
#[test]
fn playbook_failure_carries_the_underlying_reason() {
    let path = repo_root().join("crates/node/src/executor.rs");
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()));

    // 脚本失败的那条错误串必须把底层错误接上去。
    // `step_error` 是唯一出口，它必须用 `{e:#}` 而不是 `{e}`：
    // `{e}` 只给最外层一句话，`{e:#}` 才把 anyhow 的整条因果链打出来。
    assert!(
        src.contains("fn step_error"),
        "找不到 step_error —— 脚本失败的错误串没有统一出口，\
         会散落在各处各写各的，正是这类改动最容易退化的地方"
    );

    let after = src
        .split("fn step_error")
        .nth(1)
        .expect("step_error 后面应该有函数体");
    let body: String = after.chars().take(1200).collect();
    assert!(
        body.contains("{e:#}"),
        "step_error 必须用 {{e:#}} 把底层原因带出来。\n\
         用 {{e}} 只会得到最外层一句话，执行 agent 判不出失败类型，\n\
         账号就会一直停在 blocked。\n实际函数体：\n{body}"
    );
}
