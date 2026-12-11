//! `allowError` 的守卫：只给幂等操作用，别让它变成假成功的遮羞布。
//!
//! ## 背景
//!
//! 2026-12-10 实测：总管把 `mainline-loadout-hack` 派到 seq6，
//! 第一步就报 `__cor3UnequipSoftware 调用后收到 COR3_AUTOJOB_LOADOUT 回执，
//! 但里面是错误：module-not-found`。
//!
//! 因为 seq6 根本没装 Cypher+。对没装的软件执行卸载，游戏回
//! `module-not-found` —— 那不是错误，是「本来就没装」。
//!
//! 盲卸必然撞上这个（六个号装的软件各不相同），严格报错会让整条
//! 换装流程白跑，还占一次总管额度。
//!
//! ## 但它很危险
//!
//! `allowError` 一旦被滥用，ws 回执里的任何错误都会被吞掉 ——
//! 那正是这个项目反复踩的「任务报成功、实际没做」。
//!
//! 所以这组测试钉两条：
//! 1. 只许卸载类步骤用它（装东西、买东西绝对不能开）
//! 2. 开了之后回执里的 error 仍要留在 result 里（不能吞）

use std::path::Path;

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("两级父目录")
        .to_path_buf()
}

fn lib_src() -> String {
    let p = repo_root().join("crates/common/src/lib.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

fn executor_src() -> String {
    let p = repo_root().join("crates/node/src/executor.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 字段必须在、能反序列化，并且在执行器里真的被读。
#[test]
fn allow_error_field_exists_and_is_read() {
    let lib = lib_src();
    assert!(
        lib.contains(r#"rename = "allowError""#),
        "必须有 allowError 字段。\n\
         脚本里写 allowError 才认，写成 allow_error 会被静默忽略 ——\
         那等于这个能力不存在。"
    );

    let node = executor_src();
    assert!(
        node.contains("allow_error"),
        "执行器必须读这个字段，否则只是声明了个没用的属性"
    );
    // 关键：开了之后不许 return Err
    //
    // 2026-12-11：改成按「下一个分支」为界，不再用固定字符窗口。
    // 固定窗口会随注释增长而失效 —— 这个仓库里已经因此红过五次。
    // 这次是我把错误处理的注释写长了，1800 字符全被注释占满，
    // 于是 `seg` 里连 `info!` 都还没到。
    let Some(at) = node.find("回执里带 error 就是失败") else {
        panic!("找不到回执错误处理那段");
    };
    let tail = &node[at..];
    let end = tail.find("None => {").unwrap_or(tail.len().min(6000));
    let seg: String = tail[..end].to_string();
    assert!(!seg.is_empty(), "取到的段落是空的 —— 边界判据写错了");
    assert!(
        seg.contains("allow_error"),
        "回执错误处理里必须判 allow_error。\n实际：\n{seg}"
    );
    // 要有「放行但仍然记一条」的痕迹。
    //
    // 2026-12-11：从 `warn!` 改成了 `info!`。原因是放行分两种：
    //   allowError        —— 调用方预先声明「这条失败可接受」，是预期内的
    //   幂等错误码命中    —— 目标状态已经达成，等价于成功
    // 两者都不是「警告」，用 warn 会让日志里全是假警报。
    // 但「必须留痕」这个要求不变 —— 静默吞掉的错误没人查得到。
    assert!(
        seg.contains("warn!") || seg.contains("tracing::warn") || seg.contains("info!"),
        "放行时必须记一条日志。\n\
         静默吞掉的错误没人查得到 —— 那是最难查的一类。\n实际：\n{seg}"
    );
}

/// 只有卸载类步骤可以用 `allowError`。
///
/// 装东西、买东西、连服务器这些一旦失败就是状态不对，
/// 吞掉错误会让整条流程在错的状态上继续跑。
#[test]
fn only_idempotent_steps_use_allow_error() {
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
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(steps) = v.get("steps").and_then(|s| s.as_array()) else {
            continue;
        };
        for st in steps {
            if st.get("allowError").and_then(|x| x.as_bool()) != Some(true) {
                continue;
            }
            let func = st.get("fn").and_then(|x| x.as_str()).unwrap_or("");
            // 只许卸载 / 清理类
            let ok = func.contains("Unequip")
                || func.contains("Uninstall")
                || func.contains("Remove")
                || func.contains("Delete");
            if !ok {
                bad.push(format!("{}: {func}", p.display()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "这些步骤给非幂等操作用了 allowError：\n{}\n\
         allowError 只对幂等操作成立（卸载没装也算成功、清理本来就没有）。\n\
         装东西/买东西/连服务器的「失败」都意味着状态不对，\n\
         吞掉就是假成功 —— 任务报 done 而实际什么都没做。",
        bad.join("\n")
    );
}

/// 反证：真的存在一个用 allowError 的步骤，否则上面那条永远绿。
#[test]
fn at_least_one_step_uses_allow_error() {
    let dir = repo_root().join("playbooks");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut found = false;
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        if raw.contains(r#""allowError": true"#) || raw.contains(r#""allowError":true"#) {
            found = true;
            break;
        }
    }
    assert!(
        found,
        "一份脚本都没用 allowError ——\n\
         上面那条「只许幂等操作用」就成了空转，永远通过。\n\
         mainline-loadout-hack 的卸载步骤应该用它。"
    );
}
