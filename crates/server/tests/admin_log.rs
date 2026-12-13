//! `GET /api/admin/log`：面板上「看日志」背后的那一条。
//!
//! 三件事必须成立：
//! 1. 没令牌、令牌错 → 401（日志里有节点令牌、账号别名，不是公开内容）；
//! 2. 正常取 → 结尾若干行，按时间顺序；
//! 3. 文件名只能由服务器拼——传日期以外的任何东西都进不来。

use std::path::PathBuf;
use std::sync::Arc;

use cor3_server::{build_router, llm::LlmClient, store::Store, AppState};
use serde_json::Value;

const ADMIN: &str = "test-admin-token";

struct Server {
    base: String,
    log_dir: PathBuf,
}

/// 起一个服务器，日志目录里预置一份「今天」的 server-YYYYMMDD.log。
async fn start(log_dir: Option<PathBuf>) -> Server {
    let dir = std::env::temp_dir().join(format!("cor3-logapi-{}", unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("state.json")).unwrap();
    let llm = LlmClient::new("http://127.0.0.1:1/v1", None);
    let logs = log_dir.unwrap_or_else(|| dir.join("logs"));
    std::fs::create_dir_all(&logs).unwrap();
    let st = AppState::new(
        store,
        llm,
        ADMIN,
        "reg123",
        "test-model",
        Vec::new(),
        dir.join("playbooks"),
        dir.join("evidence"),
        Some(logs.clone()),
    );
    let app = build_router(Arc::clone(&st));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Server {
        base: format!("http://{addr}"),
        log_dir: logs,
    }
}

fn unique() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    // 纳秒在 Windows 上不保证每次调用都变（同一 tick 内会拿到同一个数），
    // 两个用例撞进同一个临时目录时，后写的 2 行会把前一个用例的 30 行整份盖掉，
    // 表现为「tail 只回了 2 行」——和被测代码毫无关系的偶发失败。
    // 加进程内计数器，同一进程里绝不重号。
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{}", std::process::id(), n, seq)
}

/// 今天（服务器用的是本地日期，测试跟着来）。
fn today_name() -> String {
    cor3_log::file_name("server", chrono::Local::now().date_naive())
}

fn write_today(srv: &Server, body: &str) {
    std::fs::write(srv.log_dir.join(today_name()), body).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_tail_needs_the_admin_token() {
    let srv = start(None).await;
    write_today(&srv, "line a\nline b\n");
    let http = reqwest::Client::new();

    let r = http
        .get(format!("{}/api/admin/log", srv.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401, "没有令牌不能读日志");

    let r = http
        .get(format!("{}/api/admin/log", srv.base))
        .bearer_auth("wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401, "错令牌不能读日志");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_tail_returns_the_end_of_todays_file() {
    let srv = start(None).await;
    let mut body = String::new();
    for i in 0..30 {
        body.push_str(&format!("2026-12-03T10:00:{i:02}Z  INFO 第 {i} 行\n"));
    }
    write_today(&srv, &body);
    let http = reqwest::Client::new();

    let v: Value = http
        .get(format!("{}/api/admin/log?lines=5", srv.base))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(v["ok"], true);
    assert_eq!(v["file"], today_name(), "只回文件名，不回路径");
    assert_eq!(v["count"], 5);
    assert_eq!(v["truncated"], true, "前面还有 25 行没给");
    let lines = v["lines"].as_array().unwrap();
    assert!(
        lines[4].as_str().unwrap().contains("第 29 行"),
        "最后一行应当是文件末尾"
    );
    assert!(lines[0].as_str().unwrap().contains("第 25 行"));
    assert!(
        !v["file"].as_str().unwrap().contains('/') && !v["file"].as_str().unwrap().contains('\\'),
        "文件名字段不该带目录"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_list_shows_which_days_exist_newest_first() {
    let srv = start(None).await;
    write_today(&srv, "today\n");
    let today = chrono::Local::now().date_naive();
    for back in 1..=2 {
        let d = today - chrono::Duration::days(back);
        std::fs::write(srv.log_dir.join(cor3_log::file_name("server", d)), b"old\n").unwrap();
    }
    // 目录里的其它东西一个都不该出现在清单里
    std::fs::write(srv.log_dir.join("node-20200101.log"), b"n").unwrap();
    std::fs::write(srv.log_dir.join("notes.txt"), b"t").unwrap();
    let http = reqwest::Client::new();

    let r = http
        .get(format!("{}/api/admin/logs", srv.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401, "没有令牌不能列日志");

    let v: Value = http
        .get(format!("{}/api/admin/logs", srv.base))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(v["ok"], true);
    assert_eq!(v["today"], today.format("%Y%m%d").to_string());
    let files = v["files"].as_array().unwrap();
    assert_eq!(
        files.len(),
        3,
        "只有 server-YYYYMMDD.log 算，node-/txt 不算"
    );
    assert_eq!(files[0]["today"], true);
    // 倒序：今天 → 昨天 → 前天
    let days: Vec<&str> = files
        .iter()
        .map(|f| f["compact"].as_str().unwrap())
        .collect();
    let want: Vec<String> = (0..3)
        .map(|back| {
            (today - chrono::Duration::days(back))
                .format("%Y%m%d")
                .to_string()
        })
        .collect();
    assert_eq!(days, want.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    // compact 就是 /api/admin/log?date= 能吃的那种 8 位数字，面板原样填过去
    assert_eq!(
        files[1]["date"],
        (today - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string()
    );
    assert!(files[1]["name"].as_str().unwrap().ends_with(".log"));
    assert!(files[1]["bytes"].as_u64().unwrap() > 0);
    assert_eq!(files[2]["today"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_tail_rejects_anything_that_is_not_a_date() {
    let srv = start(None).await;
    write_today(&srv, "x\n");
    let http = reqwest::Client::new();

    // 目录穿越的三种常见写法：都必须是 400，不能变成「读到了别的文件」
    for bad in [
        "..%2F..%2Fstate.json",
        "..%2F..%2F..%2Fetc%2Fpasswd",
        "server-20261203.log",
        "2026-12-03",
        "2026120x",
    ] {
        let r = http
            .get(format!("{}/api/admin/log?date={bad}", srv.base))
            .bearer_auth(ADMIN)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "date={bad} 应当被拒");
    }

    // 合法日期但没有日志：404，并把期望的文件名说出来，免得人去翻目录
    let r = http
        .get(format!("{}/api/admin/log?date=19990101", srv.base))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["file"], "server-19990101.log");
    assert!(v["error"].as_str().unwrap().contains("还没有日志"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_tail_says_so_when_file_logging_is_off() {
    // COR3_LOG_DIR=off 时构造出来的是 None：接口要说清「只能看 stdout」，
    // 而不是报一个看不懂的 500。
    let dir = std::env::temp_dir().join(format!("cor3-logoff-{}", unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("state.json")).unwrap();
    let st = AppState::new(
        store,
        LlmClient::new("http://127.0.0.1:1/v1", None),
        ADMIN,
        "reg123",
        "test-model",
        Vec::new(),
        dir.join("playbooks"),
        dir.join("evidence"),
        None,
    );
    let app = build_router(Arc::clone(&st));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let r = reqwest::Client::new()
        .get(format!("http://{addr}/api/admin/log"))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let v: Value = r.json().await.unwrap();
    assert!(
        v["error"].as_str().unwrap().contains("COR3_LOG_DIR=off"),
        "要指出是日志落文件被关了"
    );

    // 列清单那一条也要说同一句话：不能一个说「关了」一个报 500
    let r = reqwest::Client::new()
        .get(format!("http://{addr}/api/admin/logs"))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let v: Value = r.json().await.unwrap();
    assert!(v["error"].as_str().unwrap().contains("COR3_LOG_DIR=off"));
}
