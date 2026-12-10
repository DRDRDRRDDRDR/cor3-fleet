//! 操作记忆的守卫：防止六个号重复踩同一个坑。
//!
//! ## 这条守的是什么
//!
//! 2026-12-11 用户原话：
//!
//! > 我希望有一个操作记忆功能防止一个号已经推过的成果其他号的 ai
//! > 还要重新推重复造轮子
//!
//! 现场：六个号各自从零试错。seq1 花 20 分钟发现「先点 NETWORK_MAP
//! 再按 E」不对，seq3 再花 20 分钟发现同一件事，seq5 又来一遍。
//! 更糟的是总管每轮只看当前快照，**没有跨轮记忆**，
//! 于是会反复派同一条已被证明行不通的脚本。
//!
//! ## 修法
//!
//! `Db.lessons` 按**剧情节点**（不是账号）记「谁试过、成没成、为什么失败」。
//! 键用节点而不是账号，是为了跨账号复用 —— 六个号面对的是同一个游戏。
//!
//! 总管提示词里带上这份清单，并明确写「标 ❌ 的不要再派」。
//!
//! ## 这组测试守什么
//!
//! 1. 记忆必须真的在 `finish_task` 里记（那是唯一落库点，放别处会漏）
//! 2. 节点名必须来自脚本名/服务器名，不能是任务 id（每次变，没法聚合）
//! 3. `unknown` 不许记 —— 它意味着「不知道做没做」，记成失败会误导
//! 4. 总管提示词里必须真的有这份记忆，且写明怎么用
//! 5. 反证：删掉提示词里的记忆 → 变红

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

/// 记忆必须在 `finish_task` 里记 —— 那是唯一的落库点。
#[test]
fn lessons_are_recorded_at_the_single_write_point() {
    let src = read("crates/server/src/store.rs");

    // 结构在
    assert!(
        src.contains("pub lessons: Vec<LessonRow>"),
        "Db 必须有 lessons 字段"
    );
    assert!(
        src.contains("pub struct LessonRow"),
        "必须有 LessonRow 结构"
    );

    // 在 finish_task 里记
    let Some(at) = src.find("pub fn finish_task(") else {
        panic!("找不到 finish_task");
    };
    let tail = &src[at..];
    let end = tail.find("\n    pub fn ").unwrap_or(tail.len());
    let body = &tail[..end];
    assert!(
        body.contains("record_lesson"),
        "记忆必须在 `finish_task` 里记。\n\
         那是唯一的落库点 —— 节点回执、超时作废、手动取消都走它。\n\
         放在别的路径上会漏掉一部分，而「漏掉的恰好是失败的那些」最糟。"
    );
}

/// 节点名必须来自脚本名或服务器名，不能是任务 id。
///
/// 任务 id 形如 `t_2026-12-11_seq2_0` / `seq5-mainline-status-998291`，
/// 每次都不一样。用它当键的话每条记忆都是新的，永远聚不到一起 ——
/// 那等于没有记忆。
#[test]
fn lesson_node_is_stable_not_a_task_id() {
    let src = read("crates/server/src/store.rs");
    let Some(at) = src.find("fn record_lesson(") else {
        panic!("找不到 record_lesson");
    };
    let tail = &src[at..];
    let end = tail.find("\n    /// ").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("playbooks"),
        "节点名必须优先用 `result.playbooks[].name`（脚本名）。\n\
         脚本名是稳定的，能跨任务聚合；任务 id 每次变，聚不起来。"
    );
    assert!(
        body.contains("RM7-E1L2CT") || body.contains("serverName"),
        "错误里带服务器名时要补进节点名 ——\n\
         这样「同一脚本对 A 服成功、对 B 服失败」能分开记。"
    );
    assert!(
        !body.contains("task.id") && !body.contains("t.task.id"),
        "节点名**不许**用任务 id。\n\
         它每次都不一样，用它当键等于每条记忆都是新的，永远聚不到一起。"
    );
}

/// `unknown` 不许记进记忆。
///
/// `unknown` 的语义是「不知道做没做」。记成失败会让下次误以为这条路不通，
/// 记成成功更糟（会让人以为走通过）。正确做法是不记，让它保持「没数据」。
#[test]
fn unknown_results_are_not_recorded() {
    let src = read("crates/server/src/store.rs");
    let Some(at) = src.find("fn record_lesson(") else {
        panic!("找不到 record_lesson");
    };
    let tail = &src[at..];
    let end = tail.find("\n    /// ").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("TaskState::Unknown"),
        "必须显式跳过 `unknown`。\n\
         它的语义是「不知道做没做」——记成失败会让下次误判这条路不通，\n\
         记成成功更糟。正确做法是不记。"
    );
    // 跳过要发生在判 ok 之前
    let unknown_at = body.find("TaskState::Unknown").unwrap();
    let ok_at = body.find("let ok =").unwrap_or(usize::MAX);
    assert!(
        unknown_at < ok_at,
        "跳过 unknown 必须在算 ok/失败之前，否则它已经被记成失败了一次"
    );
}

/// 总管提示词里必须真的有这份记忆，且写明怎么用。
#[test]
fn planner_prompt_carries_the_lessons() {
    let src = read("crates/server/src/planner.rs");

    assert!(
        src.contains("lessons_for_planner"),
        "总管必须调 `lessons_for_planner` 拿记忆。\n\
         记了不喂给模型，等于白记。"
    );
    assert!(
        src.contains("操作记忆"),
        "提示词里必须有「操作记忆」这一节 —— 没有标题的话，\n\
         模型会把它当成普通上下文，不会意识到那是「别人试过的结论」。"
    );
    assert!(
        src.contains("别再摸索") || src.contains("直接照做"),
        "对 ✅ 的记忆要明确写「别重复摸索，直接照做」。\n\
         只说「这条成功过」的话，模型可能还是会重新试一遍。"
    );
    assert!(
        src.contains("不要再派") || src.contains("不要派同样的动作"),
        "对 ❌ 的记忆要明确写「不要再派同样的动作」。\n\
         否则模型可能因为「想确认一下」又跑一次，白白浪费一轮额度。"
    );
    // 要有「失败 2 次以上别再试」这种硬判据
    assert!(
        src.contains("2 次") || src.contains("两次"),
        "必须给一个硬判据（失败 2 次以上不许再试）。\n\
         只写「不要重复」太软，模型会自己判断「这次可能不一样」。"
    );
}

/// 面板必须能看到记忆 —— 否则「AI 在不在重复踩坑」没人监督得了。
#[test]
fn panel_shows_the_lessons() {
    let panel = read("crates/server/src/panel.rs");
    assert!(panel.contains(r#"id="lessons""#), "面板必须有操作记忆表");
    assert!(
        panel.contains("data.lessons"),
        "面板必须读 overview 里的 lessons 字段"
    );
    // overview 里要真的给出去
    let store = read("crates/server/src/store.rs");
    assert!(
        store.contains(r#""lessons": lessons"#),
        "overview 必须把 lessons 放进返回的 JSON"
    );
}

/// 反证：记忆真的被喂进提示词，不是只定义了变量。
///
/// 这条查的是「`lessons_text` 这个变量有没有出现在 `format!` 的实参里」。
/// 只定义不插入的话，上面那条 `contains("操作记忆")` 仍会通过
/// （标题在字符串字面量里），但模型实际收不到内容。
#[test]
fn lessons_text_is_actually_interpolated() {
    let src = read("crates/server/src/planner.rs");
    assert!(
        src.contains("lessons_text = lessons_text"),
        "`lessons_text` 必须作为 format! 的具名参数传进去。\n\
         只定义变量不插入的话，提示词里只有标题没有内容 ——\n\
         模型看到的是「## 操作记忆」后面直接跟「## 用法」，一片空白。"
    );
    // 提示词模板里要有占位符
    assert!(
        src.contains("{lessons_text}"),
        "提示词模板里必须有 `{{lessons_text}}` 占位符"
    );
}
