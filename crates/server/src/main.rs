//! COR3 服务器程序：网关、状态库、任务队列、总管、面板，一个进程。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use cor3_log::{DailyLog, LogTarget};
use cor3_server::{build_router, llm::LlmClient, store::Store, AppState};

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn log_filter() -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "cor3_server=info,cor3_gateway=info,axum=warn".into())
}

#[tokio::main]
async fn main() -> Result<()> {
    // 任何 panic 都留痕。之前用 abort，进程直接消失，日志里一个字都没有。
    std::panic::set_hook(Box::new(|info| {
        let line = format!("{} {info}\n", chrono::Utc::now());
        eprint!("PANIC {line}");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("data/panic.log")
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    }));

    // 日志两处各一份：stdout（systemd / 服务包装器收）与
    // `{COR3_LOG_DIR}/server-YYYYMMDD.log`（默认 ./logs，每天一个，留 7 天）。
    // 以前只有 stdout，服务一装上就什么都没有了，事后只能靠人回忆。
    // 面板上的「看日志」要知道去哪个目录读；关掉落文件时是 None。
    let log_target = cor3_log::target(std::env::var("COR3_LOG_DIR").ok().as_deref(), "./logs");
    let log_dir = match &log_target {
        LogTarget::Dir(d) => Some(d.clone()),
        LogTarget::Off => None,
    };
    match log_target {
        LogTarget::Dir(dir) => {
            let log = DailyLog::new(&dir, "server");
            let path = log.path_for_today();
            tracing_subscriber::fmt()
                .with_env_filter(log_filter())
                .with_writer(log)
                .init();
            tracing::info!(
                file = %path.display(),
                keep_days = cor3_log::DEFAULT_KEEP_DAYS,
                "日志同时写文件（每天一个，过期的自动清）"
            );
        }
        LogTarget::Off => {
            tracing_subscriber::fmt()
                .with_env_filter(log_filter())
                .init();
            tracing::info!("日志只写 stdout（COR3_LOG_DIR=off）");
        }
    }

    let listen: SocketAddr = env_or("COR3_LISTEN", "127.0.0.1:8421")
        .parse()
        .context("COR3_LISTEN 不是合法地址")?;
    let state_path = env_or("COR3_STATE", "./cor3-state.json");
    let admin_token = env_or("COR3_ADMIN_TOKEN", "");
    if admin_token.len() < 8 {
        tracing::warn!("COR3_ADMIN_TOKEN 未设置或过短，管理接口将无法通过鉴权");
    }
    let register_code = env_or("COR3_REGISTER_CODE", "");
    let planner_model = env_or("COR3_MODEL", "deepseek-v4-1-flash");
    let playbook_dir = PathBuf::from(env_or("COR3_PLAYBOOKS", "./playbooks"));
    let evidence_dir = PathBuf::from(env_or("COR3_EVIDENCE_DIR", "./evidence"));

    // 网关是独立的 LiteLLM 进程，用 gateway/config.yaml 配置
    let gateway_url = env_or("COR3_GATEWAY_URL", "http://127.0.0.1:4000/v1");
    let gateway_token = std::env::var("COR3_GATEWAY_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());
    let llm = LlmClient::new(gateway_url.clone(), gateway_token);
    tracing::info!(%gateway_url, "使用外部网关");

    let store = Store::open(&state_path)?;
    if let Some(limit) = std::env::var("COR3_PLANNER_DAILY_LIMIT")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
    {
        store.set_planner_limit(limit);
    }
    let st = AppState::new(
        store,
        llm,
        admin_token,
        register_code,
        planner_model.clone(),
        playbook_dir,
        evidence_dir,
        log_dir,
    );

    if env_or("COR3_PLANNER", "on") == "on" {
        let interval: u64 = env_or("COR3_PLANNER_INTERVAL_SECS", "600")
            .parse()
            .unwrap_or(600);
        let st2 = st.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(interval));
            tick.tick().await;
            loop {
                tick.tick().await;
                match cor3_server::planner::run_once(&st2).await {
                    Ok(v) => tracing::info!(result = %v, "总管运行结束"),
                    Err(e) => {
                        // 连败次数与面板横幅同一口径，日志里也带上，免得两头对不上
                        let h = st2.store.planner_health();
                        tracing::warn!(
                            error = %e,
                            streak = h.consecutive_failures,
                            alert = h.alert(),
                            "总管运行失败"
                        );
                    }
                }
            }
        });
        tracing::info!(interval_secs = interval, "总管已启动");
    }

    // 调度器：不依赖模型，保证基础循环一直转
    if env_or("COR3_SCHEDULER", "on") == "on" {
        let interval: u64 = env_or("COR3_SCHEDULER_INTERVAL_SECS", "30")
            .parse()
            .unwrap_or(30);
        let st3 = st.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(interval));
            tick.tick().await;
            loop {
                tick.tick().await;
                let now = chrono::Utc::now().timestamp();
                let n = cor3_server::scheduler::tick(&st3, now);
                if n > 0 {
                    tracing::info!(created = n, "调度器下发任务");
                }
            }
        });
        tracing::info!(interval_secs = interval, "调度器已启动");
    }

    // 历史裁剪：独立于调度器，一小时看一眼。
    // 任务表与账本只增不减，不裁的话状态文件迟早长到每次落盘都卡。
    {
        let keep_days: i64 = env_or("COR3_KEEP_DAYS", "14").parse().unwrap_or(14);
        let keep_tasks: usize = env_or("COR3_KEEP_TASKS", "3000").parse().unwrap_or(3000);
        let st4 = st.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3600));
            loop {
                tick.tick().await;
                let now = chrono::Utc::now().timestamp();
                let r = st4.store.prune(now, keep_days, keep_tasks);
                if !r.is_empty() {
                    tracing::info!(
                        tasks = r.tasks,
                        ledger = r.ledger,
                        events = r.events,
                        keep_days,
                        keep_tasks,
                        "裁剪历史"
                    );
                }
            }
        });
        tracing::info!(keep_days, keep_tasks, "历史裁剪已启动");
    }

    let app = build_router(st);
    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!(%listen, "服务器已启动");
    println!("cor3-server listening on http://{listen}");
    axum::serve(listener, app).await?;
    Ok(())
}
