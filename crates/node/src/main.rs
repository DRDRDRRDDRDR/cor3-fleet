//! COR3 节点：连接服务器，操作本机的指纹浏览器。
//!
//! 启动：cor3-node [配置文件路径]，默认 ./node.json

mod bitbrowser;
mod cdp;
mod executor;
mod guard;
mod link;
mod playbooks;
mod spool;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::bitbrowser::BitBrowser;
use crate::executor::Executor;
use crate::link::{AccountEnv, NodeConfig};
use cor3_log::{DailyLog, LogTarget};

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
    /// 日志目录。空 = 用默认 `./logs`，`off` = 只写 stdout。
    #[serde(default)]
    log_dir: Option<String>,
    /// 默认 false：绝不在没人看着的时候打开或重开环境。
    #[serde(default)]
    allow_open: bool,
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
    let args: Vec<String> = std::env::args().collect();
    let check_mode = args.iter().any(|a| a == "--check");
    let cfg_path = args
        .iter()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "node.json".to_string());
    let raw =
        std::fs::read_to_string(&cfg_path).with_context(|| format!("读不到配置文件 {cfg_path}"))?;
    let fc: FileConfig = serde_json::from_str(&raw).context("配置文件格式不对")?;

    // 日志在读到配置之后才接线：目录是配置里的（`logDir`，默认 ./logs），
    // `COR3_LOG_DIR` 可以临时改道或设成 off。配置读不出来时还没日志，
    // 但那种错会由 main 返回、打到 stderr 上，本来就看得见。
    let log_target = cor3_log::target(
        std::env::var("COR3_LOG_DIR").ok().as_deref(),
        fc.log_dir.as_deref().unwrap_or("./logs"),
    );
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "cor3_node=info".into())
    };
    match &log_target {
        LogTarget::Dir(dir) => {
            let log = DailyLog::new(dir, "node");
            let path = log.path_for_today();
            tracing_subscriber::fmt()
                .with_env_filter(filter())
                .with_writer(log)
                .init();
            tracing::info!(
                file = %path.display(),
                keep_days = cor3_log::DEFAULT_KEEP_DAYS,
                "日志同时写文件（每天一个，过期的自动清）"
            );
        }
        LogTarget::Off => {
            tracing_subscriber::fmt().with_env_filter(filter()).init();
            tracing::info!("日志只写 stdout（COR3_LOG_DIR=off）");
        }
    }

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
        fc.allow_open,
    ));

    if check_mode {
        return self_check(&fc, &executor, &log_target);
    }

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
                if let Err(e) = link::run(
                    ws,
                    node_cfg.clone(),
                    executor.clone(),
                    policy,
                    spool.clone(),
                )
                .await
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

/// 只做 TCP 连通性检查，避免为一个自检再引入阻塞版 HTTP 客户端。
fn tcp_reachable(server: &str) -> bool {
    use std::net::ToSocketAddrs;
    let host_port = server
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let host_port = if host_port.contains(':') {
        host_port.to_string()
    } else if server.starts_with("https://") {
        format!("{host_port}:443")
    } else {
        format!("{host_port}:80")
    };
    match host_port.to_socket_addrs() {
        Ok(mut addrs) => addrs
            .next()
            .map(|a| {
                std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(5)).is_ok()
            })
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// 自检：不开浏览器，只验证配置、密钥、目录与服务器连通性。
fn self_check(fc: &FileConfig, executor: &Executor, log_target: &LogTarget) -> Result<()> {
    let mut ok = true;
    let line = |name: &str, pass: bool, detail: String| {
        println!(
            "{} {:<28} {}",
            if pass { "[ok]  " } else { "[fail]" },
            name,
            detail
        );
    };

    line("配置文件", true, format!("{} 个账号", fc.accounts.len()));
    line("节点编号", !fc.node_id.is_empty(), fc.node_id.clone());
    line("服务器地址", !fc.server.is_empty(), fc.server.clone());

    let key_ok = std::fs::read_to_string(&fc.bitbrowser_key_file)
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    line("指纹浏览器密钥", key_ok, fc.bitbrowser_key_file.clone());
    ok &= key_ok;

    let spool = std::path::Path::new(&fc.spool_dir);
    let spool_ok = std::fs::create_dir_all(spool).is_ok()
        && std::fs::write(spool.join(".check"), b"1").is_ok()
        && std::fs::remove_file(spool.join(".check")).is_ok();
    line("回执目录可写", spool_ok, fc.spool_dir.clone());
    ok &= spool_ok;

    // 目录里躺着的 json 就是「还没被服务器确认的回执」。断线补发靠它们，
    // 数量一直不掉说明服务器那条路没通（自检不阻止启动，只把这个数报出来）。
    let waiting = spool::Spool::new(&fc.spool_dir).count();
    line(
        "待补发回执",
        true,
        format!("{waiting} 条（>0 且不下降说明服务器没回 ack）"),
    );

    let evidence_ok = std::fs::create_dir_all(&fc.evidence_dir).is_ok();
    line("证据目录可写", evidence_ok, fc.evidence_dir.clone());
    ok &= evidence_ok;

    // 日志写不进去不会拦住启动（stdout 还有一份），但等真出事那天才发现
    // 「日志一直是空的」就晚了，所以自检顺手写一个探针文件。
    match log_target {
        LogTarget::Dir(dir) => {
            let writable = cor3_log::probe_writable(dir);
            line(
                "日志目录可写",
                writable,
                format!(
                    "{}（每天一个文件，留 {} 天）",
                    dir.display(),
                    cor3_log::DEFAULT_KEEP_DAYS
                ),
            );
            ok &= writable;
        }
        LogTarget::Off => println!("[info] {:<28} 已关闭（只写 stdout）", "日志目录"),
    }

    // 脚本目录：少拷 playbooks/ 或名字对不上，只会在跑任务时静默「跳过 N 步」，
    // 所以自检就按动作表把每个脚本过一遍，坏的逐个点名。
    let books = playbooks::scan(
        std::path::Path::new(&fc.playbook_dir),
        &cor3_common::GuardPolicy::default(),
    );
    line(
        "脚本目录",
        books.ok(),
        format!("{} 个脚本通过{}", books.names.len(), books.detail()),
    );
    ok &= books.ok();
    for (file, why) in &books.broken {
        line(&format!("脚本 {file}"), false, why.clone());
    }
    for file in &books.ignored {
        println!("[warn] 脚本 {file} 不是 .json，节点与服务器都不会用到（脚本库只放 .json）");
    }
    // 「能跑」和「验过」是两件事。函数名对不上时 helper_call 会在页面里报错、
    // 任务按 unknown 结束，一串 unknown 又会让那条工作流被停发——所以自检就把
    // 「哪些名字还没在真实环境核对过」摆出来，别等六个号跑挂了再回头猜。
    for b in &books.pending {
        println!(
            "[warn] 脚本 {:<24} {} 个函数名待现场核实：{}",
            b.name,
            b.functions.len(),
            b.functions.join("、")
        );
        if let Some(note) = &b.note {
            println!("       备注：{note}");
        }
        println!("       核实后从脚本的 pending 里删掉这些名字，总管才会派它");
    }

    let health = tcp_reachable(&fc.server);
    line("服务器端口可达", health, fc.server.clone());
    ok &= health;

    // 令牌不存在不算失败：首次正常启动会用注册码换一个，自检只看它读得到读不到
    match std::fs::read_to_string(&fc.token_file) {
        Ok(t) if !t.trim().is_empty() => line("节点令牌", true, "已存在".into()),
        // 没有令牌不是错误：首次正常启动会用注册码换一个
        _ => println!(
            "[info] 节点令牌                     {}（首次启动时换取）",
            fc.token_file
        ),
    }

    // 只用到编译器检查，不实际打开浏览器
    let _ = executor;

    println!();
    if ok {
        println!("自检通过。");
        Ok(())
    } else {
        anyhow::bail!("自检未通过，先修上面标 [fail] 的项");
    }
}

#[cfg(test)]
mod example_config {
    use super::*;

    fn example() -> &'static str {
        include_str!("../../../configs/node.example.json")
    }

    /// 仓库里的示例配置必须能被当前版本解析。
    /// 加了一个必填字段却忘了改示例，新人 `cp` 之后第一句就是「配置文件格式不对」，
    /// 而他手上没有任何办法看出是示例过期而不是自己填错。
    #[test]
    fn example_config_still_parses() {
        let fc: FileConfig = serde_json::from_str(example()).expect("示例配置解析失败");

        assert_eq!(fc.node_id, "node-a");
        assert!(
            fc.server.starts_with("http://"),
            "示例服务器地址要是 http 开头"
        );
        assert_eq!(fc.accounts.len(), 3, "示例应当演示「一台机器多个账号」");
        assert_eq!(
            fc.accounts
                .iter()
                .map(|a| a.alias.as_str())
                .collect::<Vec<_>>(),
            ["seq1", "seq2", "seq3"]
        );
        assert!(fc.accounts.iter().all(|a| !a.env_id.is_empty()));
        assert!(!fc.bitbrowser_key_file.is_empty());
        assert!(!fc.extension_dir.is_empty());
    }

    /// 红线：示例配置不许默认允许打开环境。
    /// `cp` 一份示例就等于拿到一份「绝不擅自开环境」的配置，这是刻意的默认值。
    #[test]
    fn example_config_never_allows_opening_environments() {
        let fc: FileConfig = serde_json::from_str(example()).expect("示例配置解析失败");
        assert!(!fc.allow_open, "示例配置不许默认 allowOpen: true");
        assert!(
            !example().contains("allowOpen"),
            "示例里干脆别写 allowOpen——免得有人复制时顺手改成 true 就提交了"
        );
    }

    /// 缺字段按默认值补齐：老配置不该因为加了新字段就起不来
    /// （和状态文件那条同一个道理，只是这里没有「读不出来」这回事）。
    #[test]
    fn minimal_config_falls_back_to_defaults() {
        let fc: FileConfig = serde_json::from_str(
            r#"{"nodeId":"n1","server":"http://127.0.0.1:8421","bitbrowserKeyFile":"./b.key"}"#,
        )
        .expect("最小配置应当能解析");

        assert_eq!(fc.token_file, "./node-token.txt");
        assert_eq!(fc.bitbrowser_url, "http://127.0.0.1:54345");
        assert_eq!(fc.playbook_dir, "./playbooks");
        assert_eq!(fc.spool_dir, "./spool");
        assert_eq!(fc.evidence_dir, "./evidence");
        assert_eq!(fc.log_dir, None);
        assert!(!fc.allow_open);
        assert!(fc.accounts.is_empty());
    }
}
