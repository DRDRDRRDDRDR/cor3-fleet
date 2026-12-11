//! `lookup` 动作 + 「observed 合并进 args」的守卫。
//!
//! ## 这条守的是哪次静默跳过（2026-12-11 实测）
//!
//! 主线要在 `RM7-E1L2CT` 上下载三个固定名字的文件（攻略写死的）：
//!
//! ```text
//! Email: From: Chris_Tong.txt
//! Component_board 71review.txt
//! Mantis_drone_r4RD(TONG).png
//! ```
//!
//! `get.files` 的回执长这样：
//!
//! ```json
//! {"files":[
//!   {"fileId":"f5_4182","name":"db_4182.bin",...},
//!   {"fileId":"019d6e10-cc2b-...","name":"Email: From: Chris_Tong.txt",...}
//! ]}
//! ```
//!
//! 而 `file.download` 要的是 `fileId`：
//!
//! - 文件名**固定**（攻略里写的）
//! - fileId **随机**（每次会话可能不同）
//! - `fill_args` 只查 `args`，不查 `observed`
//!
//! 于是在脚本里写 `${fileId}` 填不进去 → 那一步因为「参数不全」
//! 被**静默跳过** → 跳过不报错 → 任务报 done。
//!
//! **又一个假成功。** 而且比直接失败糟：它看起来像成功。
//!
//! ## 修法
//!
//! 两半都要：
//!
//! 1. `lookup` 动作：在回执数组里按 `where` == `equals` 找到元素，
//!    取 `take` 那个键，存成 `saveAs`
//! 2. 每步之前把 `observed` 里的**标量**合并进 args 再 `fill_args`
//!
//! 只有第一半没用 —— lookup 存进了 observed，fill_args 还是看不到。
//! 只有第二半也没用 —— 没有任何东西往 observed 里写 fileId。
//!
//! ## 这组测试守什么
//!
//! 1. 动作存在、登记
//! 2. lookup 找不到要报错并列出候选（不许悄悄放过）
//! 3. observed 合并必须发生在 fill_args **之前**
//! 4. 只合并标量（不合并对象/数组）
//! 5. 脚本参数优先于 observed
//! 6. 反证：剧本库里真的用上了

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

/// 动作必须登记。
#[test]
fn lookup_action_is_registered() {
    let lib = read("crates/common/src/lib.rs");
    assert!(
        lib.contains(r#"Action::Lookup { .. } => "lookup""#),
        "`lookup` 必须在动作表里登记"
    );
    assert!(lib.contains("lookup:"), "signature 必须有它");
}

/// 找不到时必须报错，且列出候选值。
///
/// 只说「没找到」的话，改脚本的人不知道是名字打错了
/// 还是这个文件根本不在这台服务器上 —— 后者意味着
/// endpoint 设错了，去改文件名是白费功夫。
#[test]
fn lookup_failure_lists_candidates() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::Lookup {") else {
        panic!("找不到 Lookup 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("前几个候选"),
        "找不到时要列出候选值。\n\
         只说「没找到」的话，分不清是名字打错了还是文件不在这台服务器上。"
    );
    assert!(
        body.contains("先确认目标服务器对不对"),
        "要提示「可能 endpoint 设错了」。\n\
         那是这个场景最常见的真实原因：文件在别的服务器上。"
    );
    assert!(
        body.contains("return Err"),
        "找不到必须报错。\n\
         悄悄放过的话，后面那步会因为参数缺失被静默跳过 —— 而跳过不报错。"
    );
}

/// **最关键的一条：observed 合并必须发生在 fill_args 之前。**
#[test]
fn observed_is_merged_before_fill_args() {
    let node = read("crates/node/src/executor.rs");

    let Some(merge_at) = node.find("for (k, v) in observed.iter()") else {
        panic!(
            "找不到 observed 合并进 args 的逻辑 —— lookup 存下的变量填不进去。\n\
             那一步会因为「参数不全」被静默跳过，而跳过不报错。"
        );
    };
    let Some(fill_at) = node.find("cor3_common::fill_args(step,") else {
        panic!("找不到 fill_args 调用");
    };

    assert!(
        merge_at < fill_at,
        "合并必须排在 fill_args **之前**（当前 {merge_at} vs {fill_at}）。\n\
         顺序反了等于没修：fill_args 查的还是旧 args，新变量取不到。"
    );
}

/// 只合并标量。
///
/// 把整份回执塞进 args 会让 `args_snapshot` 撑大
/// （那个快照要进 result，几百 KB 的回执会拖死落盘），
/// 而且脚本里真要引用整份回执的情况没有 —— 有 `assert` 的 path。
#[test]
fn only_scalars_are_merged() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("for (k, v) in observed.iter()") else {
        panic!("找不到合并逻辑");
    };
    let tail = &node[at..];
    let end = tail
        .find("if let Value::Object(m) = &args")
        .unwrap_or(tail.len());
    let body = &tail[..end];

    for (pat, why) in [
        ("Value::String(_)", "字符串是最常见的（fileId 就是）"),
        ("Value::Number(_)", "数字也要（余额、进度）"),
        ("Value::Bool(_)", "布尔也要（isLocked 之类）"),
    ] {
        assert!(body.matches(pat).count() >= 1, "要合并 {pat}：{why}");
    }
    assert!(
        !body.contains("Value::Object(_) |") && !body.contains("Value::Array(_) |"),
        "不许把对象和数组也合并进去。\n\
         整份回执进 args_snapshot 会撑大 result，而脚本里真要引用整份回执\n\
         的情况没有 —— 那种需求用 `assert` 的 path。"
    );
}

/// 脚本参数优先于 observed。
#[test]
fn explicit_args_win_over_observed() {
    let node = read("crates/node/src/executor.rs");
    let Some(merge_at) = node.find("for (k, v) in observed.iter()") else {
        panic!("找不到合并逻辑");
    };
    let Some(args_at) = node.find("if let Value::Object(m) = &args") else {
        panic!("找不到 args 合并");
    };

    assert!(
        merge_at < args_at,
        "`args` 必须后写入（覆盖 observed）。\n\
         参数是调用方明确要的，observed 是从回执推导出来的中间值 ——\n\
         冲突时调用方的话更可信。当前 {merge_at} vs {args_at}"
    );
}

/// 反证：剧本库里真的用上了 lookup。
#[test]
fn a_playbook_actually_uses_lookup() {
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
        if raw.contains(r#""do": "lookup""#) {
            hits.push(
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }
    assert!(
        !hits.is_empty(),
        "一份剧本都没用 `lookup` —— 上面那些断言就成了空转。\n\
         `mainline-download-file` 需要它（文件名固定、fileId 随机）。"
    );
}

/// 反证：`lookup` 后面的步骤必须真的引用了存下来的变量。
///
/// 存了不用等于没做 —— 而且看起来像做了。
#[test]
fn the_saved_variable_is_actually_referenced() {
    let p = repo_root()
        .join("playbooks")
        .join("mainline-download-file.json");
    let raw = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到: {e}"));

    assert!(raw.contains(r#""saveAs": "fileId""#), "要把 fileId 存下来");
    let after = raw.split(r#""saveAs": "fileId""#).nth(1).unwrap_or("");
    assert!(
        after.contains("${fileId}"),
        "存下来之后必须引用。\n\
         存了不用等于没做 —— 而且 fill_args 会因为缺参数把那一步静默跳过。"
    );
}
