//! 部署演练守卫：文档里的参数必须真的有人读，代码读的参数必须写进文档。
//!
//! 「照着 README 做一遍能起来」这件事没法自动验证——真照做要一台干净的机器、
//! 一个真网关、六个真浏览器环境。能自动验证的是它的**前提**，也就是文档与自己是否一致：
//!
//! 1. 文档里出现的每个 `COR3_*` 都真的有人读（代码里的 `env_or` / `env::var`，
//!    或网关的 `.env.example`），不许出现「文档里有、程序不认」的变量——
//!    新人照着填一晚上，最后发现这个变量根本没有代码读它；
//! 2. 反过来，代码读的每个 `COR3_*` 都必须写进 `docs/DEPLOY.md`，
//!    否则新加一个开关就等于默认没人配；
//! 3. 三段的顺序是网关 → 服务器 → 节点，且 README 与 DEPLOY 两份口径一致
//!    （反了起不来，但报错看着像代码坏了）；
//! 4. 参数对照表确实存在：三个密钥各自「谁生成 → 写在哪 → 谁用」写在同一处，
//!    这是最容易串的三个值。
//!
//! 这些测试只读文件，不起服务器、不碰浏览器。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/server 应该有两级父目录")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()))
}

/// 扩展里 `chrome.storage.sync` 的开关名，长得像环境变量但不是——
/// 它们在 `crates/node/src/executor.rs` 里是字符串常量，没有任何代码用 `env::var` 读它们。
/// 列在这里是有意的：加新条目要顺手确认它真的不是环境变量。
const EXTENSION_STORAGE_KEYS: &[&str] = &["COR3_DAILY_HACK_DISABLE_TOGGLE", "COR3_FETCH_DAILY_OPS"];

/// 从一段文字里抓 `COR3_XXX`。手写扫描而不是引 regex：
/// 只需要「找到前缀 → 向后吃大写字母数字下划线」这一条规则。
fn env_names_in(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 5 <= bytes.len() {
        if &bytes[i..i + 5] == b"COR3_" {
            let start = i;
            let mut end = i + 5;
            while end < bytes.len() {
                let c = bytes[end];
                if c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_' {
                    end += 1;
                } else {
                    break;
                }
            }
            // 只有前缀（`COR3_`）或「一组变量」（`COR3_UPSTREAM_*`）不算变量名；
            // 占了位的 `COR3_<名字>` 同理（扫到 `COR3_` 就停，末尾是下划线）。
            let raw = &text[start..end];
            if raw.ends_with('_') {
                i = end;
                continue;
            }
            if raw.len() > 5 {
                out.insert(raw.to_string());
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// 代码里真被读的变量名：`env_or("X"` 与 `env::var("X")` 两种写法。
fn env_names_read_by_code() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for file in walk(&repo_root().join("crates"), "rs") {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for marker in ["env_or(\"", "env::var(\"", "env::var_os(\""] {
            let mut rest = text.as_str();
            while let Some(pos) = rest.find(marker) {
                let after = &rest[pos + marker.len()..];
                if let Some(end) = after.find('"') {
                    let name = &after[..end];
                    if name.starts_with("COR3_") {
                        out.insert(name.to_string());
                    }
                }
                rest = after;
            }
        }
    }
    out
}

/// `gateway/.env.example` 里声明的变量（网关那边由 LiteLLM 的 `os.environ/...` 读，
/// 不在 Rust 代码里出现）。
fn env_names_in_gateway_env() -> BTreeSet<String> {
    env_names_in(&read("gateway/.env.example"))
}

fn walk(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(name, "target" | ".git" | "data" | "dist") {
                continue;
            }
            out.extend(walk(&path, ext));
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
    out
}

/// 文档里提到的每个 `COR3_*` 都必须有人读。
#[test]
fn docs_only_mention_env_vars_someone_reads() {
    let known: BTreeSet<String> = env_names_read_by_code()
        .union(&env_names_in_gateway_env())
        .cloned()
        .chain(EXTENSION_STORAGE_KEYS.iter().map(|s| s.to_string()))
        .collect();

    let mut docs = vec![repo_root().join("README.md")];
    docs.extend(walk(&repo_root().join("docs"), "md"));

    let mut unknown: Vec<String> = Vec::new();
    for doc in docs {
        let Ok(text) = std::fs::read_to_string(&doc) else {
            continue;
        };
        for name in env_names_in(&text) {
            if !known.contains(&name) {
                unknown.push(format!(
                    "{} 里的 {name}",
                    doc.strip_prefix(repo_root()).unwrap_or(&doc).display()
                ));
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "文档提到了没人读的变量（照着填也不会生效）：\n  {}",
        unknown.join("\n  ")
    );
}

/// 代码读的每个 `COR3_*` 都必须写进部署文档，否则等于默认没人配。
#[test]
fn every_env_var_the_code_reads_is_documented() {
    let deploy = read("docs/DEPLOY.md");
    let documented = env_names_in(&deploy);
    let missing: Vec<String> = env_names_read_by_code()
        .into_iter()
        .filter(|n| !documented.contains(n))
        .collect();
    assert!(
        missing.is_empty(),
        "这些变量代码会读，但 docs/DEPLOY.md 里没有（新人照做也不会配）：\n  {}",
        missing.join("\n  ")
    );
}

/// 三段顺序：网关 → 服务器 → 节点。反了不是起不来，而是「起来了但一直重试」。
#[test]
fn drill_runs_gateway_before_server_before_node() {
    for (file, heads) in [
        ("README.md", ["### 1. 网关", "### 2. 服务器", "### 3. 节点"]),
        (
            "docs/DEPLOY.md",
            ["## 1. 起网关", "## 2. 起服务器", "## 3. 起节点"],
        ),
    ] {
        let text = read(file);
        let positions: Vec<usize> = heads
            .iter()
            .map(|h| {
                text.find(h)
                    .unwrap_or_else(|| panic!("{file} 里找不到小节标题「{h}」"))
            })
            .collect();
        assert!(
            positions[0] < positions[1] && positions[1] < positions[2],
            "{file} 里三段的顺序不对（必须 网关 → 服务器 → 节点）：{positions:?}"
        );
    }
}

/// 参数对照表要在：三个密钥串了是「明明填了却一直 401」的最常见原因。
#[test]
fn parameter_table_names_all_three_secrets() {
    let deploy = read("docs/DEPLOY.md");
    let start = deploy
        .find("### 0.1 参数在三段之间怎么传")
        .expect("docs/DEPLOY.md 缺「参数在三段之间怎么传」小节");
    let section = &deploy[start..];
    for needle in [
        "COR3_GATEWAY_MASTER_KEY",
        "COR3_ADMIN_TOKEN",
        "COR3_REGISTER_CODE",
        "COR3_GATEWAY_TOKEN",
        "bitbrowserKeyFile",
    ] {
        assert!(
            section.contains(needle),
            "参数对照表里应当写清 {needle} 的来源与去向"
        );
    }
    // 三列必须在同一张表里：谁生成 / 写在哪 / 谁用
    for col in ["谁生成", "写在哪", "谁用"] {
        assert!(section.contains(col), "参数对照表缺「{col}」这一列");
    }

    // README 也要给出自己的口径，并且指向详细文档
    let readme = read("README.md");
    assert!(
        readme.contains("## 部署演练：从零到六个号"),
        "README 缺部署演练小节"
    );
    assert!(
        readme.contains("参数只在这几处传"),
        "README 缺参数对照表"
    );
    assert!(
        readme.contains("docs/DEPLOY.md"),
        "README 的演练里应当指向 docs/DEPLOY.md 的细节"
    );
}

/// 演练必须真的是只读的：两份文档都得要求演练期间关调度器。
///
/// 这一条不是排版洁癖——调度器默认 `on`，账号一注册它就按表派活（先派卖货与收远征）。
/// 文档里少写这一句，新人第一遍演练就在六个真号上跑了写动作。
#[test]
fn drill_asks_you_to_leave_the_scheduler_off() {
    for file in ["README.md", "docs/DEPLOY.md"] {
        let text = read(file);
        assert!(
            text.contains("COR3_SCHEDULER=off"),
            "{file} 没要求演练期间 `COR3_SCHEDULER=off`，账号一上线调度器就会派写动作"
        );
        assert!(
            text.contains("valuable-seller") || text.contains("卖"),
            "{file} 应当说清「不关它会派什么」——只写「建议关掉」没人会关"
        );
    }
    let deploy = read("docs/DEPLOY.md");
    assert!(
        deploy.contains("打开调度器"),
        "docs/DEPLOY.md 的核对清单应当有「验完之后打开调度器」这一步"
    );
}

/// 扫描器自证：故意喂一个不存在的变量名，`env_names_in` 必须抓得到——
/// 否则上面两条测试可能只是「永远返回空」。
#[test]
fn env_scanner_finds_names_and_ignores_bare_prefix() {
    let found = env_names_in(
        "设 `COR3_FAKE_VAR_X`，或整组 `COR3_UPSTREAM_*`，或 `COR3_`、`COR3_<名字>`，还有 cor3_lower",
    );
    assert!(found.contains("COR3_FAKE_VAR_X"), "应当抓到完整变量名");
    assert!(
        !found.contains("COR3_UPSTREAM"),
        "`COR3_UPSTREAM_*` 是「一组变量」的写法，不该被当成一个具体的名字"
    );
    assert!(
        !found.iter().any(|n| n == "COR3_"),
        "只有前缀的 `COR3_` 不该被当成变量名"
    );
    assert!(
        found.len() == 1,
        "只应抓到那一个真变量名，实际：{found:?}"
    );
}
