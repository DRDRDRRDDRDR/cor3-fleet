//! `observe_page` 的字段清单必须在三处一致。
//!
//! ## 这条守的是哪次持续制造 blocked（2026-12-12 实测）
//!
//! seq1 的最后失败：
//!
//! > observe_page 只允许 url / flowStage / helper / ... / inputs，收到 progress
//!
//! 追下来是 `planner.rs` 的 `action_catalog()` 里还写着
//! `"url|progress|helper|..."` —— 而 `progress` 在加 `flowStage`
//! 那轮就改名了，代码改了、提示词没改。
//!
//! 后果不是「一次失败」：
//!
//! ```text
//! 总管照提示词派 observe_page fields:["progress"]
//!   → 节点拒掉，任务记 unknown
//!   → unknown 计入 no_progress
//!   → 账号 blocked
//!   → agent 判不出类型（这条错误当时不在分类表里）不解封
//!   → 下一轮总管再派一次同样的调用
//! ```
//!
//! 一处漏改的文档，变成一台持续制造 blocked 的机器。
//!
//! ## 三处清单
//!
//! 1. `crates/node/src/executor.rs` 的 `OBSERVE_FIELDS`（真正执行）
//! 2. `crates/server/src/planner.rs` 的 `action_catalog()`（告诉模型能写什么）
//! 3. `crates/node/src/executor.rs` 里 `observe_page` 分支的 match 臂
//!
//! 第 3 处由编译器保证（match 必须穷尽），所以这里比 1 和 2。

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

/// 从 `OBSERVE_FIELDS` 常量里抽出字段名。
fn executor_fields() -> Vec<String> {
    let src = read("crates/node/src/executor.rs");
    let Some(at) = src.find("const OBSERVE_FIELDS") else {
        panic!("找不到 OBSERVE_FIELDS");
    };
    let tail = &src[at..];
    let end = tail.find("];").map(|i| i + 2).unwrap_or(tail.len());
    let block = &tail[..end];

    let mut out = Vec::new();
    for line in block.lines() {
        let t = line.trim();
        // 字段行形如 `"url",` 或 `"flowStage",`；跳过注释和声明行
        if !t.starts_with('"') {
            continue;
        }
        if let Some(endq) = t[1..].find('"') {
            out.push(t[1..1 + endq].to_string());
        }
    }
    out.sort();
    out
}

/// 从 `action_catalog()` 的 `observe_page` 项里抽字段名。
fn catalog_fields() -> Vec<String> {
    let src = read("crates/server/src/planner.rs");
    let Some(at) = src.find(r#"{"do":"observe_page","fields":["#) else {
        panic!("action_catalog 里找不到 observe_page 的 fields");
    };
    let tail = &src[at..];
    let end = tail.find('}').unwrap_or(tail.len());
    let block = &tail[..end];

    let mut out = Vec::new();
    for line in block.lines() {
        for piece in line.split(',') {
            let t = piece.trim();
            if t.starts_with('"') && t.ends_with('"') && t.len() > 2 {
                out.push(t[1..t.len() - 1].to_string());
            }
        }
    }
    out.sort();
    out
}

/// 两处清单必须完全一致。
#[test]
fn catalog_matches_executor() {
    let ex = executor_fields();
    let cat = catalog_fields();

    assert!(!ex.is_empty(), "抽不到 OBSERVE_FIELDS —— 解析逻辑坏了");
    assert!(
        !cat.is_empty(),
        "抽不到 action_catalog 的字段 —— 解析逻辑坏了"
    );

    let only_ex: Vec<_> = ex.iter().filter(|f| !cat.contains(f)).cloned().collect();
    let only_cat: Vec<_> = cat.iter().filter(|f| !ex.contains(f)).cloned().collect();

    assert!(
        only_cat.is_empty(),
        "**这些字段只在提示词里、执行器不认识**：{only_cat:?}\n\
         模型会照着提示词写它们，而节点会拒掉、任务记 unknown、账号 blocked。\n\
         2026-12-12 实测就是这么把 seq1 推进 blocked 的（提示词里还有 progress，\n\
         而代码里早改名成 flowStage）。"
    );
    assert!(
        only_ex.is_empty(),
        "这些字段执行器支持、但提示词没告诉模型：{only_ex:?}\n\
         不告诉模型等于这个能力不存在 —— 它不会去用。"
    );
}

/// 反证：`progress` 不许出现在 `observe_page` 的字段清单里。
///
/// 它是个特别容易复发的地方：`progress` 在 `observe_status` 的
/// result 里是**合法**的（那是 `[n/m]` 的数字），但在
/// `observe_page` 的 **fields** 里不合法（那里叫 `flowStage`）。
///
/// 两个同名概念分属不同动作，很容易写串。
#[test]
fn progress_is_not_an_observe_page_field() {
    let cat = catalog_fields();
    assert!(
        !cat.contains(&"progress".to_string()),
        "`progress` 不是 observe_page 的字段（那是 observe_status 的 result）。\n\
         observe_page 里对应的是 `flowStage`。\n\
         写串了会让总管的每次观察都失败。\n\
         实际清单：{cat:?}"
    );
}
