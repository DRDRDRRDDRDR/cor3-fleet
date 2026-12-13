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

/// 判断一次失败是不是「这个模型的上游现在用不了」。
///
/// ## 为什么需要它（2026-12-13）
///
/// `aggregate/deepseek-v4-1-flash` 的上游 trae 被限流，网关一路返回 502：
///
/// ```text
/// 网关返回 502 Bad Gateway：aggregate: trae（deepseek-v4.1-flash）上游失败：
/// trae: We're sorry, your requests have exceeded the rate limit. (code=4011)
/// ```
///
/// 总管连败 96 次。**固定工作流照跑，但再也不会有新任务** ——
/// 面板上一切「正常」，只有「总管」那一格在报连败。
///
/// 等限流窗口过去不是代码能做的事；**换个便宜的模型继续跑是**。
///
/// ## 和 `is_truncated` 的分工
///
/// 两种失败的处理方式完全不同，认错一个就是白试：
///
/// | 失败 | 处置 | 为什么 |
/// |---|---|---|
///| 截断（`finish_reason=length`） | 翻倍 `max_tokens` 重试 | 换模型解决不了「提示词太长」 |
/// | 上游不可用（502/429/限流） | 换下一个模型 | 同一个模型再试还是同样的 502 |
///
/// 所以判定必须分开，而且**互不误判**：截断的报错里不含
/// 任何上游关键词，上游报错的报错里不含 `finish_reason=length`。
///
/// ## 判据为什么是这两层
///
/// 第一层认 HTTP 状态码 —— 那是网关自己的结论，比在错误文本里找词可靠。
/// 第二层认上游的语义词，因为聚合路由会把「所有账号都在限流」
/// 包成一个 502，光看状态码分不出「限流」和「上游真的挂了」，
/// 但两者都该换模型。
pub fn is_upstream_unavailable(err: &anyhow::Error) -> bool {
    let s = err.to_string();
    // 第一层：网关自己给的状态码。`{status}` 渲染出来是 `502 Bad Gateway` 这种形状。
    for code in [" 429", " 500", " 502", " 503", " 504"] {
        if s.contains(code) {
            return true;
        }
    }
    // 第二层：上游的语义。聚合路由把「全部账号限流」「没有可用候选」
    // 「套餐不含这个模型」都包成 502，得靠文本分。
    for needle in [
        "rate limit",
        "exceeded the rate limit",
        "QUOTA_EXCEEDED",
        "限流",
        "当前没有任何可用候选",
        "无可用账号",
        "上游失败",
        "overloaded",
        "Bad Gateway",
    ] {
        if s.contains(needle) {
            return true;
        }
    }
    false
}

/// 主模型不可用时的备用模型，按顺序试。
///
/// ## 为什么是这三个（2026-12-13 实测）
///
/// 探测了 31 个 `aggregate/*` 候选，只有三个真能出活：
///
/// ```text
/// aggregate/minimax-m3-1-flash   200   2602ms   合法 JSON
/// aggregate/minimax-m4           200    966ms   合法 JSON
/// aggregate/auto                 200   5206ms   合法 JSON
/// ```
///
/// 其余 28 个全是 502，分两类：
///
/// - 「当前没有任何可用候选」—— 渠道被关或没参与轮换（20 个）
/// - 「上游限流 / 套餐不含」—— 账号侧问题（8 个）
///
/// **都试过一轮，不是照着模型清单猜的。** 清单上有 236 个模型，
/// 能用的只有 3 个：光看清单会以为降级链随便写。
///
/// ## 为什么默认链要写进代码
///
/// 放成「必须配环境变量才有」等于默认没有 —— 忘配一次，
/// 主模型一限流系统就整个停摆，而面板上只显示「总管连败」。
/// 默认链在代码里，`COR3_MODEL_FALLBACKS` 只是覆盖它。
///
/// ## 代价
///
/// 备用模型和主模型不是一个模型，输出风格会变。
/// 但总管要的是**结构化 JSON**（`decisions` / `notes`），
/// 不是文采 —— 三个候选都实测能出合法 JSON。
pub const DEFAULT_FALLBACK_MODELS: &[&str] = &[
    "aggregate/minimax-m3-1-flash",
    "aggregate/minimax-m4",
    "aggregate/auto",
];

/// 把 `COR3_MODEL_FALLBACKS` 的值解析成备用模型链。
///
/// | 输入 | 结果 | 为什么 |
/// |---|---|---|
/// | 不设（`None`） | 默认链 | 忘配不该等于没有降级 |
/// | 空串 / `off` / `none` | 空 | 明确要关掉降级时给一条路 |
/// | `a, b , c` | `[a, b, c]` | 逗号分隔，去空白 |
///
/// 去重与去掉「和主模型相同的那一个」在这里做：备用链里出现主模型，
/// 换过去还是同一个上游，白白多花一次额度。
pub fn parse_fallback_models(raw: Option<&str>, primary: &str) -> Vec<String> {
    let Some(raw) = raw else {
        return DEFAULT_FALLBACK_MODELS
            .iter()
            .filter(|m| **m != primary)
            .map(|m| m.to_string())
            .collect();
    };
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("off") || t.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for part in t.split(',') {
        let name = part.trim();
        if name.is_empty() || name == primary {
            continue;
        }
        if !out.iter().any(|m| m == name) {
            out.push(name.to_string());
        }
    }
    out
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

/// 记住「某个模型刚失败过」，冷却期内不再白试。
///
/// ## 为什么需要它
///
/// 限流不是一秒钟的事，是几分钟到几十分钟的窗口。
/// 冷却期内再发一次，结果和上次一模一样 —— 白等一个 `timeout(180)`，
/// 还把总管的每轮时间拖长。
///
/// 2026-12-13 的实测：deepseek 那一侧限流持续了**整个 6 小时观测窗口**，
/// 96 次失败一次没成功。冷却表把「每轮都先撞一次墙」变成
/// 「直接跳过它，先用能用的」。
///
/// ## 为什么是进程内内存
///
/// 冷却只需要活到下一次限流窗口过去，重启服务后重新探测一次
/// 代价是一次失败调用。落进 `cor3-state.json` 就得处理
/// 「旧机器的冷却记录被带到新机器」这种跨进程一致性问题，
/// 而那份状态文件已经因为体积被剪过一次了。
///
/// ## 冷却多久
///
/// 600 秒。理由：
///
/// - 总管默认每 180 秒一轮，600 秒意味着**连续三轮**都跳过它；
/// - 又不至于跳过太久 —— 限流通常十分钟内就恢复，
///   冷却太久等于把「暂时限流」当成「永久不可用」。
#[derive(Debug, Default)]
pub struct Cooldowns {
    inner: std::sync::Mutex<std::collections::HashMap<String, i64>>,
}

/// 冷却时长（秒）。
pub const COOLDOWN_SECS: i64 = 600;

impl Cooldowns {
    /// 这个模型现在是不是在冷却期内。
    pub fn is_cooling(&self, model: &str, now: i64) -> bool {
        match self.inner.lock() {
            Ok(g) => g.get(model).map(|until| now < *until).unwrap_or(false),
            // 锁中毒时当它没在冷却：多试一次失败调用，比永久跳过好。
            Err(_) => false,
        }
    }

    /// 记一次失败，从现在起冷却 [`COOLDOWN_SECS`] 秒。
    pub fn mark_failed(&self, model: &str, now: i64) {
        if let Ok(mut g) = self.inner.lock() {
            g.insert(model.to_string(), now + COOLDOWN_SECS);
        }
    }

    /// 成功了就立刻解除冷却。
    ///
    /// 不解除的话会出这种错：模型在冷却期最后一秒成功了，
    /// 下一轮又被跳过 —— 明明它已经好了。
    pub fn mark_ok(&self, model: &str) {
        if let Ok(mut g) = self.inner.lock() {
            g.remove(model);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_unavailable_is_recognized_from_the_real_error() {
        // 2026-12-13 让总管连败 96 次的那条原文。
        let e = anyhow::anyhow!(
            "网关返回 502 Bad Gateway：aggregate: trae（deepseek-v4.1-flash）上游失败：\
             trae: We're sorry, your requests have exceeded the rate limit. \
             Please wait and try again later. (code=4011) code=QUOTA_EXCEEDED"
        );
        assert!(
            is_upstream_unavailable(&e),
            "这条必须认成「上游不可用」，否则总管只会一直重试同一个死模型"
        );
    }

    #[test]
    fn upstream_unavailable_sees_the_three_shapes_of_502() {
        // 探测 31 个候选时实测到的三种 502 文本，一个都不能漏。
        for body in [
            "网关返回 502 Bad Gateway：aggregate: 「deepseek-v4-flash」当前没有任何可用候选（渠道被关闭、模型被关、所有渠道都无可用账号，或该模型的候选在聚合面板里未参与轮换）。",
            "网关返回 502 Bad Gateway：aggregate: trae（qwen4-max）上游失败：trae:  (code=1005) —— 当前账号的套餐不包含模型「qwen4-max」",
            "网关返回 429 Too Many Requests：rate limit",
        ] {
            let e = anyhow::anyhow!("{body}");
            assert!(is_upstream_unavailable(&e), "漏了这种形状：{body}");
        }
    }

    /// 两种判定不许互相误认：截断翻倍重试、换模型是相反的处置。
    #[test]
    fn truncation_and_upstream_failure_do_not_overlap() {
        let truncated = anyhow::anyhow!(
            "网关响应里取不到 content：choices 有 1 项，finish_reason=length，\
             message.content 是 null=true，有 tool_calls=false"
        );
        assert!(is_truncated(&truncated), "这条是截断");
        assert!(
            !is_upstream_unavailable(&truncated),
            "截断不能被当成上游不可用 —— 换模型解决不了「提示词太长」"
        );

        let upstream = anyhow::anyhow!("网关返回 502 Bad Gateway：上游失败");
        assert!(is_upstream_unavailable(&upstream), "这条是上游不可用");
        assert!(
            !is_truncated(&upstream),
            "上游不可用不能被当成截断 —— 翻倍 max_tokens 对 502 毫无作用"
        );
    }

    /// 认不出原因的失败不许乱换模型。
    ///
    /// 比如「网关返回的不是完整 JSON」：那可能是代理截断，换模型没用；
    /// 也可能是模型吐了脏东西，那换模型有用。**判不准就按原样失败**，
    /// 乱换模型会把「真正的 bug」伪装成「模型不可用」。
    #[test]
    fn unknown_failures_do_not_trigger_a_model_switch() {
        for body in [
            "网关响应里取不到 content：响应里根本没有 choices 字段",
            "网关返回的不是完整 JSON（HTTP 200 OK，2 字节）：{\"",
            "请求网关失败：http://127.0.0.1:18736/v1/chat/completions",
        ] {
            let e = anyhow::anyhow!("{body}");
            assert!(!is_upstream_unavailable(&e), "不该换模型：{body}");
        }
    }

    /// 默认链就是 2026-12-13 实测能出活的三个，一个不多一个不少。
    #[test]
    fn default_chain_is_the_three_models_that_actually_worked() {
        assert_eq!(
            DEFAULT_FALLBACK_MODELS,
            &[
                "aggregate/minimax-m3-1-flash",
                "aggregate/minimax-m4",
                "aggregate/auto"
            ]
        );
    }

    #[test]
    fn fallback_chain_is_parsed_and_deduped() {
        // 不设 = 用默认链，且主模型不会出现在备用链里
        let chain = parse_fallback_models(None, "aggregate/deepseek-v4-1-flash");
        assert_eq!(chain.len(), 3, "默认链三个都该在：{chain:?}");
        assert!(
            !chain.iter().any(|m| m == "aggregate/deepseek-v4-1-flash"),
            "备用链里不许有主模型 —— 换过去还是同一个上游"
        );

        // 显式给：去空白、去重、去掉主模型
        let chain = parse_fallback_models(
            Some(" a , b ,a, aggregate/minimax-m4 , "),
            "aggregate/minimax-m4",
        );
        assert_eq!(chain, vec!["a".to_string(), "b".to_string()]);

        // 明确关掉
        for off in ["", "  ", "off", "OFF", "none"] {
            assert!(
                parse_fallback_models(Some(off), "primary").is_empty(),
                "{off:?} 应当表示关掉降级"
            );
        }
    }

    #[test]
    fn cooldown_skips_a_model_only_inside_the_window() {
        let c = Cooldowns::default();
        assert!(!c.is_cooling("m", 0), "没失败过的模型不在冷却期");

        c.mark_failed("m", 1_000);
        assert!(c.is_cooling("m", 1_000), "刚失败就在冷却期");
        assert!(c.is_cooling("m", 1_000 + COOLDOWN_SECS - 1), "窗口内仍冷却");
        assert!(
            !c.is_cooling("m", 1_000 + COOLDOWN_SECS),
            "窗口一过就该重新探测 —— 冷却太久等于把暂时限流当永久不可用"
        );
        assert!(!c.is_cooling("other", 1_000), "冷却按模型名各记各的");
    }

    #[test]
    fn a_success_clears_the_cooldown_immediately() {
        let c = Cooldowns::default();
        c.mark_failed("m", 1_000);
        c.mark_ok("m");
        assert!(
            !c.is_cooling("m", 1_010),
            "成功过就该立刻解除 —— 否则模型在窗口最后一秒好了，下一轮又被跳过"
        );
    }
}
