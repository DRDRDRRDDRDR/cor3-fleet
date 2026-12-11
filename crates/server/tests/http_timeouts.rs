//! HTTP 超时的分层守卫。
//!
//! ## 这条守的是哪次故障（2026-12-11 实测）
//!
//! 买软件的脚本有 15 步（开窗 → 等市场 → 点卡片 → 等确认框 → 点购买）。
//! 跑到一半报：
//!
//! ```text
//! error decoding response body: request or response body error: operation timed out
//! ```
//!
//! 根因：`BitBrowser` 的 HTTP client 超时是 **20 秒**，而
//! `browser-open` 要启动整个 Chromium 实例 —— 冷启动 + 加载扩展
//! 经常超过 20 秒。于是请求被我们自己掐断，而浏览器其实正在启动。
//!
//! ## 为什么不能只把 20 改成 120
//!
//! 端口查询（`/browser/ports`）用同一个 client。它要 120 秒的话，
//! BitBrowser 挂掉时每个探活要干等两分钟才知道「连不上」——
//! 排查被拖死。
//!
//! 一个超时值同时满足「启动浏览器」和「快速探活」是不可能的。
//! 所以分两个 client。
//!
//! ## 这组测试守什么
//!
//! 1. 必须有快慢两个 client
//! 2. 慢的 ≥ 120 秒（够 Chromium 冷启动）
//! 3. 快的 ≤ 30 秒（探活要快失败）
//! 4. `targets()` 不许用无超时的 `reqwest::get`（默认没有超时，会挂死）

use std::path::Path;

fn bitbrowser_src() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("上一层")
        .join("node")
        .join("src")
        .join("bitbrowser.rs");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不到 {}: {e}", p.display()))
}

/// 必须有两个 client，超时分层。
#[test]
fn http_clients_are_split_into_slow_and_fast() {
    let src = bitbrowser_src();

    assert!(
        src.contains("http_fast"),
        "必须有 `http_fast` 这个快 client。\n\
         只有一个 client 的话，要么「启动浏览器」超时，要么「探活」慢死 ——\
         一个值满足不了两种场景。"
    );

    // 慢的要够长
    let slow_ok = src.contains("from_secs(120)") || src.contains("from_secs(180)");
    assert!(
        slow_ok,
        "慢 client 的超时要不小于 120 秒。\n\
         `browser-open` 要启动 Chromium + 加载扩展，实测经常超过 20 秒。\n\
         20 秒会把它掐断，报「operation timed out」而浏览器其实正在启动。"
    );

    // 快的要短
    assert!(
        src.contains("from_secs(20)") || src.contains("from_secs(15)"),
        "快 client 的超时要短（15~20 秒）。\n\
         探活失败得够快，否则 BitBrowser 挂掉时每个请求干等两分钟。"
    );
}

/// `targets()` 不许用无超时的 `reqwest::get`。
///
/// `reqwest::get` 用的是默认 client —— **没有超时**。
/// CDP 端口不通时它会一直挂着，把整个任务拖到节点侧超时，
/// 而错误信息只说「timed out」，看不出是卡在哪一步。
#[test]
fn targets_does_not_use_the_default_client() {
    let src = bitbrowser_src();

    let Some(at) = src.find("pub async fn targets(") else {
        panic!("找不到 targets()");
    };
    let tail = &src[at..];
    let end = tail.find("\n    pub async fn ").unwrap_or(tail.len());
    let body = &tail[..end];

    assert!(
        !body.contains("reqwest::get("),
        "`targets()` 不许用 `reqwest::get`。\n\
         它用默认 client，**没有超时** —— CDP 端口不通时会永远挂着，\n\
         把整个任务拖到节点侧超时。要用 `http_fast`。\n\
         实际：\n{body}"
    );
    assert!(
        body.contains("http_fast"),
        "`targets()` 要用快 client（那是只读轻请求）"
    );
}

/// 反证：两个超时值真的不同，且一个长一个短。
#[test]
fn the_two_timeouts_are_actually_different() {
    let src = bitbrowser_src();
    // 数一下 from_secs 的出现
    let has_long = src.contains("from_secs(120)");
    let has_short = src.contains("from_secs(20)");
    assert!(
        has_long && has_short,
        "必须同时出现 120 秒和 20 秒两个值。\n\
         只有一个说明没分层，那会把另一边的场景弄坏。\n\
         长={has_long} 短={has_short}"
    );
}
