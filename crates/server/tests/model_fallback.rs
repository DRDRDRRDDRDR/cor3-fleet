//! 模型降级链的端到端守卫：主模型 502 时真的能换到备用模型跑完。
//!
//! ## 这条守的是哪次故障（2026-12-13）
//!
//! `aggregate/deepseek-v4-1-flash` 的上游 trae 被限流，网关一路 502：
//!
//! ```text
//! 网关返回 502 Bad Gateway：aggregate: trae（deepseek-v4.1-flash）上游失败：
//! trae: We're sorry, your requests have exceeded the rate limit. (code=4011)
//! ```
//!
//! 总管连败 **96 次**，整个 6 小时观测窗口里一次都没成功。
//! 固定工作流照跑，但没有新任务 —— 面板上只有「总管」那一格在报连败。
//!
//! 等限流过去不是代码能做的事；换个便宜的模型继续跑是。
//!
//! ## 为什么要有集成测试
//!
//! 判定逻辑（`is_upstream_unavailable` / `is_truncated`）在 `llm.rs` 里单测了，
//! 但**「换了没有、换完能不能跑、额度记了没有」只有真跑一遍才知道**。
//! 判定全对、接线错一处，降级链照样是死的，而那种错在单元测试里看不见。
//!
//! ## 假网关怎么搭
//!
//! 一个 axum 服务，按「模型名 → 剧本」决定回什么：
//!
//! | 模型 | 回什么 |
//! |---|---|
//! | 主模型 | 502 + 限流原文 |
//! | 备用模型 | 200 + 合法正文 |
//!
//! 每个请求都记下来（模型名、`max_tokens`），测试结束时断言
//! 「试了谁、按什么顺序、用了多大的预算」。
//!
//! ## 这组测试守什么
//!
//! 1. 主模型 502 → 换到备用模型，拿到正文，**并且返回的是备用模型名**
//! 2. 换模型前失败的那个进了冷却，下一轮直接跳过它
//! 3. 截断**不换模型**，只翻倍 `max_tokens`
//! 4. 认不出原因的失败**不换模型**，原样失败
//! 5. 每一次真发出去的请求都记了额度（备用链不是绕过额度闸的后门）
//! 6. 整条链都不可用时报错要说清「试过谁、谁在冷却」

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use cor3_server::llm::LlmClient;
use cor3_server::planner::complete_with_fallback;
use cor3_server::store::Store;
use cor3_server::AppState;
use serde_json::{json, Value};

/// 一个模型被问到时该回什么。
#[derive(Clone, Debug)]
enum Script {
    /// 200 + 这段正文。
    Ok(String),
    /// 502 + 这段上游错误文本。
    UpstreamDown(String),
    /// 200，但 `finish_reason=length` 且 `content` 是 null —— 截断。
    Truncated,
    /// 200，但正文是空的 `choices` —— 认不出原因的失败，不该换模型。
    EmptyChoices,
}

#[derive(Clone)]
struct Fake {
    /// 模型名 → 剧本。表里没有的模型一律回 502「没有任何可用候选」。
    scripts: Arc<Mutex<Vec<(String, Script)>>>,
    /// 每个请求的 `(模型名, max_tokens)`，按到达顺序。
    seen: Arc<Mutex<Vec<(String, u64)>>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            scripts: Arc::new(Mutex::new(Vec::new())),
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn on(&self, model: &str, s: Script) -> &Self {
        self.scripts.lock().unwrap().push((model.to_string(), s));
        self
    }

    fn seen(&self) -> Vec<(String, u64)> {
        self.seen.lock().unwrap().clone()
    }

    fn models_seen(&self) -> Vec<String> {
        self.seen().into_iter().map(|(m, _)| m).collect()
    }
}

async fn completions(State(fake): State<Fake>, Json(body): Json<Value>) -> impl IntoResponse {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_string();
    let max_tokens = body.get("max_tokens").and_then(Value::as_u64).unwrap_or(0);
    fake.seen.lock().unwrap().push((model.clone(), max_tokens));

    let script = fake
        .scripts
        .lock()
        .unwrap()
        .iter()
        .find(|(m, _)| *m == model)
        .map(|(_, s)| s.clone());

    match script {
        Some(Script::Ok(text)) => (
            axum::http::StatusCode::OK,
            Json(json!({
                "choices": [{"message": {"content": text}, "finish_reason": "stop"}]
            })),
        )
            .into_response(),
        Some(Script::UpstreamDown(msg)) => (
            axum::http::StatusCode::BAD_GATEWAY,
            Json(json!({"error": {"message": msg}})),
        )
            .into_response(),
        Some(Script::Truncated) => (
            axum::http::StatusCode::OK,
            Json(json!({
                "choices": [{
                    "message": {"content": null, "reasoning_content": "thinking..."},
                    "finish_reason": "length"
                }]
            })),
        )
            .into_response(),
        Some(Script::EmptyChoices) => (
            axum::http::StatusCode::OK,
            Json(json!({"choices": []})),
        )
            .into_response(),
        // 表里没有：当作聚合路由里「没参与轮换」的那种 502
        None => (
            axum::http::StatusCode::BAD_GATEWAY,
            Json(json!({"error": {"message":
                "aggregate: 「{model}」当前没有任何可用候选（渠道被关闭、模型被关、所有渠道都无可用账号）"
            }})),
        )
            .into_response(),
    }
}

struct Rig {
    st: Arc<AppState>,
    fake: Fake,
}

async fn rig(primary: &str, fallbacks: Vec<String>, fake: Fake) -> Rig {
    let app = Router::new()
        .route("/v1/chat/completions", post(completions))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("cor3-fallback-{}", addr.port()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("state.json")).unwrap();
    let llm = LlmClient::new(format!("http://{addr}/v1"), None);
    let st = AppState::new(
        store,
        llm,
        "admin",
        "code",
        primary,
        fallbacks,
        dir.join("playbooks"),
        dir.join("evidence"),
        None,
    );
    Rig { st, fake }
}

fn base() -> Value {
    json!({
        "model": "占位",
        "temperature": 0.2,
        "max_tokens": 12288,
        "messages": [{"role": "user", "content": "推主线"}]
    })
}

/// 2026-12-13 让总管连败 96 次的那条错误原文。
const RATE_LIMITED: &str = "aggregate: trae（deepseek-v4.1-flash）上游失败：trae: We're sorry, your requests have exceeded the rate limit. Please wait and try again later. (code=4011) code=QUOTA_EXCEEDED";

/// 主模型 502 → 换到备用模型跑完，并且**说的是备用模型名**。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn primary_502_switches_to_the_fallback_and_says_so() {
    let fake = Fake::new();
    fake.on("primary", Script::UpstreamDown(RATE_LIMITED.to_string()))
        .on("backup-a", Script::Ok("{\"decisions\":[]}".to_string()));
    let rig = rig("primary", vec!["backup-a".into()], fake).await;

    let (content, model, _) = complete_with_fallback(&rig.st, base(), 12288)
        .await
        .expect("备用模型可用时必须跑完");

    assert_eq!(content, "{\"decisions\":[]}");
    assert_eq!(
        model, "backup-a",
        "返回的模型名必须是真正跑成的那一个。\n\
         返回主模型名的话，面板会说「总管正常」而实际跑的是备用 —— 那是假成功。"
    );
    assert_eq!(
        rig.fake.models_seen(),
        vec!["primary".to_string(), "backup-a".to_string()],
        "必须先试主模型、失败后才换备用"
    );
}

/// 失败的那个进冷却，下一轮**直接跳过**它。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_model_is_skipped_while_it_cools_down() {
    let fake = Fake::new();
    fake.on("primary", Script::UpstreamDown(RATE_LIMITED.to_string()))
        .on("backup-a", Script::Ok("ok".to_string()));
    let rig = rig("primary", vec!["backup-a".into()], fake).await;

    complete_with_fallback(&rig.st, base(), 12288)
        .await
        .unwrap();
    let first = rig.fake.seen().len();
    assert_eq!(first, 2, "第一轮试两个：主 + 备一");

    complete_with_fallback(&rig.st, base(), 12288)
        .await
        .unwrap();
    let second = rig.fake.models_seen();
    assert_eq!(
        second[first..],
        vec!["backup-a".to_string()],
        "第二轮不该再撞主模型。\n\
         限流是几分钟的窗口，冷却期内再试只会白等一个 timeout(180) —— \
         2026-12-13 实测那一侧限流持续了整整 6 小时，96 次失败一次没成。"
    );
}

/// 截断**不换模型**，只翻倍 `max_tokens`。
///
/// 认错这一条的后果：把「提示词太长」当成「模型不可用」，
/// 换到一个同样截断的模型上，白白多烧一次额度。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn truncation_doubles_the_budget_instead_of_switching_models() {
    let fake = Fake::new();
    fake.on("primary", Script::Truncated)
        .on("backup-a", Script::Ok("不该走到这里".to_string()));
    let rig = rig("primary", vec!["backup-a".into()], fake).await;

    let err = complete_with_fallback(&rig.st, base(), 12288)
        .await
        .expect_err("三次都被截断必须失败");

    assert!(
        err.to_string().contains("截断") || format!("{err:#}").contains("截断"),
        "报错要说清是截断：{err:#}"
    );
    let seen = rig.fake.models_seen();
    assert!(
        !seen.iter().any(|m| m == "backup-a"),
        "截断时绝不能换模型 —— 换模型解决不了「提示词太长」。实际请求：{seen:?}"
    );
    let budgets: Vec<u64> = rig.fake.seen().into_iter().map(|(_, b)| b).collect();
    assert_eq!(
        budgets,
        vec![12288, 24576, 49152],
        "预算必须逐次翻倍，重试才有意义"
    );
}

/// 认不出原因的失败**不换模型**，原样失败。
///
/// 乱换模型会把「真正的 bug」伪装成「模型不可用」——
/// 比如响应体被代理截断成两个字节，换十个模型也还是那两个字节。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unrecognized_failure_does_not_switch_models() {
    let fake = Fake::new();
    fake.on("primary", Script::EmptyChoices)
        .on("backup-a", Script::Ok("不该走到这里".to_string()));
    let rig = rig("primary", vec!["backup-a".into()], fake).await;

    let err = complete_with_fallback(&rig.st, base(), 12288)
        .await
        .expect_err("取不到 content 必须失败");

    assert!(
        format!("{err:#}").contains("choices"),
        "必须把响应形状说出来：{err:#}"
    );
    assert_eq!(
        rig.fake.models_seen(),
        vec!["primary".to_string()],
        "判不准就不许换模型 —— 只试一次就失败"
    );
}

/// 整条链都不可用时报错要说清「试过谁、谁在冷却」。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exhausted_chain_names_every_model_it_tried() {
    let fake = Fake::new();
    fake.on("primary", Script::UpstreamDown(RATE_LIMITED.to_string()))
        .on("backup-a", Script::UpstreamDown("限流".to_string()));
    let rig = rig("primary", vec!["backup-a".into()], fake).await;

    let err = complete_with_fallback(&rig.st, base(), 12288)
        .await
        .expect_err("全不可用必须失败");
    let full = format!("{err:#}");

    for needle in ["primary", "backup-a", "全部不可用"] {
        assert!(
            full.contains(needle),
            "报错必须点名「{needle}」，否则排查只能猜：\n{full}"
        );
    }

    // 第二轮：两个都在冷却，一个都不该再试
    let before = rig.fake.seen().len();
    let err2 = complete_with_fallback(&rig.st, base(), 12288)
        .await
        .expect_err("全在冷却也必须失败");
    assert_eq!(
        rig.fake.seen().len(),
        before,
        "冷却期内一个请求都不该发 —— 发了就是白等 timeout：{err2:#}"
    );
    assert!(
        format!("{err2:#}").contains("冷却"),
        "全在冷却时要说清是冷却，不是「模型坏了」：{err2:#}"
    );
}

/// 每一次真发出去的请求都记了额度。
///
/// 备用链不能成为绕过每日额度闸的后门：换模型也是调用。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_real_request_is_billed() {
    let fake = Fake::new();
    fake.on("primary", Script::UpstreamDown(RATE_LIMITED.to_string()))
        .on("backup-a", Script::Ok("ok".to_string()));
    let rig = rig("primary", vec!["backup-a".into()], fake).await;

    let before = rig.st.store.planner_budget().1;
    complete_with_fallback(&rig.st, base(), 12288)
        .await
        .unwrap();
    let after = rig.st.store.planner_budget().1;

    assert_eq!(
        after - before,
        2,
        "发了两个请求就必须记两次额度。\n\
         只记一次的话，备用链就成了绕过每日额度闸的后门。"
    );
}

/// 没有备用链时（`COR3_MODEL_FALLBACKS=off`）主模型挂了就直接失败。
///
/// 这是**有意保留**的退路：有人不想让系统悄悄换模型时，关掉降级。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_chain_does_not_invent_a_model() {
    let fake = Fake::new();
    fake.on("primary", Script::UpstreamDown(RATE_LIMITED.to_string()));
    let rig = rig("primary", Vec::new(), fake).await;

    let err = complete_with_fallback(&rig.st, base(), 12288)
        .await
        .expect_err("没有备用链时主模型挂了就是失败");
    assert!(
        format!("{err:#}").contains("全部不可用"),
        "要说清是链用完了：{err:#}"
    );
    assert_eq!(
        rig.fake.models_seen(),
        vec!["primary".to_string()],
        "关掉降级后只试主模型，一个备用都不许碰"
    );
}
