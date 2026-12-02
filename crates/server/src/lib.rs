//! 服务器程序的库部分，便于集成测试直接起一个实例。

pub mod api;
pub mod panel;
pub mod planner;
pub mod store;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use cor3_gateway::Gateway;
use sha2::{Digest, Sha256};

use store::Store;

pub struct AppState {
    pub store: Store,
    pub gw: Arc<Gateway>,
    pub admin_token: String,
    pub register_code: String,
    pub planner_model: String,
    pub playbook_dir: PathBuf,
    pub evidence_dir: PathBuf,
}

impl AppState {
    pub fn new(
        store: Store,
        gw: Arc<Gateway>,
        admin_token: impl Into<String>,
        register_code: impl Into<String>,
        planner_model: impl Into<String>,
        playbook_dir: impl Into<PathBuf>,
        evidence_dir: impl Into<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            gw,
            admin_token: admin_token.into(),
            register_code: register_code.into(),
            planner_model: planner_model.into(),
            playbook_dir: playbook_dir.into(),
            evidence_dir: evidence_dir.into(),
        })
    }

    pub fn playbook_names(&self) -> Vec<String> {
        let mut out = vec![];
        if let Ok(rd) = std::fs::read_dir(&self.playbook_dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("yaml")
                    || p.extension().and_then(|s| s.to_str()) == Some("json")
                {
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

/// 组装完整的 HTTP 路由：管理接口、节点长连接、网关。
pub fn build_router(state: Arc<AppState>) -> Router {
    let gw = state.gw.clone();
    api::router(state).merge(gw.router())
}
