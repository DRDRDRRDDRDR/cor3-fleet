//! 面板「主线进度」区的守卫。
//!
//! ## 为什么单独一份
//!
//! 面板是整个系统里**唯一给人看的东西**。别处的 bug 会报错、会卡住任务，
//! 面板的 bug 只会让人看到一片「—」然后以为系统没在干活。
//!
//! ## 这一区要回答的问题
//!
//! 「每个号现在卡在哪、为什么不往前走」。这不是装饰：
//!
//! - 六个号的 `system-flow-progress` 从 2026-11-10 起一个字节没动，
//!   全是 `stage:os / completed:false` —— 那个键根本不能当进度用。
//! - 真正的进度在 WS 回执里：`network-map` 的服务器解锁状态、
//!   `sai/get.login.status` 的 hackPower 与防御率。
//!
//! 所以面板必须从**回执**里取数，而不是从那个死掉的 localStorage 键。
//!
//! ## 这组测试守什么
//!
//! 纯文本断言，但每条都指向一个「会让人误判」的具体退化：
//! 1. 区必须存在（否则没人知道该看哪）
//! 2. 必须读 `servers`（否则解锁状态拿不到）
//! 3. 必须算 `hackPower` 与 `serverDefenceRate` 的比值（否则看不出为什么打不开）
//! 4. **不许**把 `system-flow-progress` 当进度源（那正是那个死键）

use std::path::Path;

fn panel_src() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("panel.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 取出「主线进度」那一段渲染代码。
fn mainline_section(src: &str) -> String {
    let Some(at) = src.find("// ---- 主线进度 ----") else {
        return String::new();
    };
    // 到下一个区块标记为止
    let tail = &src[at..];
    let end = tail
        .find("const wfs = data.workflows")
        .unwrap_or(tail.len());
    tail[..end].to_string()
}

#[test]
fn panel_has_a_mainline_section() {
    let src = panel_src();
    assert!(
        src.contains(r#"id="mainline""#),
        "面板必须有主线进度区。没有它，没人知道六个号各卡在哪一步。"
    );
    // 区里必须有这几列，缺任何一列都会让人少一个判断依据
    let sec = mainline_section(&src);
    assert!(!sec.is_empty(), "找不到主线进度的渲染代码");
    for col in ["RM7-E1L2CT", "hackPower", "卡在哪"] {
        assert!(
            sec.contains(col),
            "主线进度表缺少「{col}」这一列。\n它的作用是让人一眼看出卡点，不是罗列状态。"
        );
    }
}

#[test]
fn mainline_section_reads_ws_receipts_not_the_dead_localstorage_key() {
    let sec = mainline_section(&panel_src());
    assert!(!sec.is_empty(), "找不到主线进度的渲染代码");

    // 断言要落在**具体取值**上，不能只查词 —— 查词在注释里也能命中，永远绿。
    let code_only: String = sec
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        code_only.contains("COR3_WS_MAP_DATA") || code_only.contains("mapR"),
        "必须从 `get.map` 的回执里取服务器列表。\n\
         只声明变量、或只查 `servers` 这个词，都拿不到解锁状态。\n\
         实际代码：\n{code_only}"
    );
    assert!(
        code_only.contains("COR3_AUTOJOB_SAI_LOGIN_STATUS"),
        "必须按 `type` 名取登录状态回执。\n\
         靠「累积成数组再取最后一个」分不清 loadout 与 login 两份都有 `data` 的回执 ——\
         第一版就这么错过，面板把 loadout 当成登录状态，hackPower 永远显示「—」。"
    );
    // 数据源必须是 mainline（不受 tasks 50 条窗口限制），否则诊断任务被
    // 后续 keep-alive 挤出窗口后面板只能显示「—」，看着像没跑过主线。
    assert!(
        code_only.contains("data.mainline"),
        "必须用 `data.mainline` 作为主线回执来源。\n\
         `tasks` 只保留最近 50 条，诊断任务几十分钟前跑的就会被挤出窗口，\n\
         面板显示「—」—— 那比没数据更误导，因为数据其实还在库里。"
    );
    assert!(
        code_only.contains("hackTools"),
        "必须读 `hackTools` —— 「有没有 HACK 软件」是打不开服务器的直接原因。"
    );
    assert!(
        code_only.contains("serverDefenceRate"),
        "必须读 `serverDefenceRate` —— 光有 hackPower 不够，要比得出够不够。"
    );

    // 反证方向：不许把那个死键当进度源。
    //
    // 注意：注释里**必须**能提这个键 —— 那正是解释「为什么不用它」的地方。
    // 所以 `code_only` 已经把 `//` 开头的行剥掉了。
    // 第一版没剥，断言命中的是自己的注释，测试永远红。
    assert!(
        !code_only.contains("system-flow-progress"),
        "不许用 `system-flow-progress` 当进度源。\n\
         2026-12-10 实测六个号全是 stage:os / completed:false，\n\
         从 11-10 起一个字节没动 —— 那个键根本不能当进度用。\n\
         命中代码：\n{code_only}"
    );
}

/// 面板必须明确区分「没数据」和「数据是空」。
///
/// ## 这条守的是哪个体验问题
///
/// 2026-12-11 用户贴了一张面板截图：三个号 blocked、六个号全是「—」。
/// 那一片「—」看不出任何东西 —— 分不清是「没跑过」「跑失败了」
/// 还是「脚本坏了」。
///
/// 修法是把三种状态分开写：
///   `无回执`        —— 主线任务跑过但没拿到 WS 回执
///   `blocked：<原因>` —— 账号卡住了，后面跟一条最近的错误
///   `空闲，没在跑主线` —— 真的没跑
///
/// 这条测试钉住这三句话都必须出现在渲染代码里。
#[test]
fn panel_distinguishes_no_receipt_from_empty_data() {
    let sec = mainline_section(&panel_src());
    assert!(!sec.is_empty());

    assert!(
        sec.contains("无回执"),
        "必须有「无回执」这个状态。\n\
         主线任务跑过但没拿到 WS 回执，和「没跑过」是两件事 ——\
         都显示「—」的话，看面板的人分不清该去查脚本还是去查环境。"
    );
    assert!(
        sec.contains("hasReceipt"),
        "必须读后端给的 `hasReceipt` 标记。\n\
         没有它，前端分不清「这条主线任务的 result 里有回执」还是「只有一条错误」。"
    );
    assert!(
        sec.contains("blocked"),
        "blocked 状态要单独一条，且带上最近的错误 —— 那是唯一能看出卡点的信息"
    );
}

/// 反证：真的存在「有主线任务但没回执」这条分支。
#[test]
fn panel_has_a_no_receipt_branch() {
    let sec = mainline_section(&panel_src());
    assert!(!sec.is_empty());
    let Some(at) = sec.find("hasReceipt === false") else {
        panic!(
            "找不到 `hasReceipt === false` 分支。\n\
             这说明面板仍然把「有任务但没回执」和「没任务」混在一起，\
             那正是那片「—」的成因。"
        );
    };
    let seg: String = sec[at..].chars().take(400).collect();
    assert!(
        seg.contains("没拿到回执") || seg.contains("无回执"),
        "这条分支必须写出人能看懂的原因。\n实际：\n{seg}"
    );
}
#[test]
fn mainline_section_slicing_works() {
    let src = panel_src();
    let sec = mainline_section(&src);
    assert!(!sec.is_empty());
    assert!(
        sec.len() < src.len() / 3,
        "切出来的片段太大，多半没切对：{} / {}",
        sec.len(),
        src.len()
    );
    assert!(!sec.contains("wfRows"), "切片串到工作流那一段去了");
}
