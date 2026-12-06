//! 调网关。
//!
//! 网关是现成的 OpenAI 兼容服务（LiteLLM，配置写在 `gateway/config.yaml`），
//! 这里只做一件事：发一次 chat/completions 请求，取回内容。
//! 模型白名单、预算、速率、上下文长度全部由网关的 YAML 配置负责，本项目不再自己实现一遍。

use anyhow::{anyhow, Context, Result};
use serde_json::Value;

pub struct LlmClient {
    base_url: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new(base_url: impl Into<String>, token: Option<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            token,
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(180))
                .build()
                .expect("http client"),
        }
    }

    /// 发一次对话补全，返回 assistant 的文本内容。
    pub async fn complete(&self, body: &Value) -> Result<String> {
        let url = format!("{}/chat/completions", self.base_url);
        let mut rb = self.http.post(&url).json(body);
        if let Some(t) = &self.token {
            rb = rb.bearer_auth(t);
        }
        let resp = rb
            .send()
            .await
            .with_context(|| format!("请求网关失败：{url}"))?;
        let status = resp.status();
        let payload: Value = resp.json().await.context("网关返回的不是 JSON")?;

        if !status.is_success() {
            let msg = payload
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            return Err(anyhow!("网关返回 {status}：{msg}"));
        }

        payload
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("网关响应里没有 choices[0].message.content"))
    }
}
