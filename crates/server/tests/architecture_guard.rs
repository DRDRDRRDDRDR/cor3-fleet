//! 架构裁决守卫。
//!
//! 2026-12-07 定下方案 B：`cor3-server` + `cor3-node` 是**唯一**编排层。
//! 这个裁决很容易被后来的人（或下一轮会话）悄悄改回去，因为仓库外面还有一套
//! `C:\cor3-fleet-docs\` 的旧描述主张「DSH 会话是唯一 AI 执行层」。
//! 那套文档写在 Rust 系统之前，本身没错，但对本项目已经过时。
//!
//! 这组测试钉住四件事：
//!
//! 1. `docs/ARCHITECTURE.md` 存在，且明确写了裁决方向（Rust 是编排层）。
//! 2. 它明确写了 `C:\cor3-fleet-docs\` 哪些主张作废 —— 只说「以本文件为准」
//!    不够，必须点名作废范围，否则读者不知道该丢什么、该留什么。
//! 3. 它明确写了代价与缺口。裁决只讲好处不讲代价，下一个人遇到 DSH 的便利时
//!    就会觉得当初选错了，然后又改回去。
//! 4. README 指向它。裁决藏在 `docs/` 深处等于没有。
//!
//! 这些测试只读文件，不起服务器、不碰浏览器。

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

/// 裁决文件必须存在，且方向写清楚。
#[test]
fn architecture_decision_names_the_orchestration_layer() {
    let doc = read("docs/ARCHITECTURE.md");

    assert!(
        doc.contains("cor3-server") && doc.contains("cor3-node"),
        "架构裁决必须点名两个二进制，否则读者不知道「编排层」具体指什么"
    );
    assert!(
        doc.contains("唯一"),
        "裁决的核心是「唯一」——没有这个词，就等于允许两个执行层并存，\
         而那正是这次事故的成因"
    );
    assert!(
        doc.contains("方案 B") || doc.contains("采纳 Rust"),
        "要写清楚采纳的是哪个方案。后人只看到「Rust 是编排层」时，\
         不知道还有过一个把决策交给 DSH 的备选"
    );
}

/// 必须点名 `cor3-fleet-docs` 里哪些主张作废。
///
/// 只说「以本文件为准」不够：那套文档里**事实**（envId、IP、攻略、铁律）仍然有效，
/// **架构主张**才作废。不区分的话，下一个人要么全信旧文档、要么全丢，
/// 两种都会出事——全信会去开 DSH 会话层，全丢会把六个 envId 的归属搞乱。
#[test]
fn architecture_decision_scopes_what_is_voided() {
    let doc = read("docs/ARCHITECTURE.md");

    assert!(
        doc.contains("cor3-fleet-docs"),
        "必须点名那套旧文档，否则读者不知道冲突来自哪里"
    );
    assert!(
        doc.contains("作废"),
        "要明确写出「作废」这个词。写成「请参考」或「建议以本文为主」\
         都不够强，旧文档会继续被当成权威"
    );
    assert!(
        doc.contains("不废") || doc.contains("仍然有效"),
        "必须划出「哪些不废」。旧文档里的事实仍然要取用，\
         不分青红皂白全丢会丢掉六个 envId 的归属与八条铁律"
    );

    // 具体的作废项要能被找出来，不能只有一句笼统的话。
    for needle in ["DSH", "fleet"] {
        assert!(
            doc.contains(needle),
            "作废范围要点名 {needle}：这两个词是旧架构主张的落点，\
             不点名的话「作废」到底废的是什么说不清"
        );
    }
}

/// 必须写代价，且必须写清当前最大缺口。
///
/// 只讲好处的裁决不是裁决，是宣传。下一个人遇到 DSH 的便利（能对话、能中途改主意）
/// 时会觉得当初选错了，然后再改一次——项目就永远在架构上来回摆动。
#[test]
fn architecture_decision_admits_its_cost_and_gap() {
    let doc = read("docs/ARCHITECTURE.md");

    assert!(
        doc.contains("代价"),
        "裁决必须列代价。这一节的存在本身就是防线"
    );
    assert!(
        doc.contains("缺口"),
        "必须写当前最大的缺口。方案 B 能不能成立不取决于裁决写得对不对，\
         取决于缺口能不能补上"
    );
    assert!(
        doc.contains("playbook"),
        "缺口的具体内容必须点名 playbook。含糊地写「功能还不全」\
         会让下一轮又去做别的事"
    );
    assert!(
        doc.contains("主线"),
        "必须说清缺的是「主线」动作。只写「playbook 不够」会被理解成\
         「再多加几个赚钱脚本」，而那正是已经过剩的方向"
    );
}

/// README 必须指向裁决文件。
///
/// 裁决藏在 `docs/` 深处等于没有——新人读 README 时不会知道有这份文件，
/// 于是照着 `cor3-fleet-docs` 的旧主张去开 DSH 会话层。
#[test]
fn readme_points_at_the_architecture_decision() {
    let readme = read("README.md");
    assert!(
        readme.contains("ARCHITECTURE.md"),
        "README 必须链接到 docs/ARCHITECTURE.md。\
         这是唯一能让第一次打开仓库的人看到裁决的入口"
    );
}

/// 仓库里不能出现「第二个执行层」的落地痕迹。
///
/// 这条守的是**行为**而不是文字：如果有人真的去实现 DSH 会话编排
/// （典型痕迹是调用 `cor3_new_session` / `cor3_prompt_session` 这类工具），
/// 那就等于把裁决推翻了，应当先改裁决文件、连带改这里，而不是悄悄加代码。
///
/// **必须跳过本文件自己。** 第一版没跳，于是「要检测的特征串」写在本文档注释与
/// 代码里，扫描器读到自己的字面量，永远报红。这类「扫描器扫到自己」的坑
/// 这个项目已经踩过两次（文档守卫识别不出常量表、发布校验扫到自己的注释），
/// 判据都是同一条：**检测规则本身不能出现在被检测的范围里。**
#[test]
fn no_second_orchestration_layer_in_source() {
    let root = repo_root();
    let crates = root.join("crates");
    let self_file = root.join("crates/server/tests/architecture_guard.rs");
    let mut hits = Vec::new();

    fn walk(dir: &Path, skip: &Path, hits: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, skip, hits);
                continue;
            }
            if path == skip {
                continue; // 本文件，跳过
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for needle in [
                "cor3_new_session",
                "cor3_prompt_session",
                "fleet_step_agent",
            ] {
                if text.contains(needle) {
                    hits.push(format!("{}: {needle}", path.display()));
                }
            }
        }
    }

    walk(&crates, &self_file, &mut hits);
    assert!(
        hits.is_empty(),
        "源码里出现了第二个执行层的调用痕迹：{hits:?}\n\
         方案 B 裁决 Rust 是唯一编排层。真要改回 DSH 方案，\
         先改 docs/ARCHITECTURE.md 并删掉这条测试，不要在代码里并存两套"
    );
}
