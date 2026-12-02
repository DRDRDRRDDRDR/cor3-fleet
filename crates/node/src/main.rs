//! COR3 节点：连接服务器，操作本机的指纹浏览器。
//!
//! 启动：cor3-node [配置文件路径]，默认 ./node.json

mod bitbrowser;
mod cdp;
mod executor;
mod guard;
mod link;
mod spool;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::bitbrowser::BitBrowser;
use crate::executor::Executor;
use crate::link::{AccountEnv, NodeConfig};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileConfig {
    node_id: String,
    server: String,
    #[serde(default)]
    register_code: String,
    #[serde(default = "default_token_file")]
    token_file: String,
    #[serde(default = "default_bb_url")]
    bitbrowser_url: String,
    bitbrowser_key_file: String,
    #[serde(default)]
    extension_dir: String,
    #[serde(default = "default_evidence")]
    evidence_dir: String,
    #[serde(default = "default_playbooks")]
    playbook_dir: String,
    #[serde(default = "default_spool")]
    spool_dir: String,
    #[serde(default)]
    accounts: Vec<AccountCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountCfg {
    alias: String,
    env_id: String,
}

fn default_token_file() -> String {
    "./node-token.txt".into()
}
fn default_bb_url() -> String {
    "http://127.0.0.1:54345".into()
}
fn default_evidence() -> String {
    "./evidence".into()
}
fn default_playbooks() -> String {
    "./playbooks".into()
}
fn default_spool() -> String {
    "./spool".into()
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cor3_node=info".into()),
        )
        .init();

    let cfg_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "node.json".to_string());
    let raw = std::fs::read_to_string(&cfg_path)
        .with_context(|| format!("读不到配置文件 {cfg_path}"))?;
    let fc: FileConfig = serde_json::from_str(&raw).context("配置文件格式不对")?;

    if fc.accounts.is_empty() {
        tracing::warn!("配置里没有任何账号");
    }

    let bb_key = std::fs::read_to_string(&fc.bitbrowser_key_file)
        .with_context(|| format!("读不到指纹浏览器密钥 {}", fc.bitbrowser_key_file))?
        .trim()
        .to_string();

    let executor = Arc::new(Executor::new(
        BitBrowser::new(&fc.bitbrowser_url, bb_key),
        fc.extension_dir.clone(),
        &fc.evidence_dir,
        &fc.playbook_dir,
    ));

    let node_cfg = NodeConfig {
        node_id: fc.node_id.clone(),
        server: fc.server.clone(),
        version: VERSION.to_string(),
        accounts: fc
            .accounts
            .iter()
            .map(|a| AccountEnv {
                alias: a.alias.clone(),
                env_id: a.env_id.clone(),
            })
            .collect(),
    };

    let spool = std::sync::Arc::new(spool::Spool::new(&fc.spool_dir));

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;

    // 令牌：没有就注册一次并写下
    let mut token = std::fs::read_to_string(&fc.token_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    loop {
        if token.is_none() {
            match link::register(&http, &node_cfg, &fc.register_code).await {
                Ok(t) => {
                    if let Some(dir) = Path::new(&fc.token_file).parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    std::fs::write(&fc.token_file, &t)?;
                    tracing::info!("注册成功，令牌已保存");
                    token = Some(t);
                }
                Err(e) => {
                    tracing::error!(error = %e, "注册失败，5 秒后重试");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            }
        }

        let tok = token.clone().unwrap();
        match link::connect(&fc.server, &tok).await {
            Ok(ws) => {
                tracing::info!(node = %fc.node_id, server = %fc.server, "已连接服务器");
                let policy = cor3_common::GuardPolicy::default();
                if let Err(e) =
                    link::run(ws, node_cfg.clone(), executor.clone(), policy, spool.clone()).await
                {
                    tracing::warn!(error = %e, "连接结束");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "连接失败");
                // 令牌可能失效：清掉重注册
                let _ = std::fs::remove_file(&fc.token_file);
                token = None;
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
