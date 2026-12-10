//! 调网关。
//!
//! 网关是现成的 OpenAI 兼容服务（LiteLLM，配置写在 `gateway/config.yaml`），
//! 这里只做一件事：发一次 chat/completions 请求，取回内容。
//! 模型白名单、预算、速率、上下文长度全部由网关的 YAML 配置负责，本项目不再自己实现一遍。

use anyhow::{anyhow, Context, Result};
use serde_json::Value;

/// 判断一次失败是不是「输出被 max_tokens 截断」。
///
/// ## 为什么需要这个独立判定
///
/// 推理型模型（`reasoning_content` 那种）的思考长度**随输入增长**。
/// 输入里有 3875 字符的 SYSTEM_PROMPT + 1349 字符的动作表 + 六号快照，
/// 思考很容易吃掉几千 token，正文就没了。
///
/// 光把 `max_tokens` 调大只是把概率降低 —— 下次提示词再长一点又会撞上。
/// 正确做法是：**认出这是截断，然后加倍重试一次**。
///
/// 判据用 `finish_reason == "length"`。那是网关明确给出的信号，
/// 比在错误字符串里找关键词可靠。
pub fn is_truncated(err: &anyhow::Error) -> bool {
    err.to_string().contains("finish_reason=length")
}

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
        // **先把原始文本拿下来，再解析。**
        //
        // 2026-12-11 实测的教训：原来直接 `resp.json()`，解析失败时
        // 只报「网关返回的不是 JSON」，或者更糟 —— 解析出个半截对象，
        // 然后报「没有 choices[0].message.content」，而真相是
        // **响应体只有两个字符 `{"`**（连接被中断/被代理截断）。
        //
        // 报「没有 content」会让人去查模型、查提示词、查 max_tokens，
        // 全是白费。必须把「实际收到了什么」写出来。
        let raw = resp
            .text()
            .await
            .context("读网关响应体失败（连接可能被中断）")?;

        let payload: Value = serde_json::from_str(&raw).with_context(|| {
            format!(
                "网关返回的不是完整 JSON（HTTP {status}，{} 字节）：{}",
                raw.len(),
                preview(&raw, 300)
            )
        })?;

        if !status.is_success() {
            let msg = payload
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            return Err(anyhow!("网关返回 {status}：{msg}"));
        }

        // 没有 content 时，把响应的形状写出来 —— 是空 choices、
        // 还是 message 里是 tool_calls、还是 content 为 null，
        // 这三种的处理方式完全不同。
        let content = payload
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str);
        match content {
            Some(s) => Ok(s.to_string()),
            None => {
                let choices = payload.get("choices");
                let shape = match choices {
                    None => "响应里根本没有 choices 字段".to_string(),
                    Some(Value::Array(a)) if a.is_empty() => {
                        "choices 是空数组（模型没产出任何候选）".to_string()
                    }
                    Some(Value::Array(a)) => {
                        let first = &a[0];
                        let finish = first
                            .get("finish_reason")
                            .and_then(Value::as_str)
                            .unwrap_or("?");
                        let has_tool = first
                            .pointer("/message/tool_calls")
                            .map(|v| !v.is_null())
                            .unwrap_or(false);
                        let content_is_null = first
                            .pointer("/message/content")
                            .map(Value::is_null)
                            .unwrap_or(false);
                        format!(
                            "choices 有 {} 项，finish_reason={finish}，\
                             message.content 是 null={content_is_null}，\
                             有 tool_calls={has_tool}",
                            a.len()
                        )
                    }
                    Some(_) => "choices 不是数组".to_string(),
                };
                Err(anyhow!(
                    "网关响应里取不到 content：{shape}\n\
                     原始响应（前 300 字符）：{}",
                    preview(&raw, 300)
                ))
            }
        }
    }
}

/// 把一段文本截成可读的预览，保留换行以便看清结构。
fn preview(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{t}…")
    } else {
        t
    }
}
