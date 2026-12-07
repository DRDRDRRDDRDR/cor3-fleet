//! 与服务器的连接：注册、心跳、领任务、交回执。
//!
//! 心跳由独立任务发送，所以一个长任务不会让服务器误判节点离线。

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use cor3_common::{Evidence, GuardPolicy, NodeMsg, ServerMsg, Snapshot, Task, TaskState};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

use crate::executor::Executor;
use crate::guard::Guard;
use crate::spool::Spool;

#[derive(Clone)]
pub struct AccountEnv {
    pub alias: String,
    pub env_id: String,
}

#[derive(Clone)]
pub struct NodeConfig {
    pub node_id: String,
    pub server: String,
    pub version: String,
    pub accounts: Vec<AccountEnv>,
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 注册，拿到节点令牌。
pub async fn register(
    http: &reqwest::Client,
    cfg: &NodeConfig,
    register_code: &str,
) -> Result<String> {
    let url = format!("{}/api/node/register", cfg.server.trim_end_matches('/'));
    let env_ids: Vec<String> = cfg.accounts.iter().map(|a| a.env_id.clone()).collect();
    let accounts: Vec<serde_json::Value> = cfg
        .accounts
        .iter()
        .map(|a| serde_json::json!({"alias": a.alias, "envId": a.env_id}))
        .collect();
    let resp = http
        .post(&url)
        .json(&serde_json::json!({
            "nodeId": cfg.node_id,
            "version": cfg.version,
            "envIds": env_ids,
            "accounts": accounts,
            "registerCode": register_code,
        }))
        .send()
        .await
        .context("注册请求失败")?;
    if !resp.status().is_success() {
        return Err(anyhow!("注册被拒绝：{}", resp.status()));
    }
    let v: serde_json::Value = resp.json().await?;
    v.get("token")
        .and_then(|t| t.as_str())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("注册响应里没有 token"))
}

fn ws_url(server: &str) -> String {
    let base = server.trim_end_matches('/');
    if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}/api/node/ws")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}/api/node/ws")
    } else {
        format!("ws://{base}/api/node/ws")
    }
}

pub async fn connect(server: &str, token: &str) -> Result<Ws> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = ws_url(server).into_client_request()?;
    req.headers_mut().insert(
        "Authorization",
        format!("Bearer {token}").parse().context("令牌格式不对")?,
    );
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .context("连不上服务器")?;
    Ok(ws)
}

pub async fn run(
    ws: Ws,
    cfg: NodeConfig,
    executor: Arc<Executor>,
    policy: GuardPolicy,
    spool: Arc<Spool>,
) -> Result<()> {
    let (sink, mut stream) = ws.split();
    let sink = Arc::new(Mutex::new(sink));

    // 心跳
    {
        let sink = sink.clone();
        let cfg = cfg.clone();
        let executor = executor.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(20));
            loop {
                tick.tick().await;
                let mut snaps: Vec<Snapshot> = Vec::new();
                for a in &cfg.accounts {
                    snaps.push(executor.snapshot(&a.alias, &a.env_id).await);
                }
                let msg = NodeMsg::Beat {
                    at: chrono::Utc::now().timestamp(),
                    snapshots: snaps,
                };
                if let Ok(txt) = serde_json::to_string(&msg) {
                    let mut s = sink.lock().await;
                    if s.send(Message::Text(txt)).await.is_err() {
                        break;
                    }
                }
            }
        });
    }

    // 启动时只探测环境是否已在运行，绝不主动打开。
    // 重新打开会让浏览器重载页面，有丢登录授权的风险。
    for a in &cfg.accounts {
        match executor.ensure_env(&a.env_id).await {
            Ok(()) => {
                tracing::info!(account = %a.alias, env = %a.env_id, "环境已在运行，复用现有登录态")
            }
            Err(e) => tracing::warn!(account = %a.alias, env = %a.env_id, error = %e, "环境不可用"),
        }
    }

    // 扩展开关维持：每 30 分钟写一次并回读确认
    {
        let executor = executor.clone();
        let cfg = cfg.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1800));
            loop {
                tick.tick().await;
                for a in &cfg.accounts {
                    match executor.maintain_extension(&a.env_id).await {
                        Ok(s) => tracing::info!(
                            account = %a.alias,
                            alarms = s.alarms,
                            enabled = s.enabled,
                            "扩展开关已维持"
                        ),
                        Err(e) => {
                            tracing::warn!(account = %a.alias, error = %e, "扩展开关维持失败")
                        }
                    }
                }
            }
        });
    }

    // 重连后先补发所有没有确认的回执
    for (seq, body) in spool.pending() {
        tracing::info!(seq, "补发未确认的回执");
        let mut s = sink.lock().await;
        if s.send(Message::Text(body)).await.is_err() {
            return Ok(());
        }
    }

    let mut guard = Guard::new(policy);
    // 触发严重护栏事件后停在这里，不再领任务，等人工处理
    let mut halted = false;
    let started = std::time::Instant::now();

    loop {
        // 空闲时每 5 秒要一次任务
        let incoming = tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
        match incoming {
            Err(_) => {
                // 超时：空闲则要任务。
                // 这里不需要「正在跑任务」的标志：任务是在本循环里 inline await 的，
                // 跑到任务时根本回不到这个判断点，能走到这里就一定是空闲。
                if !halted && started.elapsed() > Duration::from_secs(3) {
                    let msg = NodeMsg::Claim;
                    if let Ok(txt) = serde_json::to_string(&msg) {
                        let mut s = sink.lock().await;
                        if s.send(Message::Text(txt)).await.is_err() {
                            break;
                        }
                    }
                }
                continue;
            }
            Ok(None) => break,
            Ok(Some(Err(e))) => return Err(anyhow!("连接出错：{e}")),
            Ok(Some(Ok(Message::Close(_)))) => break,
            Ok(Some(Ok(Message::Text(txt)))) => {
                let parsed: ServerMsg = match serde_json::from_str(&txt) {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::warn!(error = %e, "无法解析服务器消息");
                        continue;
                    }
                };
                match parsed {
                    ServerMsg::Policy { policy } => {
                        tracing::info!(version = policy.version, "收到新的护栏策略");
                        guard.set_policy(policy);
                    }
                    ServerMsg::Control { op, .. } => {
                        tracing::warn!(op = %op, "收到控制指令");
                        match op.as_str() {
                            "pause" => {
                                halted = true;
                            }
                            "resume" => halted = false,
                            _ => {}
                        }
                    }
                    ServerMsg::Ack { seq } => {
                        tracing::debug!(seq, "回执已确认");
                        spool.ack(seq);
                    }
                    ServerMsg::Error { message } => {
                        tracing::warn!(%message, "服务器返回错误");
                    }
                    ServerMsg::Task { task: None, .. } => {}
                    ServerMsg::Task {
                        task: Some(task),
                        frozen,
                    } => {
                        // frozen 必须一路传到 guard：节点不认识账号表，
                        // 只靠服务器告诉我们这个号此刻能不能写。
                        let halt =
                            handle_task(&task, frozen, &cfg, &executor, &mut guard, &sink, &spool)
                                .await;
                        if halt {
                            halted = true;
                            tracing::error!("本节点已停止领取任务，等待人工处理");
                        }
                    }
                }
            }
            Ok(Some(Ok(_))) => {}
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_task(
    task: &Task,
    frozen: bool,
    cfg: &NodeConfig,
    executor: &Arc<Executor>,
    guard: &mut Guard,
    sink: &Arc<Mutex<futures_util::stream::SplitSink<Ws, Message>>>,
    spool: &Arc<Spool>,
) -> bool {
    let Some(acc) = cfg.accounts.iter().find(|a| a.alias == task.account) else {
        send_receipt(
            sink,
            task,
            TaskState::Failed,
            serde_json::json!({"error": "本机没有这个账号"}),
            vec![],
            chrono::Utc::now().timestamp_millis(),
            spool,
        )
        .await;
        return false;
    };

    tracing::info!(task = %task.id, account = %task.account, "开始执行任务");
    let outcome = executor
        .run_task(task, frozen, &acc.alias, &acc.env_id, guard)
        .await;

    if let Some(hit) = &outcome.guard_hit {
        let msg = NodeMsg::Guard {
            level: if hit.is_critical() {
                "critical"
            } else {
                "warn"
            }
            .into(),
            rule: hit.rule.into(),
            task_id: Some(task.id.clone()),
            account: Some(task.account.clone()),
            detail: hit.detail.clone(),
        };
        if let Ok(txt) = serde_json::to_string(&msg) {
            let mut s = sink.lock().await;
            let _ = s.send(Message::Text(txt)).await;
        }
        if hit.is_critical() {
            tracing::error!(rule = hit.rule, detail = %hit.detail, "严重护栏事件，节点停止领取任务");
        }
    }

    let seq = chrono::Utc::now().timestamp_millis();
    let halt = outcome
        .guard_hit
        .as_ref()
        .map(|h| h.is_critical())
        .unwrap_or(false);
    send_receipt(
        sink,
        task,
        outcome.state,
        outcome.result,
        outcome.evidence,
        seq,
        spool,
    )
    .await;
    halt
}

async fn send_receipt(
    sink: &Arc<Mutex<futures_util::stream::SplitSink<Ws, Message>>>,
    task: &Task,
    state: TaskState,
    result: serde_json::Value,
    evidence: Vec<Evidence>,
    seq: i64,
    spool: &Arc<Spool>,
) {
    let msg = NodeMsg::Receipt {
        task_id: task.id.clone(),
        state,
        result,
        evidence,
        seq,
    };
    if let Ok(txt) = serde_json::to_string(&msg) {
        if let Err(e) = spool.save(seq, &txt) {
            tracing::warn!(error = %e, "回执落盘失败，仍会尝试发送");
        }
        let mut s = sink.lock().await;
        let _ = s.send(Message::Text(txt)).await;
    }
    tracing::info!(task = %task.id, state = state.as_str(), "已交回执");
}
