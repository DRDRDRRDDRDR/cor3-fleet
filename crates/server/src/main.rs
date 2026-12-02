//! COR3 服务器程序：网关、状态库、任务队列、总管、面板，一个进程。

mod api;
mod panel;
mod planner;
mod store;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use cor3_gateway::{Gateway, GatewayConfig};
use sha2::{Digest, Sha256};

use store::Store;

pub struct AppState {
    pub store: Store,
    pub gw: Arc<Gateway>,
    pub admin_token: String,
    pub register_code: String,
    pub planner_model: String,
    pub playbook_dir: PathBuf,
}

impl AppState {
    pub fn playbook_names(&self) -> Vec<String> {
        let mut out = vec![];
        if let Ok(rd) = std::fs::read_dir(&self.playbook_dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("yaml") {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        out.push(stem.to_string());
                    }
                }
            }
        }
        out.sort();
        out
    }
}

pub fn hash_token(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    format!("{:x}", h.finalize())
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cor3_server=info,cor3_gateway=info,axum=warn".into()),
        )
        .init();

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

    let gw_path = env_or("COR3_GATEWAY_CONFIG", "./gateway.json");
    let gw_cfg: GatewayConfig = if std::path::Path::new(&gw_path).exists() {
        let raw = std::fs::read_to_string(&gw_path)?;
        serde_json::from_str(&raw).context("gateway.json 格式不对")?
    } else {
        tracing::warn!(path = %gw_path, "没有找到网关配置，使用空配置；总管调用会失败");
        GatewayConfig {
            providers: vec![],
            allowed_models: vec![planner_model.clone()],
            daily_budget_usd: 1.0,
            max_input_tokens: 8_000,
            gateway_token: None,
            usd_per_1k_input: 0.0,
            usd_per_1k_output: 0.0,
        }
    };
    let gw = Gateway::new(gw_cfg);

    let store = Store::open(&state_path)?;
    let st = Arc::new(AppState {
        store,
        gw: gw.clone(),
        admin_token,
        register_code,
        planner_model: planner_model.clone(),
        playbook_dir,
    });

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
                match planner::run_once(&st2).await {
                    Ok(v) => tracing::info!(result = %v, "总管运行结束"),
                    Err(e) => tracing::warn!(error = %e, "总管运行失败"),
                }
            }
        });
        tracing::info!(interval_secs = interval, "总管已启动");
    }

    let app = api::router(st).merge(gw.router());

    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!(%listen, "服务器已启动");
    println!("cor3-server listening on http://{listen}");
    axum::serve(listener, app).await?;
    Ok(())
}
