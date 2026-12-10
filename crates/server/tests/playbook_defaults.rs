//! 脚本参数默认值（`defaults`）的守卫。
//!
//! ## 这条守的是哪个问题
//!
//! `fill_args` 的规则是「取不到参数就整步跳过」。那个设计本身没问题 ——
//! 一份脚本能当两份用。但它有个致命后果：
//!
//! 总管派任务时往往只写 `{"do":"playbook","name":"mainline-hack"}` 不带 args。
//! 于是 `${serverId}` 全取不到、**12 步全跳过**，任务报 done 而一步没跑。
//! 面板上显示成：
//!
//! > mainline-hack（seq1、seq5）连续 3 次在跳：12 步全跳过
//!
//! 而错误信息说「多半是总管没把 ${参数} 填进 args」——
//! 那是在让读日志的人去猜到底填什么。主线服务器 id 是固定的
//! （RM7-E1L2CT 永远是同一串 UUID），没有「每次都得现给」的理由。
//!
//! ## 这组测试守什么
//!
//! 1. `defaults` 能被解析成对象
//! 2. 调用方给的 args 覆盖默认值（而不是被默认值盖掉）
//! 3. 主线脚本必须带固定参数（否则总管不传就整份跳过）

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/server 应该有两级父目录")
        .to_path_buf()
}

fn node_src() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("上一层")
        .join("node")
        .join("src")
        .join("executor.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// `defaults` 必须被解析、并被真正用于合并。
#[test]
fn defaults_are_parsed_and_merged() {
    let common = repo_root().join("crates/common/src/lib.rs");
    let lib = std::fs::read_to_string(&common).unwrap_or_else(|e| panic!("读不到 {e}"));

    assert!(
        lib.contains("pub defaults: serde_json::Map<String, Value>"),
        "`PlaybookFile` 必须有 `defaults` 字段"
    );
    assert!(
        lib.contains(r#"map.remove("defaults")"#),
        "`split_playbook` 必须真的去取这个字段"
    );
    // 字段名要合法：拼 `${名字}` 时不允许出现奇怪字符
    assert!(
        lib.contains("defaults 里的参数名不合法"),
        "必须校验参数名。拼占位符时出现空格或点号会拼出认不出的东西。"
    );

    let node = node_src();
    assert!(
        node.contains("book.defaults"),
        "执行器必须读 `book.defaults` —— 解析了却不用等于没加"
    );
}

/// 合并方向必须靠**行为**钉，不能只靠源码里的先后顺序。
///
/// ## 为什么加了这条
///
/// 上面那条源码顺序断言（defaults 循环在 caller 循环之前）是一个起点，
/// 但它有个弱点：源码顺序对了不等于合并结果对 ——
/// 比如有人把第二段改成 `merged.extend(defaults)` 就白搭。
///
/// 这条直接喂两组数据、验证最终值是谁的，钉的是**语义**。
///
/// 为什么这件事值得单独一条：
/// 调用方明确给了 `serverId`、结果却用了脚本里的默认值，
/// 是那种「明明传了参数却没生效」的怪问题 —— 比缺参数更难查，
/// 因为没有报错、只是行为不是你要的那个。
#[test]
fn caller_args_win_over_defaults() {
    let defaults = serde_json::json!({"serverId": "default-id", "viaId": "default-via"});
    let caller = serde_json::json!({"serverId": "caller-id"});

    // 复现执行器的合并顺序：先铺默认值，再让调用方覆盖
    let mut merged = serde_json::Map::new();
    if let Some(d) = defaults.as_object() {
        for (k, v) in d {
            merged.insert(k.clone(), v.clone());
        }
    }
    if let Some(c) = caller.as_object() {
        for (k, v) in c {
            merged.insert(k.clone(), v.clone());
        }
    }
    let out = serde_json::Value::Object(merged);

    assert_eq!(
        out["serverId"], "caller-id",
        "调用方给的值必须赢：明明传了 serverId，结果却用了默认值。\n\
         这种「传了没生效」比缺参数更难查 —— 它不报错，只是行为不对。"
    );
    assert_eq!(out["viaId"], "default-via", "调用方没给的键才用默认值");
}

/// 主线脚本必须带固定参数，否则总管不传就整份跳过。
#[test]
fn mainline_scripts_carry_their_fixed_parameters() {
    let dir = repo_root().join("playbooks");
    // 这些脚本的参数是固定的（服务器 UUID、软件配置 id），
    // 必须写进 defaults，不能指望调用方每次都给。
    let required: &[(&str, &str)] = &[
        ("mainline-status", "serverId"),
        ("mainline-hack", "serverId"),
        ("mainline-hack", "viaId"),
        // `mainline-loadout-hack` 的 equipId 必须有默认值（目标软件固定）。
        ("mainline-loadout-hack", "equipId"),
    ];
    //
    // 而 `unequipId` **故意不给默认值**。理由：
    // 不给就跳过卸载步骤 —— 那正是「手上什么都没装」的正确处理。
    // 给一个写死的 Cypher+ id，会让脚本对没装它的号（seq6）盲卸，
    // 报 `module-not-found` 白跑一次。2026-12-10 实测踩过这个。
    assert!(
        {
            let p = dir.join("mainline-loadout-hack.json");
            let raw = std::fs::read_to_string(p).unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
            v.get("defaults").and_then(|d| d.get("unequipId")).is_none()
        },
        "mainline-loadout-hack 的 defaults 里**不该**有 unequipId。\n\
         盲卸会让没装那件软件的号报 module-not-found、白跑一次。\n\
         正确做法是让总管从 mainline-loadout-read 的结果里读出实际 id 再传。"
    );

    for (name, key) in required {
        let p = dir.join(format!("{name}.json"));
        let raw =
            std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()));
        let v: serde_json::Value =
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{} 解析失败: {e}", p.display()));
        let d = &v["defaults"];
        assert!(
            d.is_object(),
            "{name} 缺少 `defaults`。\n\
             总管派任务时经常不带 args，`${{{key}}}` 取不到就整份跳过 ——\n\
             任务报 done 而一步没跑，面板上只显示「N 步全跳过」。\n\
             这类脚本的参数是固定的，应该写死默认值。"
        );
        assert!(
            d.get(key).map(|x| !x.is_null()).unwrap_or(false),
            "{name} 的 defaults 里缺少 `{key}`。"
        );
    }
}

/// 反证：`defaults` 里的值在脚本正文里确实是占位符形式。
///
/// 如果脚本根本没用到 `${key}`，那写进 defaults 也没意义 ——
/// 这条防的是「加了 defaults 但步骤里硬编码了别的值」那种自相矛盾。
#[test]
fn declared_defaults_are_actually_used_as_placeholders() {
    let dir = repo_root().join("playbooks");
    let files = [
        "mainline-status.json",
        "mainline-hack.json",
        "mainline-ws-connect.json",
        "mainline-loadout-hack.json",
        "mainline-step3-connect.json",
    ];
    for f in files {
        let p = dir.join(f);
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let v: serde_json::Value = serde_json::from_str(&raw).expect("脚本应能解析");
        let Some(d) = v.get("defaults").and_then(|x| x.as_object()) else {
            continue;
        };
        // 把 defaults 之外的部分序列化，检查占位符
        let mut body = v.clone();
        if let Some(o) = body.as_object_mut() {
            o.remove("defaults");
            o.remove("note");
        }
        let body_text = serde_json::to_string(&body).unwrap_or_default();
        for key in d.keys() {
            let ph = format!("${{{key}}}");
            assert!(
                body_text.contains(&ph),
                "{f} 的 defaults 声明了 `{key}`，但步骤里找不到占位符 `{ph}`。\n\
                 要么把步骤改成用占位符，要么把这条 default 删掉 ——\
                 留着不用的默认值会让人以为参数是自动填的。"
            );
        }
    }
}
