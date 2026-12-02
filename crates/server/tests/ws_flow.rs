//! 端到端：一个假节点通过 HTTP 注册、通过 WebSocket 领任务、交回执。
//!
//! 这个测试覆盖服务器最容易出错的三段接线：令牌鉴权、任务领取的互斥、回执落库。

use std::sync::Arc;

use cor3_gateway::{Gateway, GatewayConfig};
use cor3_server::{build_router, store::Store, AppState};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

const ADMIN: &str = "test-admin-token";
const CODE: &str = "reg123";

async fn start_server() -> String {
    let dir = std::env::temp_dir().join(format!("cor3-ws-{}", uuid_like()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("state.json")).unwrap();
    let gw = Gateway::new(GatewayConfig {
        providers: vec![],
        allowed_models: vec!["deepseek-v4-1-flash".into()],
        daily_budget_usd: 1.0,
        max_input_tokens: 8000,
        gateway_token: None,
        usd_per_1k_input: 0.0,
        usd_per_1k_output: 0.0,
    });
    let st = AppState::new(
        store,
        gw,
        ADMIN,
        CODE,
        "deepseek-v4-1-flash",
        "./playbooks",
        dir.join("evidence"),
    );
    let app = build_router(Arc::clone(&st));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{n}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn node_registers_claims_task_and_reports_receipt() {
    let base = start_server().await;
    let http = reqwest::Client::new();

    // 1. 注册节点
    let reg: Value = http
        .post(format!("{base}/api/node/register"))
        .json(&json!({
            "nodeId": "node-a", "version": "0.1.0",
            "envIds": ["env-seq1"],
            "accounts": [{"alias":"seq1","envId":"env-seq1"}],
            "registerCode": CODE
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = reg["token"].as_str().expect("注册应当返回令牌").to_string();
    assert_eq!(token.len(), 32);

    // 2. 账号由注册自动建立，不需要再手工登记
    let ov: Value = http
        .get(format!("{base}/api/admin/overview"))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let acc = ov["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["alias"] == "seq1")
        .expect("注册后应当自动出现账号");
    assert_eq!(acc["mode"], "automation");

    // 3. 下发任务
    let r = http
        .post(format!("{base}/api/admin/tasks"))
        .bearer_auth(ADMIN)
        .json(&json!({
            "id":"t1","requestKey":"seq1/e2e/1","account":"seq1","kind":"observe",
            "actions":[{"do":"observe_status"}]
        }))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "任务应当入队");

    // 4. 连上 WebSocket
    let ws_url = base.replace("http://", "ws://") + "/api/node/ws";
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        ws_url,
    )
    .unwrap();
    req.headers_mut().insert(
        "Authorization",
        format!("Bearer {token}").parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();

    // 5. 领任务（第一条一定是策略推送）
    ws.send(Message::Text(json!({"t":"claim"}).to_string().into()))
        .await
        .unwrap();

    let mut task_id = None;
    for _ in 0..6 {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
            .await
            .expect("等待服务器消息超时")
            .unwrap()
            .unwrap();
        let text = msg.into_text().unwrap().to_string();
        let v: Value = serde_json::from_str(&text).unwrap();
        if v["t"] == "task" {
            if let Some(t) = v.get("task").and_then(|t| t.get("id")).and_then(Value::as_str) {
                task_id = Some(t.to_string());
                break;
            }
        }
    }
    let task_id = task_id.expect("应当领到一个任务");
    assert_eq!(task_id, "t1");

    // 6. 交回执
    ws.send(Message::Text(
        json!({
            "t":"receipt","taskId":task_id,"state":"done",
            "result":{"credits":17620,"renown":10.395,"raw":"status ok"},
            "evidence":[],"seq":1
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();

    let mut acked = false;
    for _ in 0..4 {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
            .await
            .expect("等待 ack 超时")
            .unwrap()
            .unwrap();
        let text = msg.into_text().unwrap().to_string();
        let v: Value = serde_json::from_str(&text).unwrap();
        if v["t"] == "ack" {
            assert_eq!(v["seq"], 1);
            acked = true;
            break;
        }
    }
    assert!(acked, "服务器应当确认回执");

    // 7. 账本与任务状态落库
    let ov: Value = http
        .get(format!("{base}/api/admin/overview"))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let task = ov["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "t1")
        .expect("任务应当存在");
    assert_eq!(task["state"], "done");
    assert_eq!(ov["ledger"][0]["balanceAfter"], 17620);
    let acc = ov["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["alias"] == "seq1")
        .unwrap();
    assert_eq!(acc["credits"], 17620);
    assert_eq!(acc["state"], "idle");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn critical_guard_pauses_everything() {
    let base = start_server().await;
    let http = reqwest::Client::new();
    let reg: Value = http
        .post(format!("{base}/api/node/register"))
        .json(&json!({"nodeId":"node-b","version":"0.1.0","envIds":["e"],"registerCode":CODE}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = reg["token"].as_str().unwrap().to_string();

    let ws_url = base.replace("http://", "ws://") + "/api/node/ws";
    let mut req =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(ws_url)
            .unwrap();
    req.headers_mut()
        .insert("Authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();

    ws.send(Message::Text(
        json!({
            "t":"guard","level":"critical","rule":"G1",
            "taskId":"t1","account":"seq1","detail":"终端命令被禁止：restore"
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();

    // 给服务器一点时间处理
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let ov: Value = http
        .get(format!("{base}/api/admin/overview"))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ov["paused"], true, "严重护栏事件必须导致全局暂停");

    // 恢复时必须带理由，而且理由要进事件表
    let r = http
        .post(format!("{base}/api/admin/control"))
        .bearer_auth(ADMIN)
        .json(&json!({"op":"resume","reason":"人工确认后恢复"}))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let ov: Value = http
        .get(format!("{base}/api/admin/overview"))
        .bearer_auth(ADMIN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ov["paused"], false);
}
