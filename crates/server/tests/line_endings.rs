//! 换行符守卫：仓库里的文本文件必须是 LF。
//!
//! 背景：这台机器上 `core.autocrlf=true`，同一个提交在不同机器上检出成 CRLF 再提交回去，
//! 远端就多出一条「内容一样、行尾不同」的历史，合并时看起来整个文件都变了。
//! 根治靠 `.gitattributes` 的 `* text=auto eol=lf`，这两个测试守住它别再退回去：
//!
//! 1. `.gitattributes` 必须存在，且写着 `eol=lf`、把图片和 exe 标成二进制；
//! 2. 受版本管理的文本文件里不许出现 CRLF（谁在 Windows 上直接改文件也会被抓到）。

use std::path::{Path, PathBuf};

/// 仓库根目录：`crates/server` 往上两级。
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/server 应该有两级父目录")
        .to_path_buf()
}

/// 只看这些后缀，二进制与构建产物不扫。
fn is_text_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("rs")
            | Some("toml")
            | Some("md")
            | Some("json")
            | Some("yaml")
            | Some("yml")
            | Some("ps1")
            | Some("sh")
            | Some("cmd")
            | Some("txt")
    ) || matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some("Cargo.lock") | Some(".gitignore") | Some(".gitattributes")
    )
}

/// 构建产物、运行数据、依赖缓存都不属于“源码”，跳过。
fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        "target" | ".git" | "dist" | "data" | ".workbuddy" | "evidence" | "node_modules"
    )
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if skip_dir(name) {
                    continue;
                }
            }
            walk(&path, out);
        } else if ft.is_file() && is_text_file(&path) {
            out.push(path);
        }
    }
}

#[test]
fn gitattributes_pins_lf_and_marks_binaries() {
    let root = repo_root();
    let path = root.join(".gitattributes");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()));

    assert!(
        text.contains("* text=auto eol=lf"),
        ".gitattributes 缺少 `* text=auto eol=lf`，换行符会再次漂移"
    );
    for ext in ["*.png", "*.exe", "*.key"] {
        assert!(
            text.contains(&format!("{ext} binary")),
            ".gitattributes 应把 {ext} 标成 binary，否则二进制会被当文本转换"
        );
    }
}

#[test]
fn tracked_text_files_use_lf() {
    let root = repo_root();
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(
        files.len() > 20,
        "只扫到 {} 个文本文件，路径可能算错了：{}",
        files.len(),
        root.display()
    );

    let mut crlf: Vec<String> = Vec::new();
    for path in &files {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.windows(2).any(|w| w == b"\r\n") {
            let rel = path.strip_prefix(&root).unwrap_or(path);
            crlf.push(rel.display().to_string());
        }
    }

    assert!(
        crlf.is_empty(),
        "这些文件是 CRLF，应改成 LF（检查 core.autocrlf，别让远端再多一条副本）：{crlf:#?}"
    );
}
