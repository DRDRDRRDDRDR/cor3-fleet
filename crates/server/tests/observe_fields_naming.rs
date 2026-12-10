//! 观察字段的**命名唯一性**：同一个名字不许指两种东西。
//!
//! ## 这条守的是哪个 bug（2026-12-11 发现）
//!
//! `progress` 这个名字被两处共用：
//!
//! | 来源 | `progress` 是什么 |
//! |---|---|
//! | `observe_status` | 面板右上角 `[305/400]` 的分子，**数字** |
//! | `observe_page fields:["progress"]` | `localStorage['system-flow-progress']`，**JSON 对象** |
//!
//! 三处后果：
//!
//! 1. `expect: {"metric":"progress","op":">=","than":25}` 读到的是
//!    `{"sv2":{"stage":"os",...}}`，比较必然失败 —— 判定永远「无法判定」
//! 2. 面板「主线进度」区显示 `(stage 数据)` 而不是真实数字
//! 3. 总管看到一堆形状不同的东西，判断混乱
//!
//! 修法：`observe_page` 的那个字段改名 `flowStage`；
//! `progress` 只留给 `observe_status` 的数字。
//!
//! ## 这组测试守什么
//!
//! 1. `OBSERVE_FIELDS` 里不许再有 `progress`
//! 2. 必须有 `flowStage`
//! 3. 脚本里不许再用 `fields:["progress"]`
//! 4. 提示词里那条判据要用新名字

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("两级父目录")
        .to_path_buf()
}

fn executor_src() -> String {
    let p = repo_root().join("crates/node/src/executor.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// `OBSERVE_FIELDS` 里不许有 `progress`，必须有 `flowStage`。
#[test]
fn observe_page_no_longer_owns_the_name_progress() {
    let src = executor_src();

    // 抓数组本体，**剥掉注释行**。
    //
    // 注释里必须能提「它原来叫 progress」来解释改名原因 ——
    // 那是最有价值的记录。不剥的话断言会命中自己的注释。
    // 这个坑在这个仓库里踩过五次了，判据一直是同一句：
    // 检测规则不能落在检测范围里。
    let Some(at) = src.find("const OBSERVE_FIELDS") else {
        panic!("找不到 OBSERVE_FIELDS");
    };
    let tail = &src[at..];
    let end = tail.find("];").unwrap_or(tail.len());
    let arr: String = tail[..end]
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//") && !t.starts_with("///")
        })
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        !arr.contains(r#""progress""#),
        "`OBSERVE_FIELDS` 里不许再有 `progress`。\n\
         它和 `observe_status` 的数字撞名，会让 expect 判定永远失效、\n\
         面板显示 `(stage 数据)`、总管判断混乱。\n\
         数组实际内容：\n{arr}"
    );
    assert!(
        arr.contains(r#""flowStage""#),
        "必须有 `flowStage`（localStorage 的 stage 数据）。\n\
         删掉它等于丢掉「这个号在哪个系统阶段」这条信息。\n\
         数组实际内容：\n{arr}"
    );
}

/// `observe_expr` 必须把 `flowStage` 映射到 localStorage。
#[test]
fn flow_stage_maps_to_the_localstorage_key() {
    let src = executor_src();
    assert!(
        src.contains(r#""flowStage" =>"#),
        "`observe_expr` 必须有 flowStage 分支"
    );
    // 分支体要读那个 key
    let Some(at) = src.find(r#""flowStage" =>"#) else {
        panic!("找不到分支");
    };
    let seg: String = src[at..].chars().take(300).collect();
    assert!(
        seg.contains("system-flow-progress"),
        "flowStage 要读 `system-flow-progress` 这个 localStorage 键。\n实际：\n{seg}"
    );
}

/// 脚本里不许再用旧字段名。
#[test]
fn playbooks_use_the_new_field_name() {
    let dir = repo_root().join("playbooks");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut bad = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        // 只查 observe_page 的 fields 里有没有 progress
        if raw.contains(r#"fields:["progress"]"#)
            || raw.contains(r#""fields": ["progress""#)
            || raw.contains(r#""fields":["progress""#)
        {
            bad.push(p.display().to_string());
        }
    }
    assert!(
        bad.is_empty(),
        "这些脚本还在用旧字段名 `progress`：\n{}\n\
         `observe_page` 的 progress 已改名 flowStage —— 用它只会拿到空值。",
        bad.join("\n")
    );
}

/// 提示词里那条判据要用新名字，且要提醒别用旧名。
#[test]
fn planner_prompt_uses_the_new_name() {
    let p = repo_root().join("crates/server/src/planner.rs");
    let src = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {e}"));

    assert!(
        src.contains(r#"fields:["flowStage"]"#),
        "提示词里那条判据要改成 flowStage"
    );
    assert!(
        src.contains("已于 2026-12-11 改名"),
        "必须提醒模型「这个字段改过名，别用旧的」——\n\
         训练数据里它看到的可能是旧名，不提醒就会去用 progress 然后拿不到东西。"
    );
}

/// 面板必须从 `observe_status` 的读数取 `[n/m]`，不能从 mainline 的 result。
#[test]
fn panel_reads_progress_from_the_status_reading() {
    let p = repo_root().join("crates/server/src/panel.rs");
    let src = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {e}"));

    assert!(
        src.contains("statusRaw"),
        "面板要读后端给的 `statusRaw`（扁平字段）。\n\
         不能用 `lastStatus.raw` —— overview 的 accounts[] 里没有那个嵌套对象，\n\
         第一版就是这么写错的，整列显示「—」，而剧情进度是验收指标。"
    );
    assert!(
        src.contains("progressCell"),
        "必须有一个专门的进度单元格渲染函数"
    );
    // 那一列要上表
    assert!(
        src.contains("剧情进度"),
        "表头要有「剧情进度」这一列 —— 否则看面板的人不知道哪个数字是剧情推进"
    );
}
