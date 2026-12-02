//! 网关：总管调模型的唯一入口。
//!
//! 它负责四件事，其它一概不管：
//! 一 只接受白名单里的模型
//! 二 输入超过上限直接拒绝，不压缩、不续跑
//! 三 每天的花费超过预算直接拒绝
//! 四 把请求转发给上游供应商，记录用量

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// 配置
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provider {
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    #[serde(default)]
    pub models: Vec<String>,
    /// 上游是否需要额外的头，例如某些中转站要求特定的 User-Agent。
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    pub providers: Vec<Provider>,
    /// 允许总管使用的模型名。供应商列表里的模型不在这里的一律拒绝。
    #[serde(default)]
    pub allowed_models: Vec<String>,
    /// 每日预算，单位美元。0 表示不限。
    #[serde(default)]
    pub daily_budget_usd: f64,
    /// 单次请求输入 token 上限。
    #[serde(default = "default_max_input")]
    pub max_input_tokens: usize,
    /// 调用网关需要的令牌。为空表示不校验，只用于本机调试。
    #[serde(default)]
    pub gateway_token: Option<String>,
    /// 计价用，单位美元每千 token。
    #[serde(default = "default_price")]
    pub usd_per_1k_input: f64,
    #[serde(default = "default_price")]
    pub usd_per_1k_output: f64,
}

fn default_max_input() -> usize {
    32_000
}

fn default_price() -> f64 {
    0.0
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Spend {
    pub day: String,
    pub total_usd: f64,
    pub by_model: HashMap<String, f64>,
}

// ---------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum GatewayError {
    Unauthorized,
    ModelNotAllowed(String),
    InputTooLong { approx: usize, limit: usize },
    BudgetExceeded { spent: f64, limit: f64 },
    NoProvider(String),
    Upstream { status: u16, body: String },
    BadRequest(String),
    Internal(String),
}

impl GatewayError {
    pub fn status(&self) -> StatusCode {
        match self {
            GatewayError::Unauthorized => StatusCode::UNAUTHORIZED,
            GatewayError::ModelNotAllowed(_) => StatusCode::FORBIDDEN,
            GatewayError::InputTooLong { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            GatewayError::BudgetExceeded { .. } => StatusCode::TOO_MANY_REQUESTS,
            GatewayError::BadRequest(_) => StatusCode::BAD_REQUEST,
            GatewayError::NoProvider(_) => StatusCode::BAD_GATEWAY,
            GatewayError::Upstream { .. } => StatusCode::BAD_GATEWAY,
            GatewayError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            GatewayError::Unauthorized => "unauthorized",
            GatewayError::ModelNotAllowed(_) => "model_not_allowed",
            GatewayError::InputTooLong { .. } => "input_too_long",
            GatewayError::BudgetExceeded { .. } => "budget_exceeded",
            GatewayError::NoProvider(_) => "no_provider",
            GatewayError::BadRequest(_) => "bad_request",
            GatewayError::Upstream { .. } => "upstream_error",
            GatewayError::Internal(_) => "internal",
        }
    }

    pub fn message(&self) -> String {
        match self {
            GatewayError::Unauthorized => "缺少或错误的网关令牌".into(),
            GatewayError::ModelNotAllowed(m) => format!("模型不在白名单：{m}"),
            GatewayError::InputTooLong { approx, limit } => {
                format!("输入约 {approx} token，超过上限 {limit}")
            }
            GatewayError::BudgetExceeded { spent, limit } => {
                format!("今日已花费 {spent:.4} 美元，超过上限 {limit:.4}")
            }
            GatewayError::NoProvider(m) => format!("没有可用的供应商能提供模型 {m}"),
            GatewayError::BadRequest(m) => m.clone(),
            GatewayError::Upstream { status, body } => {
                format!("上游返回 {status}：{}", body.chars().take(300).collect::<String>())
            }
            GatewayError::Internal(m) => m.clone(),
        }
    }
}

impl IntoResponse for GatewayError {
    fn into_response(self) -> Response {
        let body = json!({
            "error": { "code": self.code(), "message": self.message() }
        });
        (self.status(), Json(body)).into_response()
    }
}

// ---------------------------------------------------------------------------
// 网关
// ---------------------------------------------------------------------------

pub struct Gateway {
    cfg: GatewayConfig,
    http: reqwest::Client,
    spend: Mutex<Spend>,
}

impl Gateway {
    pub fn new(cfg: GatewayConfig) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(180))
                .build()
                .expect("http client"),
            spend: Mutex::new(Spend::default()),
        })
    }

    pub fn config(&self) -> &GatewayConfig {
        &self.cfg
    }

    pub fn spend_today(&self) -> Spend {
        let mut s = self.spend.lock().unwrap();
        roll_day(&mut s);
        s.clone()
    }

    /// 只做校验，不转发。供测试与总管预检使用。
    pub fn check(&self, req: &Value) -> Result<String, GatewayError> {
        let model = req
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| GatewayError::BadRequest("缺少 model 字段".into()))?
            .to_string();

        if !self.cfg.allowed_models.is_empty()
            && !self.cfg.allowed_models.iter().any(|m| m == &model)
        {
            return Err(GatewayError::ModelNotAllowed(model));
        }

        let approx = approx_input_tokens(req);
        if approx > self.cfg.max_input_tokens {
            return Err(GatewayError::InputTooLong {
                approx,
                limit: self.cfg.max_input_tokens,
            });
        }

        let mut s = self.spend.lock().unwrap();
        roll_day(&mut s);
        if self.cfg.daily_budget_usd > 0.0 && s.total_usd >= self.cfg.daily_budget_usd {
            return Err(GatewayError::BudgetExceeded {
                spent: s.total_usd,
                limit: self.cfg.daily_budget_usd,
            });
        }
        Ok(model)
    }

    /// 转发一次对话补全请求。成功时返回上游的 JSON，并把用量记进当天账。
    pub async fn complete(&self, req: Value) -> Result<Value, GatewayError> {
        let model = self.check(&req)?;

        let provider = self
            .cfg
            .providers
            .iter()
            .find(|p| p.models.iter().any(|m| m == &model))
            .ok_or_else(|| GatewayError::NoProvider(model.clone()))?;

        let url = format!("{}/chat/completions", provider.base_url.trim_end_matches('/'));
        let mut rb = self.http.post(url).json(&req);
        if !provider.api_key.is_empty() {
            rb = rb.bearer_auth(&provider.api_key);
        }
        for (k, v) in &provider.headers {
            rb = rb.header(k, v);
        }

        let resp = rb
            .send()
            .await
            .map_err(|e| GatewayError::Internal(format!("请求上游失败：{e}")))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| GatewayError::Internal(format!("解析上游响应失败：{e}")))?;

        if !status.is_success() {
            return Err(GatewayError::Upstream {
                status: status.as_u16(),
                body: body.to_string(),
            });
        }

        self.record(&model, &body);
        Ok(body)
    }

    fn record(&self, model: &str, resp: &Value) {
        let usage = resp.get("usage").cloned().unwrap_or(Value::Null);
        let inp = usage
            .get("prompt_tokens")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let out = usage
            .get("completion_tokens")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let cost = inp / 1000.0 * self.cfg.usd_per_1k_input + out / 1000.0 * self.cfg.usd_per_1k_output;

        let mut s = self.spend.lock().unwrap();
        roll_day(&mut s);
        s.total_usd += cost;
        *s.by_model.entry(model.to_string()).or_insert(0.0) += cost;
        tracing::info!(
            model,
            prompt_tokens = inp,
            completion_tokens = out,
            cost_usd = cost,
            spent_today = s.total_usd,
            "gateway: 完成一次调用"
        );
    }

    /// 挂到服务器程序上的 HTTP 入口：POST /v1/chat/completions
    pub fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/v1/chat/completions", post(chat_handler))
            .route("/v1/models", axum::routing::get(models_handler))
            .with_state(self)
    }
}

fn roll_day(s: &mut Spend) {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    if s.day != today {
        s.day = today;
        s.total_usd = 0.0;
        s.by_model.clear();
    }
}

fn approx_input_tokens(req: &Value) -> usize {
    let mut text = String::new();
    match req.get("messages").and_then(Value::as_array) {
        Some(msgs) => {
            for m in msgs {
                match m.get("content") {
                    Some(Value::String(s)) => text.push_str(s),
                    Some(Value::Array(parts)) => {
                        for p in parts {
                            if let Some(t) = p.get("text").and_then(Value::as_str) {
                                text.push_str(t);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        None => text.push_str(&req.to_string()),
    }
    cor3_common::approx_tokens(&text)
}

async fn models_handler(State(gw): State<Arc<Gateway>>) -> Json<Value> {
    let models: Vec<Value> = gw
        .cfg
        .allowed_models
        .iter()
        .map(|m| json!({ "id": m, "object": "model" }))
        .collect();
    Json(json!({ "object": "list", "data": models }))
}

async fn chat_handler(
    State(gw): State<Arc<Gateway>>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Result<Json<Value>, GatewayError> {
    if let Some(expected) = &gw.cfg.gateway_token {
        let got = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if got != expected {
            return Err(GatewayError::Unauthorized);
        }
    }
    gw.complete(req).await.map(Json)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn gw() -> Arc<Gateway> {
        Gateway::new(GatewayConfig {
            providers: vec![Provider {
                name: "fake".into(),
                base_url: "http://127.0.0.1:1".into(),
                api_key: String::new(),
                models: vec!["deepseek-v4-1-flash".into()],
                headers: HashMap::new(),
            }],
            allowed_models: vec!["deepseek-v4-1-flash".into()],
            daily_budget_usd: 1.0,
            max_input_tokens: 100,
            gateway_token: None,
            usd_per_1k_input: 0.0,
            usd_per_1k_output: 0.0,
        })
    }

    #[test]
    fn rejects_model_not_in_whitelist() {
        let g = gw();
        let req = json!({"model": "gpt-6.1-sol", "messages":[{"role":"user","content":"hi"}]});
        match g.check(&req) {
            Err(GatewayError::ModelNotAllowed(m)) => assert_eq!(m, "gpt-6.1-sol"),
            other => panic!("应当拒绝，实际 {other:?}"),
        }
    }

    #[test]
    fn rejects_long_input() {
        let g = gw();
        let long = "很长的输入".repeat(200);
        let req = json!({"model": "deepseek-v4-1-flash", "messages":[{"role":"user","content": long}]});
        match g.check(&req) {
            Err(GatewayError::InputTooLong { .. }) => {}
            other => panic!("应当因过长被拒，实际 {other:?}"),
        }
    }

    #[test]
    fn accepts_normal_request() {
        let g = gw();
        let req = json!({"model": "deepseek-v4-1-flash", "messages":[{"role":"user","content":"列出今天要做的事"}]});
        assert!(g.check(&req).is_ok());
    }
}
