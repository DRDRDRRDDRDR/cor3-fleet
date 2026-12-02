//! 服务器程序的库部分，便于集成测试直接起一个实例。

pub mod api;
pub mod llm;
pub mod panel;
pub mod planner;
pub mod scheduler;
pub mod store;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use sha2::{Digest, Sha256};

use llm::LlmClient;
use store::Store;

pub struct AppState {
    pub store: Store,
    pub llm: LlmClient,
    pub admin_token: String,
    pub register_code: String,
    pub planner_model: String,
    pub playbook_dir: PathBuf,
    pub evidence_dir: PathBuf,
}

impl AppState {
    pub fn new(
        store: Store,
        llm: LlmClient,
        admin_token: impl Into<String>,
        register_code: impl Into<String>,
        planner_model: impl Into<String>,
        playbook_dir: impl Into<PathBuf>,
        evidence_dir: impl Into<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            llm,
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

/// 组装 HTTP 路由：管理接口、节点长连接、面板。
/// 网关是独立进程（LiteLLM），不在本进程里。
pub fn build_router(state: Arc<AppState>) -> Router {
    api::router(state)
}

#[cfg(test)]
mod tests {
    use cor3_common::Action;
    use std::path::Path;

    /// 脚本库里的每个脚本都必须能被解析成动作序列，且不能含清档命令。
    #[test]
    fn playbooks_parse_and_are_safe() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("playbooks 目录不存在") {
            let p = entry.unwrap().path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let raw = std::fs::read_to_string(&p).unwrap();
            let actions: Vec<Action> = serde_json::from_str(&raw)
                .unwrap_or_else(|e| panic!("{} 解析失败：{e}", p.display()));
            assert!(!actions.is_empty(), "{} 是空脚本", p.display());
            for a in &actions {
                if let Action::TerminalCmd { cmd } = a {
                    assert!(
                        !cmd.trim().eq_ignore_ascii_case("restore"),
                        "{} 里出现了 restore",
                        p.display()
                    );
                }
            }
            checked += 1;
        }
        assert!(checked >= 5, "至少应当有 5 个脚本，实际 {checked}");
    }
}
