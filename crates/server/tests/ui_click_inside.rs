//! `ui_click` 的 `inside` 参数守卫。
//!
//! ## 这条守的是哪个需求（2026-12-11）
//!
//! 主线要买 Porter-lite r4. 但市场里 7 张商品卡片的购物车按钮
//! **共用同一个选择器** `[data-component-name="LotCardCartButton"]`：
//!
//!   PSU / GPU / CPU / Porter-lite / Seeker / RE-nova / D-Badger
//!
//! 直接 `querySelector` 永远返回第一个 —— 那是 PSU 的按钮。
//!
//! 而点错商品的代价是**真的花钱**：买回来一件用不上的硬件，
//! 余额少了、主线还卡着。这类错误比「点不到」糟得多，
//! 因为它报了成功、界面也确实动了，只是买错了东西。
//!
//! ## 修法
//!
//! `ui_click` 加 `inside`：先找「innerText 含这段文字的最内层容器」，
//! 再在它内部 `querySelector`。找到后打唯一标记，
//! 让命中测试与点击都指向它。
//!
//! ## 这组测试守什么
//!
//! 1. 字段在、能反序列化（`inside` 要 rename 到正确的键名）
//! 2. 找不到容器或容器里没目标 —— 都必须报错，不许猜
//! 3. signature 要带 `inside`（否则 G6 会把「买 PSU」和「买 Porter-lite」
//!    当成同一个重复动作）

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

/// 字段必须在，能反序列化，执行器真的读它。
#[test]
fn inside_field_exists_and_is_read() {
    let lib = read("crates/common/src/lib.rs");
    assert!(
        lib.contains("inside: Option<String>"),
        "`ui_click` 必须有 inside 字段"
    );

    let node = read("crates/node/src/executor.rs");
    assert!(
        node.contains("inside.as_deref()"),
        "执行器必须读这个字段 —— 声明了不用等于没加"
    );
    assert!(
        node.contains("data-cor3-inside"),
        "必须打唯一标记。\n\
         不打标记的话，后面按选择器找还会选到第一个匹配 ——\
         那就是「明明限定了容器、却点到别处」。"
    );
}

/// 找不到容器、或容器里没目标 —— 都必须报错，不许退回「点第一个」。
#[test]
fn inside_never_falls_back_to_guessing() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("inside.as_deref()") else {
        panic!("找不到 inside 逻辑");
    };
    // 按分支边界取，不用固定窗口 —— 固定窗口会随代码增长而失效
    // （这个仓库里已经因为这个坑红过三次）。
    let tail = &node[at..];
    let end = tail
        .find("\n                if !sel.is_empty()")
        .unwrap_or(3000);
    let seg: String = tail[..end].chars().take(6000).collect();

    assert!(
        seg.contains("找不到既含该文字又有目标元素的容器"),
        "容器找不到时必须明确报这个 —— 不能悄悄退回全局 querySelector。\n\
         措辞强调「既含该文字又有目标元素」是有原因的：只看「含文字」会选到\n\
         标题那一小段 div（里面没按钮），只看「有目标元素」会选到整个市场\n\
         （第一个按钮是别的商品的）。两个条件都满足才可能是正确的那张卡片。"
    );
    assert!(
        seg.contains("容器里没有目标元素"),
        "容器里没目标时必须报这个"
    );
    assert!(
        seg.contains("return Err"),
        "两个失败分支都要 return Err。\n\
         只有 Ok 路径的话，找不到就静默点别处，那就是花钱买错东西。"
    );
    assert!(
        seg.contains("真的花钱"),
        "报错理由要写清代价 —— 让改脚本的人知道这不是「点不到」那么轻。"
    );
}

/// signature 要带 `inside`。
#[test]
fn signature_includes_inside() {
    let lib = read("crates/common/src/lib.rs");
    // 在 UiClick 的 signature 分支里找 inside
    let Some(at) = lib.find("Action::UiClick {\n                selector,") else {
        panic!("找不到 signature 里的 UiClick 分支");
    };
    let seg: String = lib[at..].chars().take(900).collect();
    assert!(
        seg.contains("inside.clone()") || seg.contains("in{}"),
        "signature 必须带 inside。\n\
         不带的话 G6「同一动作重复」会把「买 PSU」和「买 Porter-lite」\n\
         当成同一个动作，第 6 次就拦下来 —— 而那是两件完全不同的东西。\n\
         实际：\n{seg}"
    );
}

/// `ui_scroll_to` 必须回读确认，不许只报「调了 scrollIntoView」。
///
/// ## 这条守的是哪种假成功（2026-12-11）
///
/// 元素可能在**不在任何可滚容器里**，那时 `scrollIntoView` 无声无息地
/// 什么都不做。只报「滚动已执行」的话，后面的点击照样失败，
/// 而错误信息指向的是点击 —— 排查会往错方向走。
#[test]
fn scroll_must_recheck_the_position() {
    let node = read("crates/node/src/executor.rs");
    let Some(at) = node.find("Action::UiScrollTo {") else {
        panic!("找不到 UiScrollTo 分支");
    };
    let tail = &node[at..];
    let end = tail.find("\n            Action::").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(body.contains("scrollIntoView"), "必须真的调 scrollIntoView");
    assert!(
        body.contains("inView"),
        "必须算「有没有进视口」。\n\
         只调 scrollIntoView 不检查的话，元素不在可滚容器里时会静默无效 ——\
         而错误会跑到后面的点击那一步，排查方向就错了。"
    );
    assert!(body.contains("仍在视口外"), "回读发现没进视口时必须报错。");
    // 要给平滑滚动一点时间
    assert!(
        body.contains("sleep"),
        "滚完要等一小会儿 —— 有些界面开了 scroll-behavior:smooth，\
         滚动是异步完成的，立刻回读会拿到旧位置。"
    );
}

/// 反证：`ui_scroll_to` 在动作表与签名里都登记了。
#[test]
fn scroll_is_registered() {
    let lib = read("crates/common/src/lib.rs");
    assert!(
        lib.contains(r#"Action::UiScrollTo { .. } => "ui_scroll_to""#),
        "name() 里必须有它"
    );
    assert!(
        lib.contains("ui_scroll_to:"),
        "signature() 里必须有它 —— 否则 G6 会把不同目标的滚动当成同一动作"
    );
}
///
/// 定义了却没人用，等于这个能力没落地。
#[test]
fn at_least_one_playbook_uses_inside() {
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
        if raw.contains(r#""inside""#) {
            found = true;
            break;
        }
    }
    assert!(
        found,
        "一份脚本都没用 `inside` —— 上面那些断言就成了空转。\n\
         买软件那一步（mainline-buy-software）应该用它。"
    );
}
