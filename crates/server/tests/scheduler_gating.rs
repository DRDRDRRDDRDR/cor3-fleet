//! 调度器的两条「默认关」清单守卫。
//!
//! ## 背景
//!
//! 调度器有三类工作流：
//!
//! | 清单 | 默认 | 内容 | 为什么 |
//! |---|---|---|---|
//! | `default_jobs` | **开** | keep-alive、monitor | 纯维护，不改数据 |
//! | `mainline_jobs` | **关** | mainline-status（只读诊断） | 主线推进改剧情，要人看着 |
//! | `side_jobs` | **关** | 卖货、收远征、刷市场、接单 | 用户明确要求「不在支线浪费时间」 |
//!
//! ## 这份测试守什么
//!
//! 1. 默认清单**不许**混进主线或支线 —— 那会让调度器一开就自动改剧情。
//! 2. `mainline_jobs` 里**只许**有只读脚本。
//!    2026-12-10 决策：自动跑的只有诊断，推进动作（hack / 买 / 装）由人决定。
//! 3. 打开主线的开关必须真的在 `tick` 里被读。
//! 4. 环境变量必须在 DEPLOY.md 里写明（那条由 deploy_drill 另测，这里不重复）。

use std::path::{Path, PathBuf};

fn scheduler_src() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("scheduler.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("两级父目录")
        .to_path_buf()
}

/// 取出某个 `pub fn xxx_jobs()` 的函数体，**剥掉注释行**。
///
/// 为什么要剥：这几个函数的注释里必须能提「为什么不把主线放进默认清单」——
/// 那正是解释决策的地方。不剥的话，`default_jobs` 的注释里写着
/// 「主线在 mainline_jobs 里」，断言就会以为它真的加了主线。
///
/// 这个坑踩过一次：第一版没剥注释，三条测试全红，
/// 而代码完全正确 —— 那是「测试在测注释」而不是测行为。
fn jobs_body(src: &str, name: &str) -> String {
    let needle = format!("pub fn {name}()");
    let Some(at) = src.find(&needle) else {
        return String::new();
    };
    let tail = &src[at..];
    let end = tail[needle.len()..]
        .find("\npub fn ")
        .map(|i| i + needle.len())
        .unwrap_or(tail.len());
    tail[..end]
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 默认清单里不许出现主线或支线的名字。
#[test]
fn default_jobs_contain_no_mainline_or_side_work() {
    let src = scheduler_src();
    let body = jobs_body(&src, "default_jobs");
    assert!(!body.is_empty(), "找不到 default_jobs");

    for banned in [
        "mainline",
        "valuable_seller",
        "collect_all",
        "refresh_markets",
        "auto_jobs",
    ] {
        assert!(
            !body.contains(banned),
            "默认清单里出现了 `{banned}`。\n\
             默认清单必须是「打开就不会改游戏数据」的那几条（keep-alive / monitor）。\n\
             主线推进改剧情、支线占账号 —— 它们要人明确开。"
        );
    }
    // 正面的：这两条必须在
    assert!(body.contains("keep-alive"), "保活必须在默认清单里");
    assert!(body.contains("monitor"), "定期读数必须在默认清单里");
}

/// `mainline_jobs` 里**只许**有只读脚本。
///
/// 这一条是这次决策的核心：自动跑的只有诊断。
/// 推进动作（hack / 买 / 装 / 跟 NPC 说话）会改剧情状态，
/// 有些不可逆 —— 买东西扣钱、hack 失败扣押金。
#[test]
fn mainline_jobs_only_run_readonly_diagnostics() {
    let src = scheduler_src();
    let body = jobs_body(&src, "mainline_jobs");
    assert!(!body.is_empty(), "找不到 mainline_jobs");

    assert!(
        body.contains("mainline-status"),
        "主线清单里必须有 mainline-status（只读诊断）"
    );

    // 这些脚本都会改状态，不许进自动清单
    for banned in [
        "mainline-hack",
        "mainline-loadout-hack",
        "mainline-ws-connect",
        "mainline-step3-connect",
    ] {
        assert!(
            !body.contains(banned),
            "自动清单里出现了 `{banned}`。\n\
             它会改游戏状态（hack 扣押金、换装占算力、连接改 endpoint）。\n\
             自动跑一次错判就是六个号一起走错 —— 那种损失不可逆。\n\
             推进动作应当由人看着面板决定，或由总管在有把握时单次派发。"
        );
    }
}

/// 开关必须真的在 `tick` 里被读。
#[test]
fn the_mainline_switch_is_actually_read() {
    let src = scheduler_src();
    // 找**真正的读**（`std::env::var("...")`），不是注释里提到的名字。
    //
    // 第一版只找 `"COR3_SCHEDULER_INCLUDE_MAINLINE"` 这个串，
    // 命中了函数文档里那句「要 COR3_SCHEDULER_INCLUDE_MAINLINE=on」，
    // 于是从注释往后取 400 字符全是别的内容，断言红。
    let needle = r#"std::env::var("COR3_SCHEDULER_INCLUDE_MAINLINE")"#;
    let Some(at) = src.find(needle) else {
        panic!(
            "`tick` 必须读 `{needle}`。\n\
             写了清单却没人调用，等于没实现。"
        );
    };
    let after: String = src[at + needle.len()..].chars().take(500).collect();
    assert!(
        after.contains("mainline_jobs()"),
        "读了开关却没用 `mainline_jobs()`，等于没打开。\n实际：\n{after}"
    );

    // 加过之后必须重排：主线 1800 秒比 monitor 的 600 长，
    // 不重排会被排到后面，永远抢不过 monitor。
    assert!(
        after.contains("sort_by_key"),
        "加过主线/支线之后必须重排。\n\
         不重排的话间隔长的任务会被排到后面，永远抢不过高频的 monitor ——\n\
         那等于主线任务形同不存在。"
    );
}

/// 反证：切片函数真的切到了两段不同的函数体。
#[test]
fn jobs_body_slicing_separates_functions() {
    let src = scheduler_src();
    let def = jobs_body(&src, "default_jobs");
    let main = jobs_body(&src, "mainline_jobs");
    let side = jobs_body(&src, "side_jobs");

    assert!(!def.is_empty() && !main.is_empty() && !side.is_empty());
    assert_ne!(def, main, "两个函数切出来一样，说明切片没按函数边界走");
    assert_ne!(main, side);
    assert!(
        !def.contains("mainline-status"),
        "default_jobs 切片里出现了主线内容 —— 串味了"
    );
    assert!(
        !side.contains("mainline-status"),
        "side_jobs 切片里出现了主线内容 —— 串味了"
    );
}

/// README / DEPLOY 必须提到新开关，否则部署的人不知道有它。
#[test]
fn docs_mention_the_mainline_switch() {
    let root = repo_root();
    for f in ["docs/DEPLOY.md", "start-all.cmd"] {
        let p = root.join(f);
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        if f.ends_with(".md") {
            assert!(
                text.contains("COR3_SCHEDULER_INCLUDE_MAINLINE"),
                "{f} 必须写明 COR3_SCHEDULER_INCLUDE_MAINLINE。\n\
                 部署的人不知道有这个开关，就等于它不存在。"
            );
        }
    }
}
