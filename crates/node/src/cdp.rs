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

/// 普通 CDP 命令的往返上限。读一次 DOM / 派一次按键都在毫秒级，
/// 20 秒是「worker 被系统挂起」的判据，不是性能预算。
const SECS_PER_CMD: u64 = 20;

/// 截图的上限，比普通命令宽松得多。
///
/// 实测（2026-12-06，A 机三个号）：同一份 `Page.captureScreenshot` 在 seq2/seq3 是
/// 0.5–0.6 秒，在 seq1 要 **9.4 秒**——后台窗口被 Chromium 降频后，合成一帧的代价能差一个数量级。
/// 原来统一按 20 秒判，余量只剩一倍，碰上负载抖动就超时；而一旦超时，
/// `observe_shot` 会把整条任务判失败，连续三次就把账号推进 `blocked`——
/// 三个号的 `blocked` 就是这么来的（总管自己诊断出来的）。
const SECS_PER_SHOT: u64 = 45;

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
        // 每个方法的超时不一样：抓图要等 Chromium 真的把画面合成出来，
        // 其他命令只是读一次现有状态。统一 20 秒会把「慢一点但能成」的截图判死。
        self.rpc_with_timeout(method, params, SECS_PER_CMD).await
    }

    /// 带显式超时的 `rpc`。`Page.captureScreenshot` 走这条。
    pub async fn rpc_with_timeout(
        &mut self,
        method: &str,
        params: Value,
        secs: u64,
    ) -> Result<Value> {
        // 扩展的 worker 可能被系统挂起不回应；没有上限，任务会永久停在 running。
        let id = self.next;
        tokio::time::timeout(
            std::time::Duration::from_secs(secs),
            self.rpc_inner(id, method, params),
        )
        .await
        .map_err(|_| anyhow!("调试命令 {method} 超时（{secs} 秒）"))?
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

    /// 截一张 PNG（base64）。
    ///
    /// 后台窗口第一次合成一帧可能很慢（实测 seq1 要 9.4 秒），失败一次不该判死整条任务。
    /// 所以这里给足 `SECS_PER_SHOT`，并且**超时/失败再试一次**：
    /// 第二次通常会命中已经缓存好的一帧，代价远小于「整条任务的观察步骤报废」。
    /// 两次都失败才算真失败，由调用方决定怎么记。
    pub async fn screenshot_b64(&mut self) -> Result<String> {
        let mut last: Option<anyhow::Error> = None;
        for attempt in 0..2 {
            match self
                .rpc_with_timeout("Page.captureScreenshot", json!({ "format": "png" }), SECS_PER_SHOT)
                .await
            {
                Ok(r) => match r.get("data").and_then(Value::as_str) {
                    Some(d) if !d.is_empty() => return Ok(d.to_string()),
                    _ => last = Some(anyhow!("截图没有返回数据")),
                },
                Err(e) => last = Some(e),
            }
            if attempt == 0 {
                // 给 Chromium 一点时间把上一帧合成完，再要一次
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("截图失败")))
    }

    /// 按屏幕坐标点一下。
    ///
    /// 现在没有动作调用它：元素选择器能覆盖的场合都用 DOM 点击，
    /// 坐标点击只对 canvas / iframe 内部这类选不到的元素有用。留着是给后面「游戏画布内点击」
    /// 用的，删了下次还得重写这三段 CDP。
    #[allow(dead_code)]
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 截图的超时必须比普通命令宽得多。
    ///
    /// 这条钉的是一个真事故：2026-12-06 三个号全部 `blocked`，总管诊断出的原因是
    /// `observe_shot` 第 1 步 `Page.captureScreenshot` 超时（20 秒）。而在真号上实测，
    /// 同一份截图 seq2/seq3 只要 0.5 秒、seq1 要 **9.4 秒**——后台窗口降频能差一个数量级，
    /// 20 秒的余量只剩一倍，抖动一下就没了。
    #[test]
    fn screenshot_timeout_is_much_wider_than_a_plain_command() {
        assert_eq!(SECS_PER_CMD, 20, "普通命令的上限不该被顺手改掉");
        assert!(
            SECS_PER_SHOT >= SECS_PER_CMD * 2,
            "截图上限 {SECS_PER_SHOT}s 至少要是普通命令的两倍，否则实测 9.4s 的号没有余量"
        );
        assert!(SECS_PER_SHOT >= 45, "实测最慢 9.4s，上限 {SECS_PER_SHOT}s 太小");
        assert!(SECS_PER_SHOT <= 120, "再大就不像上限了：{SECS_PER_SHOT}s");
    }

    /// 截图要试两次：第一次可能是窗口刚被唤醒、还没合成出帧。
    #[test]
    fn screenshot_retries_twice() {
        let src = include_str!("cdp.rs");
        let body = src
            .split("pub async fn screenshot_b64")
            .nth(1)
            .expect("找不到 screenshot_b64");
        assert!(
            body.contains("for attempt in 0..2"),
            "截图必须试两次：后台窗口第一次常常还没合成出帧"
        );
        assert!(
            body.contains("SECS_PER_SHOT"),
            "截图必须用自己的超时，不能退回统一的 SECS_PER_CMD"
        );
        let before_sleep = body.split("if attempt == 0").next().unwrap_or("");
        assert!(
            !before_sleep.contains("return Err"),
            "第一次失败不该直接返回错误，要先重试"
        );
    }

    /// `rpc` 的默认超时必须是 `SECS_PER_CMD`，截图走显式超时那条。
    ///
    /// 防的是「为了修截图，把全局超时一起改成 45 秒」——
    /// 那会让一个死掉的 worker 卡 45 秒才报错，六个号轮一遍就是几分钟。
    #[test]
    fn plain_rpc_keeps_the_short_default() {
        let src = include_str!("cdp.rs");
        let body = src
            .split("pub async fn rpc(")
            .nth(1)
            .expect("找不到 rpc")
            .split("pub async fn rpc_with_timeout")
            .next()
            .unwrap_or("");
        assert!(
            body.contains("SECS_PER_CMD"),
            "rpc 必须用 SECS_PER_CMD，不能因为截图慢就把全局也放宽"
        );
        assert!(
            !body.contains("SECS_PER_SHOT"),
            "SECS_PER_SHOT 只给截图用，普通命令不该拿到它"
        );
    }
}
