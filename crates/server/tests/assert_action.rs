//! `assert` 动作的守卫 —— 让剧本能声明「什么才算成功」。
//!
//! ## 这条守的是哪次假成功（2026-12-11 实测）
//!
//! `mainline-hack` 跑完所有步骤，任务记 `done`。而同一时刻读回来的是：
//!
//! ```text
//! activeAccess = none none none     ← 三份都是 none
//! minigame     = SimpleDecryptApplication, percent 0, button "连接中"
//! ```
//!
//! **入侵根本没成功，但任务报了 done。**
//!
//! 结构性原因：剧本引擎只是「按顺序执行步骤，全执行完就成功」。
//! 它不知道什么算成功。任何脚本只要自己不发错就能报 done，
//! 而「没发错」和「做完」之间隔着整个游戏逻辑。
//!
//! 这个项目的验收标准里有「不许假成功」。这类假成功最坏：
//! 它不是崩溃、不是报错，而是**账面上推进了、实际没动**。
//! 总管会以为这条路通了，其他五个号也会照着走一遍。
//!
//! ## 修法
//!
//! 加 `assert` 动作：查前面步骤真实回执的累积（`observed`），
//! 不满足就抛错、任务记 failed。
//!
//! 查 `observed` 而不是页面：后者会被时序骗
//! （截图那一秒恰好对，下一秒就变）。
//!
//! ## 这组测试守什么
//!
//! 1. 动作存在、登记在 name 与 signature 里
//! 2. 四种失败都要报错：字段不存在、路径走不通、空、值不等
//! 3. 空值判定覆盖 null / "" / [] / {}
//! 4. 反证：剧本库里真的用上了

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
fn assert_action_is_registered() {
    let lib = read("crates/common/src/lib.rs");
    assert!(
        lib.contains(r#"Action::Assert { .. } => "assert""#),
        "`assert` 必须在动作表里登记 —— 不登记的话剧本解析会拒掉它"
    );
    assert!(
        lib.contains("assert:"),
        "signature 必须有它。\n\
         没有签名的话 G6「同一动作重复」看不见断言，\
         重复断言不会被拦 —— 但那本身不是大事。\n\
         真正的原因是：签名是动作的唯一标识，漏了它日志里就认不出这一步。"
    );
}

/// 字段不存在 → 必须明确说「不是收到了但是空」。
///
/// 这两件事的处理完全不同：
///   字段不存在 → 前面的 helper_call 就没收到回执，检查 waitFor 名字
///   字段存在但是空 → 收到了，游戏没给数据，是业务失败
#[test]
fn missing_field_says_it_is_not_an_empty_value() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::Assert {") else {
        panic!("找不到 Assert 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("没有**") || body.contains("不是「收到了但是空」"),
        "字段不存在时必须说明「这不是收到了但是空」。\n\
         两种情况排查方向完全不同：\n\
           不存在 → 前面的 waitFor 名字写错了\n\
           是空   → 收到了回执，游戏没给数据"
    );
    assert!(
        body.contains("waitFor"),
        "要提示去查 waitFor 名字 —— 那是最常见的原因"
    );
}

/// 路径走不通要报出卡在哪一段。
#[test]
fn bad_path_reports_the_segment() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::Assert {") else {
        panic!("找不到 Assert 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("走不通的那一段"),
        "路径走不通时必须报出是哪一段。\n\
         只说「路径不存在」的话，`data.activeAccesses` 走不通时\n\
         分不清是 data 不在还是 activeAccesses 不在。"
    );
    assert!(
        body.contains("回执实际内容"),
        "必须把回执的实际内容带出来 —— 否则改脚本的人只能猜字段名。"
    );
}

/// 空值判定要覆盖四种形状。
#[test]
fn emptiness_covers_all_shapes() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("if *not_empty {") else {
        panic!("找不到 not_empty 判定");
    };
    let tail = &node[at..];
    let end = tail
        .find("if let Some(want) = equals")
        .unwrap_or(tail.len());
    let body = &tail[..end];

    for (pat, why) in [
        ("Value::Null", "null 要算空"),
        ("Value::String", "空字符串要算空"),
        (
            "Value::Array",
            "空数组要算空 —— 这正是 activeAccesses 那个场景",
        ),
        ("Value::Object", "空对象要算空"),
    ] {
        assert!(body.contains(pat), "空值判定必须覆盖 {pat}：{why}");
    }
    assert!(
        body.contains("trim()"),
        "字符串要先 trim 再判空 —— 回执里出现空白字符是常事，\n\
         只判 `is_empty()` 会把 \" \" 当成有内容。"
    );
}

/// 比较时要按字符串比，不能直接比 Value。
///
/// 回执里的值可能是数字 `8`、布尔 `true`、字符串 `"8"`，
/// 而脚本里写的一定是字符串。直接比 `Value` 会让
/// `8 == "8"` 判成不等 —— 断言红而实际正确。
#[test]
fn equals_compares_as_string() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("if let Some(want) = equals") else {
        panic!("找不到 equals 判定");
    };
    let tail = &node[at..];
    let end = tail
        .find("\n            }\n        }\n    }")
        .unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("Value::String(s) => s.clone()"),
        "字符串值要取出原样比较"
    );
    assert!(
        body.contains("other => other.to_string()"),
        "非字符串值要 `to_string()` 再比。\n\
         直接比 `Value` 的话，回执里的数字 `8` 和脚本里的 `\"8\"`\n\
         会被判成不等 —— 断言红而实际正确。"
    );
}

/// 三种失败都必须真的 `return Err`，不能只是记日志。
#[test]
fn all_failures_return_err() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::Assert {") else {
        panic!("找不到 Assert 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::").unwrap_or(tail.len());
    let body = &tail[..end];

    let errs = body.matches("return Err").count();
    assert!(
        errs >= 4,
        "四种失败都要 return Err（字段不存在 / 路径走不通 / 空 / 值不等），\
         实际只找到 {errs} 处。\n\
         只记日志不报错的话，任务照样记 done —— 那就是这条守卫要防的假成功。"
    );
}

/// **`notEmpty` 必须能被反序列化进来。**
///
/// ## 这条守的是一个静默丢字段（2026-12-11 实测两次）
///
/// `Action` 上有 `#[serde(rename_all = "snake_case")]`，它会把
/// 字段名也一起改成 snake_case。于是：
///
/// ```text
/// 剧本里写           实际期望的 JSON 键
/// notEmpty    →     not_empty
/// ```
///
/// 而剧本按项目惯例写的是 camelCase（`waitFor` / `allowError` / `inside`
/// 都是显式 rename 的）。不写 rename 时 `notEmpty` 变成**未知字段**，
/// serde 默认静默忽略 —— 断言就成了空转。
///
/// 这次是校验器抓住了它（「既没有 notEmpty 也没有 equals」），
/// 但如果哪天校验器放宽，这个漏洞就会静默存在。
///
/// 所以这里直接反序列化一段真实剧本片段，验字段真的进来了。
#[test]
fn not_empty_deserializes_from_camel_case() {
    let raw = r#"{
      "do": "assert",
      "field": "X",
      "path": "data.activeAccesses",
      "notEmpty": true,
      "why": "非空才说明拿到了访问权"
    }"#;
    let a: cor3_common::Action = serde_json::from_str(raw).expect("这段剧本片段必须能解析");
    match a {
        cor3_common::Action::Assert { not_empty, .. } => {
            assert!(
                not_empty,
                "`notEmpty: true` 没被读进来 —— 断言会变成空转。\n\
                 根因通常是漏了 `#[serde(rename = \"notEmpty\")]`，\n\
                 而枚举上的 `rename_all = \"snake_case\"` 会把它改成 `not_empty`，\n\
                 serde 默认静默忽略未知字段。"
            );
        }
        other => panic!("解析成了别的动作：{other:?}"),
    }
}

/// 反证：空转的断言会被校验器拒掉。
#[test]
fn hollow_assert_is_rejected() {
    let policy = cor3_common::GuardPolicy::default();
    let raw = r#"{
      "steps": [
        { "do": "assert", "field": "X", "why": "看着像验过了" }
      ]
    }"#;
    let err = cor3_common::parse_playbook(raw, &policy)
        .expect_err("既没 notEmpty 也没 equals 的断言必须被拒");
    assert!(
        err.contains("不会检查任何东西"),
        "报错要说清「这条断言什么都没检查」。\n\
         空转的断言比没写更糟：读剧本的人以为验过了。\n\
         实际报错：{err}"
    );
}

/// 反证：缺 `why` 的断言会被拒掉。
#[test]
fn assert_without_why_is_rejected() {
    let policy = cor3_common::GuardPolicy::default();
    let raw = r#"{
      "steps": [
        { "do": "assert", "field": "X", "path": "a.b", "notEmpty": true }
      ]
    }"#;
    let err = cor3_common::parse_playbook(raw, &policy).expect_err("缺 why 的断言必须被拒");
    assert!(
        err.contains("缺 `why`"),
        "要说清为什么需要 why：断言失败时那条报错是唯一的线索。\n\
         实际报错：{err}"
    );
}

/// **数组上走非数字路径段时，要取最后一份读数。**
///
/// ## 这条守的是哪次误报（2026-12-11 实测）
///
/// `mainline-hack` 连着读三次 `get.login.status` —— 前两次「还没拿到」、
/// 第三次拿到。`collect_reading` 把同名回执累积成数组
/// （那是给「hack 前后对比」用的，设计如此）。
///
/// 于是 result 里是 `[{...}, {...}, {...}]`，而断言写的
/// `path: "data.activeAccesses"` 在数组上走不通，报：
///
/// > 里没有路径 `data.activeAccesses`（走不通的那一段是 `data`）
///
/// 那是**误报**：数据完全正确，只是断言走法不匹配累积语义。
///
/// 而语义上最后一份才是当前状态。前两次读数为「没有 access」是正常的，
/// 第三次才是判据。
#[test]
fn array_path_takes_the_last_reading() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("let next = match &cur {") else {
        panic!("找不到路径钻取逻辑");
    };
    let tail = &node[at..];
    let end = tail.find("match next {").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        body.contains("a.last()"),
        "数组上走非数字段时要取最后一个元素。\n\
         多次读数里最后一份才是当前状态 —— 前两次「还没拿到」是正常的。\n\
         不取最后一份的话，断言永远在判过时的数据。"
    );
    assert!(
        body.contains("seg.parse::<usize>()"),
        "仍要支持显式数字索引 `0.data.x` —— 有时确实要看第一份。"
    );
}
/// 反证：剧本库里真的用上了。
#[test]
fn a_playbook_actually_asserts() {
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
        if raw.contains(r#""do": "assert""#) || raw.contains(r#""do":"assert""#) {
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
        "一份剧本都没用 `assert` —— 上面那些断言就成了空转。\n\
         `mainline-hack` 必须断言 `data.activeAccesses` 非空：\n\
         它跑完报 done 而 activeAccess 是 none，这个假成功刚刚发生过。"
    );
}
