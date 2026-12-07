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
/// 剥掉 `//` 行注释。
///
/// 为什么必须剥：这个扫描器会读 `crates/**/*.rs`，**包括它自己所在的这个测试文件**。
/// 它的注释里举了 `COR3_X` 这种「示例变量名」，不剥掉就会被当成「代码真的在读」，
/// 于是文档里写个不存在的变量也能过。同一类坑还有测试里的
/// `env::var("COR3_FAKE_VAR_X")` —— 那是造数据，不是生产代码在读。
fn strip_line_comments(text: &str) -> String {
    text.lines()
        .map(|l| {
            // 只处理「整行或行内出现 //」的简单情形。Rust 的字符串里也可能有 `//`，
            // 但那些地方（URL 之类）不以 COR3_ 开头，剥多剥少都不影响判断。
            match l.find("//") {
                Some(i) => &l[..i],
                None => l,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn env_names_read_by_code() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for file in walk(&repo_root().join("crates"), "rs") {
        let Ok(raw) = std::fs::read_to_string(&file) else {
            continue;
        };
        let stripped = strip_line_comments(&raw);
        let text = stripped.as_str();
        // 三种写法：
        // 1. `env_or("COR3_X", ...)`、`env::var("COR3_X")`、`env::var_os("COR3_X")`
        //    —— 直接读；
        // 2. 变量名放在常量表里（`const ENV_OVERRIDES: [(&str, &str); 3] = [("COR3_X", ...)]`），
        //    再由循环统一读。节点的三处覆盖就是这么写的。
        //
        // 第 2 种不能只扫 `env::var` —— 否则文档里写了 `COR3_SERVER`，
        // 守卫会说「没人读」，而实际上循环真的在读。反过来，
        // 也不能为此放宽成「任何以 COR3_ 开头的字符串都算」——
        // 那样文档写错一个字母也照样能过，守卫就废了。
        // 这里认的是「在数组/元组里成对出现的字符串字面量」这个形态。
        for marker in ["env_or(\"", "env::var(\"", "env::var_os(\""] {
            let mut rest = text;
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
        // 常量表形态：变量名写在元组的第一项，例如一个常量数组里的
        // `（双引号 COR3_ 开头的名字，逗号，双引号 字段名）` 这种成对结构。
        // 必须**成对**才认。
        //
        // 不能放宽成「任何以 COR3_ 开头的字符串」：测试文件里有假变量名，
        // 文档字符串里还有 `COR3_SCHEDULER=off` 这种赋值写法，
        // 放宽了会把它们当成人真的在读的变量名，守卫就失去意义了。
        let mut rest = text;
        // 拼出来而不是直接写成字面量：这个文件自己也含有那个形状，
        // 写死会让扫描器扫到自己（`text` 是本文件时），把注释里的示例当成真变量。
        let needle = format!("({}{}", '"', "COR3_");
        while let Some(pos) = rest.find(&needle) {
            let after = &rest[pos + 2..];
            let Some(q1) = after.find('"') else { break };
            let name = &after[..q1];
            let tail = &after[q1 + 1..];
            // 后面必须是 `, "` —— 即这是元组的第一项
            if tail.trim_start().starts_with(", \"") && name.starts_with("COR3_") {
                out.insert(name.to_string());
            }
            rest = &rest[pos + 2 + q1 + 1..];
            if rest.is_empty() {
                break;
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
    assert!(readme.contains("参数只在这几处传"), "README 缺参数对照表");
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
    assert!(found.len() == 1, "只应抓到那一个真变量名，实际：{found:?}");
}

/// 扫描器必须认得「变量名写在常量表里、由循环统一读」这种形态。
///
/// 节点的三处环境变量覆盖就是这么写的（`ENV_OVERRIDES: [(&str, &str); 3]`），
/// 如果扫描器只认 `env::var("...")`，文档里写 `COR3_SERVER` 就会被误判成
/// 「没人读」——守卫报假警，人就会去改文档而不是改代码，最后把真问题掩盖掉。
#[test]
fn env_scanner_sees_names_in_const_tables() {
    let src = include_str!("../../node/src/main.rs");
    let found = env_names_read_by_code();
    // 这三个名字在 node/src/main.rs 里只出现在 ENV_OVERRIDES 常量表中
    for name in ["COR3_SERVER", "COR3_REGISTER_CODE", "COR3_BITBROWSER_URL"] {
        assert!(
            src.contains(name),
            "{name} 应当出现在 node/src/main.rs（本测试的前提）"
        );
        assert!(
            found.contains(name),
            "扫描器没认出常量表里的 {name}，文档写了会被误判成没人读"
        );
    }
}

/// README 里必须有「还没做」这一节。
///
/// 这条是**事故后补的**：2026-12-07 把 README 从 1894 行砍到 203 行那次，
/// 「还没做」与「主线卡在哪」整段被误删且没人发现——它不在任何测试的射程里。
/// 结果是最该被看见的欠账（seq2 的 3.01 缺口、三份待核实脚本、两条待真号回答的预期）
/// 从门面上消失了，直到第二天翻 git 历史才找回来。
///
/// 只钉「标题在」，不钉具体条目：待办会随进展增删，写死内容会让每条都变成改测试的负担。
/// 但几个关键小节的名字要留着——它们是欠账的分类，删掉分类等于让人重新想一遍该记什么。
#[test]
fn readme_keeps_the_todo_section() {
    let readme = read("README.md");
    assert!(
        readme.contains("## 还没做"),
        "README 缺「还没做」——那是待办的唯一记录处，删掉等于把欠账藏起来"
    );
    for sub in ["### 主线卡在哪", "### 接网关之后要盯的三件事"] {
        assert!(
            readme.contains(sub),
            "README 缺小节「{sub}」——它记的是主线缺口与上线后要盯的事，不能跟着重构一起没"
        );
    }
    // 「还没做」里至少要提到那几份等现场核实的脚本，否则这一节就空了
    assert!(
        readme.contains("market-refresh-steps") || readme.contains("valuable-sell-steps"),
        "「还没做」里没提任何待核实的脚本，这一节可能只剩个空壳"
    );
}

/// 重构前 README 的每一节，现在都必须在某处有归宿。
///
/// 2026-12-07 把 README 从 1894 行砍成产品首屏时，**四节被静默丢掉**：
/// 「还没做」「已实现」「测试」以及部分运行时说明。前两节第二天靠翻 git 历史找回来，
/// 「已实现 / 测试」直到 12-08 才补进 `docs/FEATURES.md`——中间那几天，
/// 没人能从仓库里看出「这个系统到底做到了什么程度」。
///
/// 这条守卫的写法：列出重构前存在、且**必须继续存在**的小节名，
/// 逐个到「README + docs 全部 markdown」里找。找不到就失败。
/// 不写死"必须在哪个文件"——搬家是正常的，消失才是事故。
#[test]
fn every_old_readme_section_has_a_home() {
    // 重构前（816e8b5~1）的二级标题里，这些内容不能消失。
    // 没列进来的：`结构`（已并入「仓库结构」）、`进度`/`未推送`（在 CHANGELOG / OPERATIONS）、
    // `网关：换的是上游` (改写成「网关配置」)、`部署演练`/`构建`/`许可`（README 里还在）。
    let must_exist = [
        ("已实现", "功能清单——否则没人知道做到了什么"),
        ("测试", "测试覆盖——否则不知道哪些行为被守着"),
        ("还没做", "待办——欠账的唯一记录处"),
        ("面板", "面板怎么用"),
        ("自动刷是怎么跑的", "调度器实际怎么干活"),
        ("两条硬规矩", "不可改的红线"),
        ("协议", "节点与服务器之间的消息约定"),
        ("护栏", "G1–G10 各自拦什么"),
    ];

    // 把所有 markdown 拼成一份，标题按「## 名字」找（允许后缀，如「已实现」匹配「## 已实现」）
    let mut corpus = std::fs::read_to_string(repo_root().join("README.md")).unwrap_or_default();
    for f in walk(&repo_root().join("docs"), "md") {
        if let Ok(t) = std::fs::read_to_string(&f) {
            corpus.push_str(&t);
        }
    }

    let mut missing = vec![];
    for (name, why) in must_exist {
        // 找 `## name` 或 `### name`（有的会降级成三级标题）
        let needle2 = format!("## {name}");
        let needle3 = format!("### {name}");
        if !corpus.contains(&needle2) && !corpus.contains(&needle3) {
            missing.push(format!("{name}（{why}）"));
        }
    }
    assert!(
        missing.is_empty(),
        "这些小节在 README 与 docs 里都找不到了——重构时被静默丢掉过一次，别再丢：\n  {}",
        missing.join("\n  ")
    );
}
