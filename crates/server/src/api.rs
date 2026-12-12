//! HTTP 与 WebSocket 接口。

use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use cor3_common::{AccountMode, GuardPolicy, NodeMsg, ServerMsg, Task, TaskState};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::panel;
use crate::store::AccountRow;
use crate::AppState;

// ---------------------------------------------------------------------------
// 鉴权
// ---------------------------------------------------------------------------

fn bearer(headers: &HeaderMap) -> &str {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
}

fn admin_ok(st: &AppState, headers: &HeaderMap) -> bool {
    let got = bearer(headers);
    !st.admin_token.is_empty() && got == st.admin_token
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"error":"unauthorized"})),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// 路由
// ---------------------------------------------------------------------------

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(panel_handler))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/node/register", post(register))
        // 只验注册码对不对，不建节点、不建账号。
        //
        // 为什么单独开这个：`cor3-node --check` 需要「注册码是否正确」这个信息，
        // 但不能真的注册——那会在服务器上留下一个节点与若干账号行，
        // 而自检的本意是「不改变任何状态地看一眼」。
        // 实测过的坑：注册码写错时 `--check` 全部 [ok] 退出码 0，
        // 真启动却立刻 `注册被拒绝：403`，每 5 秒重试一次，永远起不来。
        // 用户照着「自检全绿」去部署，会以为问题在别处。
        .route("/api/node/verify-code", post(verify_code))
        .route("/api/node/ws", get(ws_upgrade))
        .route("/api/admin/overview", get(overview))
        .route("/api/admin/log", get(log_tail))
        .route("/api/admin/logs", get(log_list))
        .route("/api/evidence", get(evidence_file))
        .route("/api/admin/accounts", post(upsert_account))
        .route("/api/admin/tasks", post(create_task))
        .route("/api/admin/control", post(control))
        .route("/api/admin/policies", put(set_policy))
        .route("/api/planner/run", post(run_planner))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// 节点注册
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisterReq {
    node_id: String,
    version: String,
    #[serde(default)]
    env_ids: Vec<String>,
    /// 节点自报的账号与环境对应关系。服务器据此建账号行，账号归属仍由服务器决定。
    #[serde(default)]
    accounts: Vec<AccountBrief>,
    register_code: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountBrief {
    alias: String,
    env_id: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RegisterResp {
    token: String,
    policy_version: u32,
}

/// 只验注册码，不产生任何状态。
///
/// 与 `register` 的差别只有一点：**不写节点、不写账号、不发事件**。
/// 服务器没设注册码时一律放行（与 `register` 的判断保持一致），
/// 否则自检会说「错」而真启动却能连上，两处口径分叉。
async fn verify_code(
    State(st): State<Arc<AppState>>,
    Json(req): Json<Value>,
) -> Result<Json<Value>, Response> {
    let code = req
        .get("registerCode")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !st.register_code.is_empty() && code != st.register_code {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"ok": false, "error": "bad register code"})),
        )
            .into_response());
    }
    Ok(Json(json!({"ok": true})))
}

async fn register(
    State(st): State<Arc<AppState>>,
    Json(req): Json<RegisterReq>,
) -> Result<Json<RegisterResp>, Response> {
    if !st.register_code.is_empty() && req.register_code != st.register_code {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error":"bad register code"})),
        )
            .into_response());
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let hash = crate::hash_token(&token);
    let now = chrono::Utc::now().timestamp();
    let node = st
        .store
        .register_node(&req.node_id, &hash, &req.version, req.env_ids.clone(), now);
    st.store.push_event(
        &format!("node:{}", req.node_id),
        "node.registered",
        None,
        None,
        json!({"version": req.version, "envIds": req.env_ids}),
        now,
    );
    // 账号归属以服务器为准：节点只声明它本机能操作哪些环境。
    for a in &req.accounts {
        if st.store.account(&a.alias).is_none() {
            st.store.upsert_account(AccountRow {
                alias: a.alias.clone(),
                node_id: req.node_id.clone(),
                env_id: a.env_id.clone(),
                read_only: false,
                mode: AccountMode::Automation.as_str().to_string(),
                state: "idle".into(),
                last_status: None,
                last_task_at: None,
                no_progress: 0,
            });
        }
    }
    tracing::info!(node = %req.node_id, accounts = req.accounts.len(), "节点注册");
    Ok(Json(RegisterResp {
        token,
        policy_version: node.policy_version,
    }))
}

// ---------------------------------------------------------------------------
// WebSocket
// ---------------------------------------------------------------------------

async fn ws_upgrade(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let token = bearer(&headers).to_string();
    if token.is_empty() {
        return unauthorized();
    }
    let hash = crate::hash_token(&token);
    let node_id = st.store.with(|db| {
        db.nodes
            .values()
            .find(|n| n.token_hash == hash)
            .map(|n| n.node_id.clone())
    });
    let Some(node_id) = node_id else {
        return unauthorized();
    };
    ws.on_upgrade(move |socket| handle_socket(socket, st, node_id))
}

async fn handle_socket(mut socket: WebSocket, st: Arc<AppState>, node_id: String) {
    tracing::info!(node = %node_id, "节点连接");
    let policy = st.store.policy();

    // 连上先把当前策略推给节点
    let hello = ServerMsg::Policy { policy };
    if let Ok(txt) = serde_json::to_string(&hello) {
        let _ = socket.send(Message::Text(txt.into())).await;
    }

    loop {
        let msg = match socket.recv().await {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                tracing::warn!(node = %node_id, error = %e, "连接出错");
                break;
            }
            None => break,
        };

        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };

        let parsed: NodeMsg = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(node = %node_id, error = %e, "无法解析节点消息");
                let err = ServerMsg::Error {
                    message: format!("无法解析消息：{e}"),
                };
                if let Ok(t) = serde_json::to_string(&err) {
                    let _ = socket.send(Message::Text(t.into())).await;
                }
                continue;
            }
        };

        let now = chrono::Utc::now().timestamp();
        match parsed {
            NodeMsg::Hello {
                version,
                policy_version,
                ..
            } => {
                // **Hello 里带着节点版本，必须在这里更新。**
                //
                // 2026-12-09 实测踩到的坑：`register_node` 会写版本，但**节点有
                // token 文件时根本不走注册**（`main.rs`：`token.is_none()` 才注册），
                // 直接 connect。于是 B 机换了新二进制、日志里明明在跑新版
                // （能收到 `policy version=2` 这种新字段），面板却一直显示注册那天的
                // `0.1.0` —— 版本号只写一次，之后永远不刷新。
                //
                // 后果是「换没换干净」根本没法从面板判断。而版本号正是判断这件事
                // 唯一的抓手，它一旦撒谎，后面所有排查都建在假前提上。
                //
                // Hello 本来就在每次连上时发，带 version 字段，只是没人读。
                st.store.touch_node_with_version(&node_id, &version, now);
                tracing::info!(node = %node_id, version = %version, policy_version, "hello");
                if policy_version < st.store.policy().version {
                    let m = ServerMsg::Policy {
                        policy: st.store.policy(),
                    };
                    if let Ok(t) = serde_json::to_string(&m) {
                        let _ = socket.send(Message::Text(t.into())).await;
                    }
                }
            }
            NodeMsg::Beat { snapshots, .. } => {
                st.store.touch_node(&node_id, now);
                for s in snapshots {
                    st.store.push_event(
                        &format!("node:{node_id}"),
                        "node.beat",
                        None,
                        Some(&s.account),
                        json!({
                            "cdpUp": s.cdp_up, "helperLoaded": s.helper_loaded,
                            "alarmCount": s.alarm_count, "url": s.url,
                        }),
                        now,
                    );
                }
            }
            NodeMsg::Claim => {
                let max_actions = st.store.policy().max_actions_per_task;
                let task = st.store.claim_for_node(&node_id, now, max_actions);
                // 冻结状态由服务器下发：节点不认识账号表，自己查不到。
                // 这一步不能省 —— 节点侧 G4 靠它才能真触发。
                let frozen = task
                    .as_ref()
                    .and_then(|t| st.store.account(&t.account))
                    .map(|a| a.read_only)
                    .unwrap_or(false);
                if let Some(t) = &task {
                    tracing::info!(
                        node = %node_id, task = %t.id, account = %t.account,
                        frozen, "下发任务"
                    );
                }
                let reply = ServerMsg::Task { task, frozen };
                if let Ok(t) = serde_json::to_string(&reply) {
                    if socket.send(Message::Text(t.into())).await.is_err() {
                        break;
                    }
                }
            }
            NodeMsg::Progress {
                task_id,
                step,
                note,
                evidence,
            } => {
                st.store.push_event(
                    &format!("node:{node_id}"),
                    "task.progress",
                    Some(&task_id),
                    None,
                    json!({"step": step, "note": note, "evidence": evidence}),
                    now,
                );
            }
            NodeMsg::Receipt {
                task_id,
                state,
                result,
                evidence,
                seq,
            } => {
                let evidence_json: Vec<Value> = evidence
                    .iter()
                    .map(|e| {
                        let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
                        // 截图带内容进来说明是截图，落盘后把 path 换成服务器侧路径
                        if e.kind == "screenshot" {
                            if let Some(b64) = &e.inline {
                                if let Some(path) =
                                    crate::store::save_screenshot(&st.evidence_dir, &task_id, b64)
                                {
                                    v["path"] = json!(path);
                                }
                            }
                            // 只有**截图**的 inline 必须清掉：
                            // 一个账号几十张截图的 base64 就能把状态文件撑到几 MB，
                            // 而它每次改状态都要被序列化一遍。
                            v["inline"] = Value::Null;
                        } else if let Some(text) = &e.inline {
                            // 步骤备注（`step` 这类）是纯文本，必须留下。
                            //
                            // 2026-12-09 修：原来这里对所有 evidence 一律
                            // `inline = Null`，理由是防截图 base64 撑爆状态文件。
                            // 但那条理由只适用于截图 —— 结果把每一步的 note 也一起抹了。
                            //
                            // 后果很实在：`helper_call` 返回什么完全看不到，
                            // 写主线脚本时不知道该给什么参数；排查失败时只能看到
                            // 「某一步出错」，看不到那一步拿到什么。
                            //
                            // 留文本不等于不设上限：这里截到 500 字符，
                            // 既够看清返回值的结构，也不至于把状态文件撑大。
                            let clipped: String = text.chars().take(500).collect();
                            v["inline"] = json!(clipped);
                        } else {
                            v["inline"] = Value::Null;
                        }
                        v
                    })
                    .collect();
                st.store
                    .finish_task(&task_id, state, result, evidence_json, now);
                let ack = ServerMsg::Ack { seq };
                if let Ok(t) = serde_json::to_string(&ack) {
                    let _ = socket.send(Message::Text(t.into())).await;
                }
            }
            NodeMsg::Guard {
                level,
                rule,
                task_id,
                account,
                detail,
            } => {
                st.store.push_event(
                    &format!("node:{node_id}"),
                    "guard",
                    task_id.as_deref(),
                    account.as_deref(),
                    json!({"level": level, "rule": rule, "detail": detail}),
                    now,
                );
                if level == "critical" {
                    st.store.set_paused(true, &format!("{rule}: {detail}"));
                    tracing::error!(node = %node_id, rule, detail, "严重护栏事件，全局暂停");
                    let ctl = ServerMsg::Control {
                        op: "pause".into(),
                        task_id: None,
                    };
                    if let Ok(t) = serde_json::to_string(&ctl) {
                        let _ = socket.send(Message::Text(t.into())).await;
                    }
                }
            }
        }
    }
    tracing::info!(node = %node_id, "节点断开");
}

// ---------------------------------------------------------------------------
// 管理接口
// ---------------------------------------------------------------------------

async fn overview(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    // 顺手把脚本目录读一遍：`judgeable` 要知道哪些脚本展开后会 `observe_status`，
    // 否则 `{"do":"playbook"}` 这类任务一律被算成判不动。十个 JSON 的小目录，
    // 面板几秒一次的开销可以忽略；缓存反而会在脚本库更新后给出过期答案。
    let reads_status = crate::playbooks_reading_status(&st.playbook_dir);
    // 还有「按设计就不带预期」的工作流名单（调度器那几条 `expect: None`）：
    // 不排除它们，「判得动却没带预期」会从上线第一天起天天报 `monitor`。
    let silent = crate::scheduler::workflows_without_expect(&crate::scheduler::default_jobs());
    Json(st.store.overview_with(&reads_status, &silent)).into_response()
}

// ---------------------------------------------------------------------------
// 日志尾巴
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct LogQuery {
    /// `YYYYMMDD`，不给就是今天。
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    lines: Option<usize>,
}

/// 只认 8 位数字的日期。
///
/// 不做「宽松解析」是有意的：日志文件名是拿这个值拼出来的，
/// 允许 `2026-12-03`、`../x`、`20261203\n` 这类东西进来，就等于把文件名交给调用方。
fn parse_compact_date(s: &str) -> Option<chrono::NaiveDate> {
    let s = s.trim();
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    chrono::NaiveDate::parse_from_str(s, "%Y%m%d").ok()
}

/// 当天（或指定某天）服务器日志的最后若干行。
///
/// 以前只能 ssh 上去 `tail -f`，而人发现异常的时候一般已经在面板上了。
/// 这里只认 `server-YYYYMMDD.log` 这一种名字——**文件名是服务器拼的，不是查询参数**，
/// 所以 `../` 一类的东西根本没有入口。
async fn log_tail(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<LogQuery>,
) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    let Some(dir) = st.log_dir.as_ref() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"日志落文件已关闭（COR3_LOG_DIR=off），只能看 stdout"})),
        )
            .into_response();
    };
    let today = chrono::Local::now().date_naive();
    let date = match q.date.as_deref() {
        None => today,
        Some(s) => match parse_compact_date(s) {
            Some(d) => d,
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":"date 只认 YYYYMMDD，例如 20261203"})),
                )
                    .into_response()
            }
        },
    };
    // 面板一次最多读 2000 行：再多也没人在浏览器里翻
    let lines = q.lines.unwrap_or(200).clamp(1, 2000);
    match cor3_log::tail(dir, "server", date, lines) {
        Ok(t) => Json(json!({
            "ok": true,
            "file": t.file,
            "date": date.format("%Y-%m-%d").to_string(),
            "lines": t.lines,
            "count": t.lines.len(),
            "truncated": t.truncated,
        }))
        .into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": format!("{} 还没有日志（{}）", date.format("%Y-%m-%d"), e),
                "file": cor3_log::file_name("server", date),
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": format!("读日志失败：{e}")})),
        )
            .into_response(),
    }
}

/// 日志目录里现成有哪几天。
///
/// 「能看日志」之后的新问题是**不知道有哪几天**：昨天出的那次事，
/// 人得先猜对 `YYYYMMDD` 才能读到，猜错就是一个 404。
/// 这里只列名字与大小，不读内容——它只是个目录清单，不是第二条读日志的路。
async fn log_list(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    let Some(dir) = st.log_dir.as_ref() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"日志落文件已关闭（COR3_LOG_DIR=off），只能看 stdout"})),
        )
            .into_response();
    };
    let today = chrono::Local::now().date_naive();
    let files: Vec<Value> = cor3_log::list(dir, "server")
        .into_iter()
        .map(|f| {
            json!({
                "date": f.date.format("%Y-%m-%d").to_string(),
                // 面板拿这个值原样填给 /api/admin/log?date=
                "compact": f.date.format("%Y%m%d").to_string(),
                "name": f.name,
                "bytes": f.bytes,
                "today": f.date == today,
            })
        })
        .collect();
    Json(json!({
        "ok": true,
        "today": today.format("%Y%m%d").to_string(),
        "count": files.len(),
        "files": files,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountReq {
    alias: String,
    node_id: String,
    env_id: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    frozen: Option<bool>,
}

async fn upsert_account(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<AccountReq>,
) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    let mode = req
        .mode
        .unwrap_or_else(|| AccountMode::Automation.as_str().to_string());
    st.store.upsert_account(AccountRow {
        alias: req.alias.clone(),
        node_id: req.node_id.clone(),
        env_id: req.env_id.clone(),
        read_only: req.frozen.unwrap_or(false),
        mode,
        state: "idle".into(),
        last_status: None,
        last_task_at: None,
        no_progress: 0,
    });
    st.store.push_event(
        "admin",
        "account.upsert",
        None,
        Some(&req.alias),
        json!({"nodeId": req.node_id, "envId": req.env_id}),
        chrono::Utc::now().timestamp(),
    );
    Json(json!({"ok": true})).into_response()
}

async fn create_task(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(task): Json<Task>,
) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    let policy = st.store.policy();
    let frozen = st
        .store
        .account(&task.account)
        .map(|a| a.read_only)
        .unwrap_or(false);
    if let Err(e) = cor3_common::validate_task(&task, &policy, frozen) {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response();
    }
    let row = st.store.enqueue(task, chrono::Utc::now().timestamp());
    Json(json!({"ok": true, "id": row.task.id, "state": row.state})).into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ControlReq {
    op: String,
    #[serde(default)]
    task_id: Option<String>,
    /// `op = "unblock"` 时要解封的账号别名。
    #[serde(default)]
    alias: Option<String>,
    #[serde(default)]
    reason: String,
}

async fn control(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<ControlReq>,
) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    match req.op.as_str() {
        "pause" => st.store.set_paused(true, &req.reason),
        "resume" => st.store.set_paused(false, &req.reason),
        // 立刻跑一轮总管。
        //
        // 为什么需要（2026-12-11）：总管默认每 180 秒一轮。
        // 改完提示词/加完记忆之后想立刻验证，只能干等三分钟 ——
        // 排查节奏被这个间隔拖死，一轮改一句要等一轮。
        //
        // 这个 op 只触发一次 `planner::run_once`，不改变任何长期状态：
        // 额度照算（note_planner_call 在 run_once 里），
        // 跳过条件（pause / 额度用完）也照常生效。
        "plan_now" => {
            let out = crate::planner::run_once(&st).await;
            return Json(match out {
                Ok(v) => json!({"ok": true, "planner": v}),
                // 失败也要把原因原样返回 —— 面板看不到的时候，
                // 这条 HTTP 响应是唯一能拿到错误的地方。
                Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
            })
            .into_response();
        }
        "revoke" => {
            if let Some(id) = &req.task_id {
                st.store.set_task_state(id, "blocked");
                st.store.push_event(
                    "admin",
                    "task.revoked",
                    Some(id),
                    None,
                    json!({"reason": req.reason}),
                    chrono::Utc::now().timestamp(),
                );
            }
        }
        // 人工解封 blocked 账号。这是该状态唯一的出口 ——
        // `claim_for_node` 会跳过 blocked，而账号回 idle 又只能靠任务跑完，
        // 不从这里开一条路就是死锁。理由必须留痕：这是一次人工干预，
        // 事后要能对上「谁在什么时候放的、为什么」。
        "unblock" => {
            let Some(alias) = req.alias.as_deref() else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error": "unblock 需要 alias"})),
                )
                    .into_response();
            };
            if !st.store.unblock_account(alias) {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({"error": format!("没有这个账号：{alias}")})),
                )
                    .into_response();
            }
            st.store.push_event(
                "admin",
                "account.unblocked",
                None,
                Some(alias),
                json!({"reason": req.reason}),
                chrono::Utc::now().timestamp(),
            );
        }
        // **人工作废排队任务。**
        //
        // ## 为什么需要它（2026-12-13 实测）
        //
        // 调度器派出的固定工作流（keep-alive / monitor / mainline-status）
        // 一旦进了队列，只能等 `STALE_QUEUE_SECS`（1800 秒）自然过期。
        //
        // 而它们的 slot id 是按 `now / every_secs` 算的：
        // 换个时间点就会再派一条新的。于是「关掉调度器」并不能立刻
        // 让队列安静下来 —— 残留的几条会占住节点槽位半小时。
        //
        // 实测现场：关掉调度器后队列里还有 5 条，手动派的诊断任务
        // 全部被 `cancel_queued` 之外的路径挤掉（`claim_for_node`
        // 同一账号只能跑一个，前一条占着就不领新的）。
        //
        // 结果是我往队列里塞一条诊断、它就等前一条跑完、
        // 前一条跑完又派了新的 —— 一直测不出来。
        //
        // 有了这个 op 就能把队列清干净再测。
        //
        // `alias` 可选：给就只清该账号的，不给就清全部 queued。
        "cancel" => {
            let n = st.store.cancel_queued_now(req.alias.as_deref());
            st.store.push_event(
                "admin",
                "task.cancelled_by_hand",
                None,
                req.alias.as_deref(),
                json!({"count": n, "reason": req.reason}),
                chrono::Utc::now().timestamp(),
            );
            return Json(json!({"ok": true, "cancelled": n})).into_response();
        }
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": format!("未知操作 {other}")})),
            )
                .into_response()
        }
    }
    Json(json!({"ok": true, "paused": st.store.paused()})).into_response()
}

async fn set_policy(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(mut policy): Json<GuardPolicy>,
) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    policy.version = st.store.policy().version + 1;
    st.store.set_policy(policy.clone());
    st.store.push_event(
        "admin",
        "policy.updated",
        None,
        None,
        serde_json::to_value(&policy).unwrap_or(Value::Null),
        chrono::Utc::now().timestamp(),
    );
    Json(json!({"ok": true, "version": policy.version})).into_response()
}

async fn run_planner(State(st): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !admin_ok(&st, &headers) {
        return unauthorized();
    }
    match crate::planner::run_once(&st).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => Json(json!({"ok": false, "error": e.to_string()})).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct EvidenceQuery {
    path: String,
    token: String,
}

/// 读证据文件。浏览器 <img> 带不了 Authorization 头，所以用查询参数传令牌。
async fn evidence_file(
    State(st): State<Arc<AppState>>,
    Query(q): Query<EvidenceQuery>,
) -> Response {
    if st.admin_token.is_empty() || q.token != st.admin_token {
        return unauthorized();
    }
    let root = st
        .evidence_dir
        .canonicalize()
        .unwrap_or_else(|_| st.evidence_dir.clone());
    let target = std::path::PathBuf::from(&q.path);
    let target = target.canonicalize().unwrap_or(target);
    if !target.starts_with(&root) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"path outside evidence dir"})),
        )
            .into_response();
    }
    match tokio::fs::read(&target).await {
        Ok(bytes) => {
            let mime = if target.extension().and_then(|s| s.to_str()) == Some("png") {
                "image/png"
            } else {
                "application/octet-stream"
            };
            ([(axum::http::header::CONTENT_TYPE, mime)], bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, Json(json!({"error":"not found"}))).into_response(),
    }
}

async fn panel_handler() -> Html<String> {
    Html(panel::PAGE.to_string())
}

// 让编译器知道 TaskState 被用于解析回执
#[allow(dead_code)]
fn _assert_state(_: TaskState) {}

#[cfg(test)]
mod tests {
    use super::parse_compact_date;

    /// 日期是日志文件名的一部分，所以只认「8 位数字」这一种写法。
    /// 宽松解析（`2026-12-03`、`../`）等于把文件名交给查询参数。
    #[test]
    fn compact_date_accepts_only_eight_digits() {
        assert_eq!(
            parse_compact_date("20261203").map(|d| d.to_string()),
            Some("2026-12-03".to_string())
        );
        assert_eq!(
            parse_compact_date(" 20261203 ").map(|d| d.to_string()),
            Some("2026-12-03".to_string()),
            "两边空格不算错，手抄的时候容易带"
        );
        for bad in [
            "2026-12-03",
            "2026123",
            "202612033",
            "2026120a",
            "20261332",
            "../etc/passwd",
            "../../server-20261203",
            "server-20261203.log",
            "",
        ] {
            assert!(parse_compact_date(bad).is_none(), "{bad:?} 不该被接受");
        }
    }
}
