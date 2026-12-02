//! 最小的 CDP 客户端。
//!
//! 只做节点需要的几件事：执行 JS、截图、点击、逐字符输入、读页面文字。
//! 一次动作开一条连接、用完就关，避免旧连接上的状态影响下一步。

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

pub struct Cdp {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next: u64,
}

impl Cdp {
    pub async fn connect(ws_url: &str) -> Result<Self> {
        // 必须带超时：连 service worker 时如果 worker 处于休眠，
        // 握手会一直挂着，整个任务就卡死在这里（B 机上真发生过）。
        let (ws, _) = tokio::time::timeout(
            std::time::Duration::from_secs(6),
            connect_async(ws_url),
        )
        .await
        .map_err(|_| anyhow!("连接调试地址超时（6 秒）：{ws_url}"))?
        .with_context(|| format!("连不上调试地址 {ws_url}"))?;
        Ok(Self { ws, next: 1 })
    }

    pub async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        // 整个往返限时 20 秒。扩展的 worker 可能被系统挂起不回应，
        // 没有这个上限，任务会永久停在 running。
        let id = self.next;
        tokio::time::timeout(
            std::time::Duration::from_secs(20),
            self.rpc_inner(id, method, params),
        )
        .await
        .map_err(|_| anyhow!("调试命令 {method} 超时（20 秒）"))?
    }

    async fn rpc_inner(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let msg = json!({ "id": id, "method": method, "params": params });
        self.ws
            .send(Message::Text(msg.to_string().into()))
            .await
            .context("发送调试命令失败")?;

        // 读到自己那条响应为止，忽略事件
        loop {
            let frame = self
                .ws
                .next()
                .await
                .ok_or_else(|| anyhow!("调试连接已关闭"))??;
            let text = match frame {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                Message::Close(_) => return Err(anyhow!("调试连接被关闭")),
                _ => continue,
            };
            let v: Value = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(anyhow!("调试命令 {method} 返回错误：{err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    pub async fn eval(&mut self, expr: &str) -> Result<Value> {
        let r = self
            .rpc(
                "Runtime.evaluate",
                json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            let desc = ex
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .or_else(|| ex.get("text").and_then(Value::as_str))
                .unwrap_or("未知异常");
            return Err(anyhow!("页面脚本报错：{desc}"));
        }
        Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    pub async fn body_text(&mut self) -> Result<String> {
        let v = self
            .eval("document.body ? document.body.innerText.slice(0, 20000) : ''")
            .await?;
        Ok(v.as_str().unwrap_or("").to_string())
    }

    pub async fn screenshot_b64(&mut self) -> Result<String> {
        let r = self
            .rpc("Page.captureScreenshot", json!({ "format": "png" }))
            .await?;
        r.get("data")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("截图没有返回数据"))
    }

    pub async fn click_xy(&mut self, x: f64, y: f64) -> Result<()> {
        self.rpc(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y,"button":"none","clickCount":0}),
        )
        .await?;
        self.rpc(
            "Input.dispatchMouseEvent",
            json!({"type":"mousePressed","x":x,"y":y,"button":"left","clickCount":1}),
        )
        .await?;
        self.rpc(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseReleased","x":x,"y":y,"button":"left","clickCount":1}),
        )
        .await?;
        Ok(())
    }

    /// 逐字符发送按键。屏幕外的输入框只能用这种方式。
    pub async fn type_text(&mut self, text: &str) -> Result<usize> {
        let mut n = 0;
        for ch in text.chars() {
            let s = ch.to_string();
            self.rpc(
                "Input.dispatchKeyEvent",
                json!({"type":"keyDown","text":s,"unmodifiedText":s,"key":s}),
            )
            .await?;
            self.rpc(
                "Input.dispatchKeyEvent",
                json!({"type":"keyUp","text":s,"unmodifiedText":s,"key":s}),
            )
            .await?;
            n += 1;
        }
        Ok(n)
    }

    pub async fn press_enter(&mut self) -> Result<()> {
        self.rpc(
            "Input.dispatchKeyEvent",
            json!({"type":"keyDown","key":"Enter","code":"Enter","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13,"text":"\r"}),
        )
        .await?;
        self.rpc(
            "Input.dispatchKeyEvent",
            json!({"type":"keyUp","key":"Enter","code":"Enter","windowsVirtualKeyCode":13,"nativeVirtualKeyCode":13}),
        )
        .await?;
        Ok(())
    }

    pub async fn focus(&mut self, selector: &str) -> Result<()> {
        let js = format!(
            r#"(() => {{ const el = document.querySelector({sel}); if(!el) return false; el.focus(); return true; }})()"#,
            sel = serde_json::to_string(selector)?
        );
        let ok = self.eval(&js).await?;
        if ok.as_bool() != Some(true) {
            return Err(anyhow!("找不到可聚焦的元素：{selector}"));
        }
        Ok(())
    }
}

/// 在页面里按可见文字点击。用于桌面图标这类没有稳定选择器的元素。
pub fn click_by_text_js(text: &str) -> String {
    let t = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const target = {t}.trim();
  const norm = t => (t||'').replace(/[\[\]【】\s]/g,'');
  const want = norm(target);
  const nodes = Array.from(document.querySelectorAll('div,span,a,button,li,p,h1,h2,h3,label'));
  const bySize = (a,b) => a.childElementCount - b.childElementCount;
  const hit = nodes.filter(n => norm(n.innerText) === want).sort(bySize)[0]
            || nodes.filter(n => want.length >= 2 && norm(n.innerText).includes(want)).sort(bySize)[0];
  if (!hit) return {{ok:false, reason:'not-found'}};
  const r = hit.getBoundingClientRect();
  if (r.width < 1 || r.height < 1) return {{ok:false, reason:'invisible'}};
  const x = r.left + r.width/2, y = r.top + r.height/2;
  for (const type of ['mousePressed','mouseReleased']) {{
    hit.dispatchEvent(new MouseEvent(type, {{bubbles:true, cancelable:true, clientX:x, clientY:y, button:0}}));
  }}
  hit.click && hit.click();
  return {{ok:true, x, y}};
}})()"#
    )
}
