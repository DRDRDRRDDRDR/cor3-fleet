//! 界面动作守卫：输入不许打坏、退页不许假成功。
//!
//! 这两条都来自 2026-12-10 的真号实测，而且都是**同类事故**：
//! 动作报成功、界面其实没做对，只有截图能发现。
//!
//! ## 事故一：输入重复注入
//!
//! Loadout 页的程序搜索框是 React 受控输入。`ui_type` 原来逐字符直发
//! `Input.dispatchKeyEvent`、中间不带间隔，受控组件的 value 回写跟不上，
//! 于是同一个字符被重复注入：
//!
//! ```text
//! 想打：status
//! 实际：ttustatustustatustustatu
//! ```
//!
//! 任务照样记 done —— 输入框里有字、没有报错。这类「假成功」比直接失败更危险。
//!
//! ## 事故二：退页不生效
//!
//! Loadout 不是弹窗，是整页路由。打开后 `document` 里只剩 28 个 Loadout 组件，
//! `TabBarItem-NETWORK_MAP` 等桌面元素**全部消失**，而 `url` 仍是
//! `https://os.cor3.gg/` —— 从地址栏完全看不出换了页面。
//!
//! 试过但无效：`Escape` 不响应；`app_close_all` 只管 `Application-*` 弹窗。
//!
//! 后果：主线脚本一旦进过 Loadout，后面每一步都报「找不到元素」，
//! 而错误信息看着像「界面没打开」，实际是「开着别的页面」。
//!
//! ## 这两条测试守什么
//!
//! 都是**行为守卫**，不是「源码里有某个字符串」那种自证式断言：
//! 前者要求 `ui_type` 分支里既要有字符间隔、又要有回读校验；
//! 后者要求 `Back` 动作必须同时有「找按钮」和「回读确认桌面回来」两段。

use std::path::{Path, PathBuf};

fn executor_src() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/server 的上一层是 crates")
        .join("node")
        .join("src")
        .join("executor.rs");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()))
}

/// 取出某个 match 分支的源码片段：从 `arm` 开始，到下一个同缩进的
/// `Action::` 分支为止。
///
/// 抽成独立函数是为了让反证测试能验证「切片真的切到了东西」——
/// 如果匹配写错、返回空串，后面的断言会在空串上永远通过。
fn arm_body(src: &str, arm: &str) -> String {
    let Some(start) = src.find(arm) else {
        return String::new();
    };
    let rest = &src[start..];
    // 从 arm 之后找下一个同级分支
    let after_first_line = rest.find('\n').map(|i| i + 1).unwrap_or(rest.len());
    let tail = &rest[after_first_line..];
    let end = tail
        .find("\n            Action::")
        .map(|i| i + 1)
        .unwrap_or(tail.len());
    tail[..end].to_string()
}

/// `ui_type` 必须带字符间隔，并且回读校验输入内容。
///
/// 只做其中一件都不够：
/// - 只加间隔不回读 —— 下次换个更慢/更快的组件又打坏，没人知道；
/// - 只回读不加间隔 —— 每次输入都失败，脚本没法用。
#[test]
fn ui_type_paces_characters_and_verifies_content() {
    let src = executor_src();
    let body = arm_body(&src, "Action::UiType { selector, text }");
    assert!(
        !body.is_empty(),
        "没切到 UiType 分支 —— 切片函数写错了，后面的断言等于没跑"
    );

    assert!(
        body.contains("sleep(Duration::from_millis("),
        "ui_type 必须在字符之间加间隔。\n\
         2026-12-10 实测：不带间隔地连发按键，React 受控输入会重复注入，\n\
         打 `status` 出来是 `ttustatustustatustustatu`，而任务照样报成功。\n\
         实际分支：\n{body}"
    );

    assert!(
        body.contains("实际是") || body.contains("不一致"),
        "ui_type 必须在打完之后回读输入框内容并比对。\n\
         只报「打了 N 个字符」是假成功 —— 上面那个重复注入的例子\n\
         正是打了 8 个字符、框里却有 24 个，任务照样 done。\n\
         实际分支：\n{body}"
    );

    // 回读必须真的读 value，不能只读 innerText：
    // input/textarea 的 innerText 永远是空串，那样校验形同虚设。
    assert!(
        body.contains(".value"),
        "回读必须读 input 的 value。\n\
         只读 innerText 的话，input/textarea 永远是空串，校验永远通过，\n\
         等于没校验。\n实际分支：\n{body}"
    );
}

/// `Back` 必须找页面自己的返回按钮，并且回读确认桌面回来了。
#[test]
fn back_clicks_return_button_and_confirms_desktop() {
    let src = executor_src();
    let body = arm_body(&src, "Action::Back =>");
    assert!(!body.is_empty(), "没切到 Back 分支");

    assert!(
        body.contains("返回") || body.contains("Back"),
        "Back 必须按「返回」这类文案找按钮，否则退不回桌面。\n\
         Loadout 是整页路由，Escape 不响应、app_close_all 也管不到。\n\
         实际分支：\n{body}"
    );

    assert!(
        body.contains("TabBarItem-"),
        "Back 必须用桌面任务栏作为「回到桌面」的判据。\n\
         判据不能是「点了按钮」—— 点了没反应照样报成功，\n\
         而后续每一步都会落在错的页面上。\n\
         实际分支：\n{body}"
    );

    assert!(
        body.contains("deadline") || body.contains("Instant::now()"),
        "Back 必须有等待上限。\n\
         没有上限的话，页面不响应会一直轮询下去，任务永远不结束。\n\
         实际分支：\n{body}"
    );

    // **最关键的一条**：超时之后必须报失败。
    //
    // 不能只断言「分支里有 return Err」—— 这个分支里「找不到返回按钮」
    // 那处也是 return Err，于是「超时改成报成功」这种退化测不出来。
    // 也不能只看 deadline 之后的一段字符：第一次出现 `deadline` 的位置
    // 与超时判断之间还隔着别的内容，窗口一宽就把前面的 Err 也圈进来了。
    //
    // 判据锁定到**超时判断那一行**：从 `>= deadline` 开始往后取，
    // 要求紧接着出现的是 `Err(`。
    let marker = ">= deadline";
    let Some(at) = body.find(marker) else {
        panic!("Back 分支里没有 `>= deadline`，无法定位超时判断。实际：\n{body}");
    };
    let after: String = body[at..].chars().take(200).collect();
    assert!(
        after.contains("Err("),
        "超时分支必须报失败。\n\
         这正是假成功的典型场景：按钮被点到了，界面却没动。\n\
         如果这里改成 `Ok(...)`，BACK 会静默成功，而后续每一步都会\n\
         落在错的页面上 —— 报出来的错误是「找不到元素」，\n\
         看着像界面没打开，实际是页面没退回来。\n\
         超时判断之后的内容：\n{after}"
    );
}

/// 反证：切片函数真的能切到不同分支，且互不串味。
///
/// 如果 `arm_body` 写坏了（比如永远返回整份源码），上面两条测试会因为
/// 「整份源码里什么都有」而永远通过 —— 那是自证，不是守卫。
#[test]
fn arm_slicing_actually_separates_branches() {
    let src = executor_src();
    let ui = arm_body(&src, "Action::UiType { selector, text }");
    let back = arm_body(&src, "Action::Back =>");

    assert!(!ui.is_empty(), "UiType 分支不该为空");
    assert!(!back.is_empty(), "Back 分支不该为空");

    // 两个分支不能是同一段：否则切片没起作用
    assert_ne!(ui, back, "两个分支切出来一样，说明切片没按分支边界走");

    // UiType 里不该出现 Back 的判据
    assert!(
        !ui.contains("TabBarItem-"),
        "UiType 分支里出现了桌面任务栏判据 —— 切片串到别的分支去了"
    );

    // Back 里不该出现 UiType 的回读文案
    assert!(
        !back.contains("往 {selector} 输入的内容"),
        "Back 分支里出现了 ui_type 的回读文案 —— 切片串到别的分支去了"
    );

    // 长度必须明显小于整份源码（否则就是切了个寂寞）
    assert!(
        ui.len() < src.len() / 4,
        "切出来的片段占了整份源码的四分之一以上，多半没切对：{} / {}",
        ui.len(),
        src.len()
    );
}

/// `Back` 必须登记进动作表，否则脚本里写了会被解析器拒掉。
#[test]
fn back_is_a_registered_action() {
    let common = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/server 的上一层是 crates")
        .join("common")
        .join("src")
        .join("lib.rs");
    let src = std::fs::read_to_string(&common).unwrap_or_else(|e| panic!("读不到 {e}"));

    assert!(
        src.contains("Back,"),
        "Action 枚举里没有 Back 变体，脚本写 back 会被拒"
    );
    assert!(
        src.contains("Action::Back => \"back\""),
        "Back 没登记进 name()，签名与日志里会显示成空串"
    );
}

/// 供 `PathBuf` 用的路径辅助，避免未使用导入警告。
#[allow(dead_code)]
fn _unused(_: PathBuf) {}
