//! 指纹浏览器的本地接口。
//!
//! 走它的 MCP 端点：POST /mcp，JSON-RPC 2.0，方法 tools/call。
//! 两个坑：
//! 一 请求头必须同时带 application/json 与 text/event-stream，否则 406
//! 二 响应是 SSE，要剥掉 data: 前缀再解析
//! 端口每次重启都会变，所以每次任务开始前现查，不缓存。
//!
//! 这里**故意没有关闭环境的方法**：关掉环境会让登录态重新走授权，可能直接掉号。
//! 从前那个 `close` 没人调用，留着只是给「顺手关一下」留了条路，已删除；
//! `crates/server/tests/hard_rules.rs` 会扫源码，谁再把这行加回来就红。

use std::collections::HashMap;

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};

pub struct BitBrowser {
    base: String,
    key: String,
    /// 重操作用（`browser-open` 要启动 Chromium，给 120 秒）。
    http: reqwest::Client,
    /// 探活用（端口查询、/json/list 这种只读轻请求，给 20 秒）。
    ///
    /// 分开的理由见 `new()` 里的注释：一个超时值同时满足
    /// 「启动浏览器」和「快速探活」是不可能的。
    http_fast: reqwest::Client,
    /// 指纹浏览器本机接口限制每秒 5 个请求，这里串行化并保持最小间隔。
    gate: tokio::sync::Mutex<Option<std::time::Instant>>,
}

impl BitBrowser {
    pub fn new(base: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            key: key.into(),
            // **两个 client，超时常数分开定。**
            //
            // 2026-12-11 实测的教训：原来只有一个 20 秒的 client，
            // 而 `browser-open` 要启动整个 Chromium 实例 ——
            // 冷启动 + 加载扩展经常超过 20 秒，于是报
            // `error decoding response body: operation timed out`，
            // 而环境其实正在启动。长流程脚本（买软件 15 步）也栽在这上面。
            //
            // 反过来，端口查询那种只读轻请求如果也给 120 秒，
            // 出故障时要干等两分钟才知道「连不上」—— 排查被拖死。
            //
            // 所以分开：重操作用长超时，探活用短超时。
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .expect("http client"),
            http_fast: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .expect("http client"),
            gate: tokio::sync::Mutex::new(None),
        }
    }

    /// 保证两次调用之间至少间隔 300 毫秒（约每秒 3 次，留出余量）。
    async fn pace(&self) {
        let mut last = self.gate.lock().await;
        if let Some(prev) = *last {
            let min = std::time::Duration::from_millis(300);
            let elapsed = prev.elapsed();
            if elapsed < min {
                tokio::time::sleep(min - elapsed).await;
            }
        }
        *last = Some(std::time::Instant::now());
    }

    async fn tool(&self, name: &str, args: Value) -> Result<Value> {
        self.pace().await;
        // 429 时重试一次，仍失败就如实报错
        match self.tool_once(name, args.clone()).await {
            Err(e) if e.to_string().contains("429") => {
                tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                self.tool_once(name, args).await
            }
            other => other,
        }
    }

    async fn tool_once(&self, name: &str, args: Value) -> Result<Value> {
        let url = format!("{}/mcp", self.base);
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        });
        let resp = self
            .http
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("x-api-key", &self.key)
            .json(&body)
            .send()
            .await
            .context("请求指纹浏览器本地接口失败")?;

        let status = resp.status();
        let ctype = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let raw = resp.text().await?;
        if !status.is_success() {
            return Err(anyhow!(
                "指纹浏览器返回 {status}：{}",
                raw.chars().take(200).collect::<String>()
            ));
        }

        if ctype.contains("text/event-stream") {
            let mut payload = Value::Null;
            for line in raw.lines() {
                let line = line.trim();
                if let Some(json_str) = line.strip_prefix("data:") {
                    let json_str = json_str.trim();
                    if json_str.is_empty() {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(json_str) {
                        payload = v;
                    }
                }
            }
            if payload.is_null() {
                return Err(anyhow!("SSE 响应里没有可解析的 data: 行"));
            }
            Ok(payload)
        } else {
            serde_json::from_str(&raw).context("无法解析指纹浏览器的响应")
        }
    }

    /// 所有正在运行的环境：envId -> 调试端口
    pub async fn ports(&self) -> Result<HashMap<String, u32>> {
        let v = self.tool("browser-ports", json!({})).await?;
        let data = v
            .pointer("/result/structuredContent/data")
            .cloned()
            .or_else(|| {
                v.pointer("/result/content/0/text")
                    .and_then(Value::as_str)
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .map(|inner| inner.get("data").cloned().unwrap_or(inner))
            })
            .or_else(|| v.pointer("/result/data").cloned())
            .ok_or_else(|| anyhow!("端口响应里没有 data"))?;

        let mut out = HashMap::new();
        if let Some(obj) = data.as_object() {
            for (k, val) in obj {
                // 端口有时是数字，有时是字符串，两种都要认
                let port = val
                    .as_u64()
                    .map(|p| p as u32)
                    .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
                    .or_else(|| {
                        val.get("port").and_then(|p| {
                            p.as_u64()
                                .map(|n| n as u32)
                                .or_else(|| p.as_str().and_then(|s| s.parse::<u32>().ok()))
                        })
                    });
                if let Some(p) = port {
                    out.insert(k.clone(), p);
                }
            }
        }
        Ok(out)
    }

    pub async fn port_of(&self, env_id: &str) -> Result<u32> {
        let ports = self.ports().await?;
        ports
            .get(env_id)
            .copied()
            .ok_or_else(|| anyhow!("环境 {env_id} 没有端口，说明它没有在运行"))
    }

    /// 打开环境。扩展只能通过启动参数注入。
    pub async fn open(&self, env_id: &str, extension_dir: &str) -> Result<()> {
        let args = if extension_dir.is_empty() {
            vec![]
        } else {
            vec![
                format!("--load-extension={extension_dir}"),
                format!("--disable-extensions-except={extension_dir}"),
            ]
        };
        let v = self
            .tool("browser-open", json!({ "id": env_id, "args": args }))
            .await?;
        if let Some(err) = v.get("error") {
            return Err(anyhow!("打开环境失败：{err}"));
        }
        Ok(())
    }

    /// 环境的全部调试目标（页面、扩展的 service worker 都在里面）。
    pub async fn targets(&self, env_id: &str) -> Result<Vec<Value>> {
        let port = self.port_of(env_id).await?;
        // 用 fast client（20 秒）而不是 `reqwest::get` 的默认值 ——
        // 默认没有超时，CDP 端口不通时会一直挂着，把整个任务拖死。
        let list: Value = self
            .http_fast
            .get(format!("http://127.0.0.1:{port}/json/list"))
            .send()
            .await?
            .json()
            .await?;
        Ok(list.as_array().cloned().unwrap_or_default())
    }

    /// 扩展的后台地址。扩展开关只能在这个上下文里读写。
    pub async fn extension_target(&self, env_id: &str) -> Result<String> {
        let targets = self.targets(env_id).await?;
        targets
            .iter()
            .find(|t| {
                t.get("type").and_then(Value::as_str) == Some("service_worker")
                    && t.get("url")
                        .and_then(Value::as_str)
                        .map(|u| u.starts_with("chrome-extension://"))
                        .unwrap_or(false)
            })
            .and_then(|t| t.get("webSocketDebuggerUrl").and_then(Value::as_str))
            .map(str::to_string)
            .ok_or_else(|| anyhow!("环境 {env_id} 里没有扩展的后台进程，扩展可能没加载"))
    }

    /// 环境里所有候选页面，按「像游戏的」排在前面。
    ///
    /// 排除指纹浏览器自己的控制台标签（console.bitbrowser.net）。
    /// 注意：不能靠 URL 判断哪个是游戏页——进了游戏之后地址栏可能还停在 cor3.gg，
    /// 真正的判据是页面内容，由 executor 那边探测。
    pub async fn page_candidates(&self, env_id: &str) -> Result<Vec<(String, String)>> {
        let targets = self.targets(env_id).await?;
        let mut out: Vec<(String, String)> = Vec::new();
        for t in &targets {
            if t.get("type").and_then(Value::as_str) != Some("page") {
                continue;
            }
            let url = t
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if url.contains("console.bitbrowser") || url.starts_with("devtools://") {
                continue;
            }
            if let Some(ws) = t.get("webSocketDebuggerUrl").and_then(Value::as_str) {
                out.push((ws.to_string(), url));
            }
        }
        out.sort_by_key(|(_, u)| {
            if u.contains("os.cor3.gg") {
                0
            } else if u.contains("cor3.gg") {
                1
            } else {
                2
            }
        });
        Ok(out)
    }

    /// 找到环境里 cor3 页面的调试地址。
    pub async fn page_target(&self, env_id: &str) -> Result<(String, String)> {
        let port = self.port_of(env_id).await?;
        let list: Value = reqwest::get(format!("http://127.0.0.1:{port}/json/list"))
            .await?
            .json()
            .await?;
        let pages = list
            .as_array()
            .ok_or_else(|| anyhow!("调试端口返回的不是列表"))?;
        // 一个环境里可能同时有启动页 cor3.gg 和游戏页 os.cor3.gg，
        // 也可能有指纹浏览器自己的控制台标签。优先游戏页，其次任何 cor3 页面。
        // 只挑已有的页面连接，绝不新建标签、绝不导航。
        let is_page = |p: &&Value| p.get("type").and_then(Value::as_str) == Some("page");
        let url_of = |p: &&Value| {
            p.get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let pick = pages
            .iter()
            .filter(is_page)
            .find(|p| url_of(p).contains("os.cor3.gg"))
            .or_else(|| {
                pages
                    .iter()
                    .filter(is_page)
                    .filter(|p| !url_of(p).contains("console.bitbrowser"))
                    .find(|p| url_of(p).contains("cor3.gg"))
            })
            .or_else(|| {
                pages
                    .iter()
                    .filter(is_page)
                    .find(|p| !url_of(p).contains("console.bitbrowser"))
            })
            .or_else(|| pages.iter().find(is_page))
            .ok_or_else(|| anyhow!("这个环境里没有可用页面"))?;

        let ws = pick
            .get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("页面没有调试地址"))?
            .to_string();
        let url = pick
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok((ws, url))
    }
}
