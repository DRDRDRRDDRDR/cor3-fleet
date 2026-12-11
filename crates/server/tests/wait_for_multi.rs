//! `waitFor` 支持多回执类型的守卫。
//!
//! ## 这条守的是哪次故障（2026-12-11 实测）
//!
//! `mainline-hack` 第 6 步报：
//!
//! > 调用了 __cor3AutoJobHackStart，但 35000 毫秒内没等到
//! > COR3_AUTOJOB_SAI_HACK_START 回执。
//!
//! 而同一时刻的截图显示**小游戏真的起来了** —— 页面正中一个
//! 「简单解密 / 连接中」窗口，解密进度条在走。
//!
//! 根因：`hack.start` 有三条合法回执分支，我们只等第一条。
//! 扩展自己的参考实现（content-early.js 3394-3434）三条都在听：
//!
//! ```text
//! COR3_AUTOJOB_SAI_HACK_START     直接成功，或小游戏开始
//! COR3_AUTOJOB_MINIGAME_START     小游戏真的起来了
//! COR3_AUTOJOB_MINIGAME_LOCKED    小游戏被锁
//! ```
//!
//! 只认第一条时，走第二条路径会白等 35 秒然后报失败 ——
//! 而游戏里正跑得好好的。这类失败最坏：它让人去修根本没坏的东西。
//!
//! ## 修法
//!
//! `waitFor` 支持 `A|B|C`，任一命中即返回。返回体带 `type` 字段，
//! 脚本下一步能分辨是哪条分支。
//!
//! 向后兼容：单个类型（不含 `|`）的行为和以前完全一样。
//!
//! ## 这组测试守什么
//!
//! 1. 分割逻辑真的按 `|` 切，且去掉空白
//! 2. 监听器比对的是**数组**，不是单个字符串
//! 3. 空的 `waitFor` 要报错，不许静默当成「不用等」
//! 4. 剧本库里真的有一处用了多类型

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

/// 执行器必须按 `|` 切分，且监听器比对数组。
#[test]
fn wait_for_splits_on_pipe() {
    let node = read("crates/node/src/executor.rs");

    let Some(at) = node.find("let kinds: Vec<&str> = kind") else {
        panic!(
            "找不到按 `|` 切分的逻辑 —— 多类型 waitFor 没落地。\n\
             只认单个类型时，走第二条回执分支会白等超时然后报失败，\n\
             而游戏里其实正常运行。"
        );
    };
    let tail = &node[at..];
    let end = tail.find("cdp.eval(&arm)").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(body.contains(r#"split('|')"#), "必须按 `|` 切分");
    // 查「去空白」这条时不能只认 `trim()` 一种写法：
    // `.map(str::trim)` 和 `.map(|s| s.trim())` 是同一件事。
    // 第一版只查字面量 `trim()`，于是 `.map(str::trim)` 被判红 ——
    // 代码正确、断言写法太死。这里两种都收。
    assert!(
        body.contains("trim()") || body.contains("str::trim"),
        "必须去掉空白 —— 脚本里常写成 `A | B`，带空格。\n\
         不去空白的话那一项永远匹配不上。\n\
         实际：\n{body}"
    );
    assert!(
        body.contains("filter(|s| !s.is_empty())"),
        "必须滤掉空项 —— `A||B` 不能产生一个空字符串去匹配所有消息"
    );
}

/// 监听器必须比对数组，不是单个字符串。
///
/// 这是最容易写错的地方：切分做对了、却还拿 `evt.data.type !== kind` 比对，
/// 那多类型形同虚设 —— 而且不会报错，只是永远匹配不上第一项之后的。
#[test]
fn listener_compares_against_the_array() {
    let node = read("crates/node/src/executor.rs");

    let Some(at) = node.find("let arm = format!(") else {
        panic!("找不到监听器装配");
    };
    let tail = &node[at..];
    let end = tail.find("cdp.eval(&arm)").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("const kinds = {t};"),
        "监听器要拿到的是 `kinds` 数组"
    );
    assert!(
        body.contains("kinds.indexOf(evt.data.type) === -1"),
        "必须用数组包含判断。\n\
         写成 `evt.data.type !== {{t}}` 的话，多类型形同虚设 ——\n\
         而且不报错，只是第一项之后的永远匹配不上。\n\
         实际：\n{body}"
    );
    assert!(!body.contains("evt.data.type !== {t}"), "不许退回单值比对");
}

/// 空的 `waitFor` 必须报错。
///
/// 静默当成「不用等」的话，`waitFor: "|"` 这种写错会变成
/// 「调用完就往下走」，而下一条读状态时啥也没有 —— 假成功。
#[test]
fn empty_wait_for_is_an_error() {
    let node = read("crates/node/src/executor.rs");
    assert!(
        node.contains("`waitFor` 是空的"),
        "空的 waitFor 必须明确报错。\n\
         静默当成「不用等」会让写错的脚本一路往下跑，最后读不到状态。"
    );
}

/// 反证：剧本库里真的有一处用了多类型。
///
/// 支持了却没人用，等于这个能力没落地。
#[test]
fn a_playbook_actually_uses_multiple_types() {
    let dir = repo_root().join("playbooks");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut hits = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        // 找 `"waitFor": "A|B"`
        for line in raw.lines() {
            if let Some(idx) = line.find(r#""waitFor""#) {
                let rest = &line[idx..];
                if let Some(v) = rest.split('"').nth(3) {
                    if v.contains('|') {
                        hits.push(format!(
                            "{}: {v}",
                            p.file_name().unwrap_or_default().to_string_lossy()
                        ));
                    }
                }
            }
        }
    }
    assert!(
        !hits.is_empty(),
        "一份脚本都没用多类型 waitFor —— 上面那些断言就成了空转。\n\
         `mainline-hack` 的 `hack.start` 应该用它（三条合法回执分支）。"
    );
}
