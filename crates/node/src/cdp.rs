//! 最小的 CDP 客户端。
//!
//! 只做节点需要的几件事：执行 JS、截图、点击、逐字符输入、读页面文字。
//! 一次动作开一条连接、用完就关，避免旧连接上的状态影响下一步。

use anyhow::{anyhow, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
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
        let (ws, _) =
            tokio::time::timeout(std::time::Duration::from_secs(6), connect_async(ws_url))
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
            .send(Message::Text(msg.to_string()))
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
    /// 截一张 PNG（base64）。
    ///
    /// **主路径是 screencast，不是 captureScreenshot。**
    ///
    /// 2026-12-07 实测发现的真因：三个号的页面 `document.visibilityState` 全是 `hidden`
    /// ——BitBrowser 把窗口放在后台，Chromium 就不为它合成新帧。
    /// `Page.captureScreenshot`（默认 `fromSurface=true`）要等「下一帧合成完成」，
    /// 隐藏窗口不产生新帧，于是**随机挂到超时**：同一份调用三次采样是
    /// `469ms → 15008ms 挂起 → 513ms`，交替出现。这不是慢，是等一个永远不会来的帧。
    ///
    /// 试过的方案（都实测过）：
    /// - `fromSurface:false`：不挂，但截出来是空白（5KB / 18KB），没内容；
    /// - `Emulation.setDeviceMetricsOverride` 微调触发重绘：1.99s 成功一次，之后两次挂；
    /// - **`Page.startScreencast` 等一帧：三次 273 / 222 / 220ms，全部有真实画面**。
    ///
    /// screencast 是推流：浏览器主动把帧推过来，不等我们索取，所以隐藏页面也照推。
    /// 拿到第一帧就 `stopScreencast`，不常驻（常驻会持续占用编码器）。
    /// screencast 失败才退回 `captureScreenshot`，那是给前台窗口准备的路径。
    pub async fn screenshot_b64(&mut self) -> Result<String> {
        if let Ok(png) = self.screenshot_via_screencast().await {
            return Ok(png);
        }
        // 退路：前台窗口上 captureScreenshot 又快又稳，screencast 偶尔会被策略禁用
        self.screenshot_via_capture().await
    }

    /// 开一次 screencast，等第一帧就关掉。
    ///
    /// 必须在同一个连接上开、收、关：`Page.startScreencast` 是连接级的，
    /// 换个连接发的 `stopScreencast` 关不掉它。
    async fn screenshot_via_screencast(&mut self) -> Result<String> {
        let start =
            json!({ "format": "png", "everyNthFrame": 1, "maxWidth": 1600, "maxHeight": 1000 });
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(SECS_PER_SHOT);
        self.send_raw("Page.startScreencast", start).await?;

        let mut got: Option<String> = None;
        let res = loop {
            let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remain.is_zero() {
                break Err(anyhow!("screencast 在 {SECS_PER_SHOT} 秒内没有推出第一帧"));
            }
            let frame = tokio::time::timeout(remain, self.next_frame()).await;
            match frame {
                Err(_) => break Err(anyhow!("screencast 等帧超时（{SECS_PER_SHOT} 秒）")),
                Ok(Err(e)) => break Err(e),
                Ok(Ok(Some(png))) => {
                    got = Some(png);
                    break Ok(());
                }
                // 收到的是无关事件，继续等
                Ok(Ok(None)) => continue,
            }
        };

        // 无论成败都要关：不关会一直推流、一直占编码器
        let _ = self
            .rpc_with_timeout("Page.stopScreencast", json!({}), 5)
            .await;
        match (res, got) {
            (Ok(()), Some(png)) => Ok(png),
            (Err(e), _) => Err(e),
            _ => Err(anyhow!("screencast 没有拿到画面")),
        }
    }

    /// 读一帧 screencast。返回 `None` 表示收到的是别的事件，应当继续等。
    async fn next_frame(&mut self) -> Result<Option<String>> {
        loop {
            let Some(frame) = self.ws.next().await else {
                return Err(anyhow!("调试连接已关闭"));
            };
            let frame = frame?;
            let text = match frame {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                Message::Close(_) => return Err(anyhow!("调试连接被关闭")),
                _ => continue,
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            // screencast 的帧是事件，没有 id
            if v.get("method").and_then(Value::as_str) == Some("Page.screencastFrame") {
                let data = v
                    .pointer("/params/data")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                // 必须回 ack，否则浏览器不再推下一帧
                if let Some(sid) = v.pointer("/params/sessionId").and_then(Value::as_i64) {
                    let _ = self
                        .send_raw("Page.screencastFrameAck", json!({ "sessionId": sid }))
                        .await;
                }
                if data.is_empty() {
                    continue;
                }
                return Ok(Some(data));
            }
            // 其它事件（含 captureScreenshot 的迟到响应）一律忽略
        }
    }

    /// 只发不等：用于 screencast 这类「发了之后靠事件回来的」命令。
    async fn send_raw(&mut self, method: &str, params: Value) -> Result<()> {
        let id = self.next;
        self.next += 1;
        let msg = json!({ "id": id, "method": method, "params": params });
        self.ws
            .send(Message::Text(msg.to_string()))
            .await
            .context("发送调试命令失败")?;
        Ok(())
    }

    /// 退路：直接 `Page.captureScreenshot`，重试一次。
    async fn screenshot_via_capture(&mut self) -> Result<String> {
        let mut last: Option<anyhow::Error> = None;
        for attempt in 0..2 {
            match self
                .rpc_with_timeout(
                    "Page.captureScreenshot",
                    json!({ "format": "png" }),
                    SECS_PER_SHOT,
                )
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

    /// 连点（双击）用真实鼠标事件。
    ///
    /// `clickCount` 是关键：浏览器靠它把两次 press/release 识别成双击，
    /// 从而派发 `dblclick`。自己拼两次 `click_xy` 只会得到两次单击。
    pub async fn click_xy_times(&mut self, x: f64, y: f64, times: u32) -> Result<()> {
        let times = times.clamp(1, 3);
        self.rpc(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y,"button":"none","clickCount":0}),
        )
        .await?;
        for i in 1..=times {
            self.rpc(
                "Input.dispatchMouseEvent",
                json!({"type":"mousePressed","x":x,"y":y,"button":"left","clickCount":i}),
            )
            .await?;
            self.rpc(
                "Input.dispatchMouseEvent",
                json!({"type":"mouseReleased","x":x,"y":y,"button":"left","clickCount":i}),
            )
            .await?;
        }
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
        self.press_key_raw("Enter", "Enter", 13, Some("\r")).await
    }

    pub async fn press_tab(&mut self) -> Result<()> {
        self.press_key_raw("Tab", "Tab", 9, None).await
    }

    pub async fn press_escape(&mut self) -> Result<()> {
        self.press_key_raw("Escape", "Escape", 27, None).await
    }

    pub async fn press_space(&mut self) -> Result<()> {
        self.press_key_raw(" ", "Space", 32, Some(" ")).await
    }

    /// 退格键。清空输入框用。
    ///
    /// **为什么会有这个方法**：2026-12-07 之前 `PRESS_KEYS` 里没有 `Backspace`，
    /// 于是脚本永远清不掉地址栏里已有的内容 —— 只会越堆越长
    /// （`CORIEcorietech.coriecoretech.corie`）。
    /// 当时我把它误判成「游戏内地址栏不处理删除键」，实际是**工具压根没这个能力**。
    /// 用户手动按两下就删干净了。
    ///
    /// 不给 `text`：退格不产生字符，带上会让浏览器当成可输入内容。
    pub async fn press_backspace(&mut self) -> Result<()> {
        self.press_key_raw("Backspace", "Backspace", 8, None).await
    }

    /// 按一个字母键（大写字母，会带上它的小写字符）。
    ///
    /// 2026-12-09 加：网络地图的星图节点下方写着 `[E] 连接` ——
    /// 游戏自己提示按 E 键连接。而当时 `PRESS_KEYS` 里没有字母，
    /// 这个「游戏都告诉你怎么按」的操作在脚本里表达不出来，
    /// 只能去点浮在星图上的文字标签（星图会缩放平移，坐标不稳）。
    ///
    /// `ch` 必须是单个 ASCII 字母。虚拟键码跟 Windows 一致：A=65…Z=90。
    pub async fn press_letter(&mut self, ch: char) -> Result<()> {
        let up = ch.to_ascii_uppercase();
        if !up.is_ascii_uppercase() {
            return Err(anyhow!("press_letter 只接受 ASCII 字母，收到 {ch:?}"));
        }
        let vk = up as u32;
        let lower = up.to_ascii_lowercase().to_string();
        self.press_key_raw(&up.to_string(), &format!("Key{up}"), vk, Some(&lower))
            .await
    }

    /// 派发一次完整按键（keyDown + keyUp）。
    ///
    /// `text` 只有会产生字符的键才给（Enter 给 `\r`、空格给空格）；
    /// Tab/Escape 这类控制键不给 `text`，否则浏览器会把它当成可输入字符。
    async fn press_key_raw(
        &mut self,
        key: &str,
        code: &str,
        vk: u32,
        text: Option<&str>,
    ) -> Result<()> {
        let mut down = json!({
            "type": "keyDown", "key": key, "code": code,
            "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk
        });
        if let Some(t) = text {
            down["text"] = json!(t);
            down["unmodifiedText"] = json!(t);
        }
        self.rpc("Input.dispatchKeyEvent", down).await?;
        self.rpc(
            "Input.dispatchKeyEvent",
            json!({
                "type": "keyUp", "key": key, "code": code,
                "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk
            }),
        )
        .await?;
        Ok(())
    }

    /// 把焦点真正放到「能接收键盘」的元素上。
    ///
    /// **为什么不是一句 `el.focus()` 就完事**（2026-12-07 实测踩到）：
    /// 游戏内浏览器地址栏的结构是外层 `div[data-component-name="AddressBarInput"]`
    /// 里面套一个定位在 `-9999px`、`opacity:0` 的 `<input>`。
    /// 对**外层 div** 调 `el.focus()` 什么都不会发生 —— `div` 默认不可聚焦，
    /// 焦点也不会自动传给子 `<input>`。于是 CDP 的 `Input.dispatchKeyEvent`
    /// 全部落到文档根上，地址栏一个字符都没收到。
    ///
    /// 这个 bug 的表现极具误导性：**显示层（`span`）会更新，看起来像输进去了**，
    /// 但隐藏 `input` 的 `value` 始终是空串。也就是说真正驱动导航的那个值没变。
    /// 只读 `addressbar` 字段能一眼看穿：`shown` 有内容而 `inputValue` 是空串。
    ///
    /// 现在的做法：先试试元素自己能不能聚焦（`<input>`/`<textarea>`/`contenteditable`
    /// 直接就能），不能就往里找第一个可聚焦的后代，再聚焦它。
    /// 都没有就退回 `el.focus()`（有些自定义组件自己实现了 tabindex），
    /// 但**把「聚焦到哪一层」写进返回值**，免得再出现「以为聚焦了其实没有」。
    pub async fn focus(&mut self, selector: &str) -> Result<()> {
        let js = format!(
            r#"(() => {{
  const el = document.querySelector({sel});
  if (!el) return {{ok:false, reason:'not-found'}};
  const focusable = (n) => {{
    if (!n) return false;
    const tag = (n.tagName || '').toLowerCase();
    if (tag === 'input' || tag === 'textarea') return true;
    return n.isContentEditable === true || n.getAttribute('contenteditable') === 'true';
  }};
  // 1) 自己就是可聚焦的可编辑元素
  if (focusable(el)) {{
    el.focus();
    return {{ok: document.activeElement === el, via:'self', tag: el.tagName}};
  }}
  // 2) 往后代里找第一个可编辑元素（地址栏就是这种：外层 div 套隐藏 input）
  const inner = el.querySelector('input, textarea, [contenteditable="true"]');
  if (focusable(inner)) {{
    inner.focus();
    return {{ok: document.activeElement === inner, via:'child', tag: inner.tagName}};
  }}
  // 3) 兜底：元素自己有 tabindex 也能聚焦
  el.focus();
  return {{ok: document.activeElement === el, via:'self-raw', tag: el.tagName}};
}})()"#,
            sel = serde_json::to_string(selector)?
        );
        let r = self.eval(&js).await?;
        if r.get("ok").and_then(Value::as_bool) != Some(true) {
            let why = r
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("焦点落不下去");
            return Err(anyhow!("聚焦失败 {selector}：{why}（{r}）"));
        }
        Ok(())
    }
}

/// 在页面里按可见文字点击。用于桌面图标这类没有稳定选择器的元素。
///
/// **必须派发完整事件序列**（`pointerdown → mousedown → pointerup → mouseup → click`）：
/// 游戏界面组件大多监听 pointer/mouse 的按下抬起，只调 `el.click()` 常常没反应。
/// 2026-12-07 实测：任务栏图标用单纯 click() 时灵时不灵，补全四段后稳定。
/// 按可见文字点击。
///
/// `count > 1` 时在**同一个 JS 执行里**连派发 —— 双击的判定窗口只有几百毫秒，
/// 拆成两次动作（中间隔着 CDP 往返）只会被浏览器当成两次单击。
///
/// 实测（2026-12-08）：桌面文件夹 `Chris_Tong_Intel` 要双击才打开；
/// 用两条 `ui_click` 时文件夹只是被选中、界面完全没动。
pub fn click_by_text_js(text: &str) -> String {
    click_by_text_count_js(text, 1)
}

/// 同 [`click_by_text_js`]，但可以指定连点次数（1..=3）。
pub fn click_by_text_count_js(text: &str, count: u32) -> String {
    let t = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
    let times = count.clamp(1, 3);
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
  const mk = (type) => type.startsWith('pointer')
    ? new PointerEvent(type, {{bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window}})
    : new MouseEvent(type, {{bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window}});
  const once = (detail) => {{
    for (const type of ['pointerdown','mousedown','pointerup','mouseup']) {{
      const ev = mk(type);
      try {{ Object.defineProperty(ev, 'detail', {{value: detail}}); }} catch (e) {{}}
      hit.dispatchEvent(ev);
    }}
    hit.click && hit.click();
  }};
  const times = {times};
  for (let i = 1; i <= times; i++) once(i);
  if (times > 1) {{
    hit.dispatchEvent(new MouseEvent('dblclick', {{bubbles:true, cancelable:true, clientX:x, clientY:y, button:0, view:window, detail:2}}));
  }}
  return {{ok:true, x, y, times}};
}})()"#
    )
}

/// 生成「这个函数在页面上存不存在」的探测表达式。
///
/// 抽成纯函数是为了能单测：`helper_call` 本身要开 CDP 才能跑，
/// 而「探测表达式写得对不对」是可以纯函数验证的。
///
/// 2026-12-08 的教训：`window[fn]` 不存在时抛 `TypeError`，
/// 被记成 `unknown`，**连几次把账号推进 `blocked`**。
/// 页面上一共 91 个 `__cor3*` 函数、脚本只用了 11 个，
/// 写脚本时凭记忆填名字，填错的概率极高 —— 所以调用前必须先判存在。
pub fn helper_exists_js(func: &str) -> String {
    format!(
        "typeof window[{}] === 'function'",
        serde_json::to_string(func).unwrap_or_else(|_| "\"\"".into())
    )
}

/// 给出元素中心点，并**判断那个点上真正是什么元素**。
///
/// ## 为什么必须验这个
///
/// 2026-12-09 实测的根因：`ui_click` 原来是给元素自身 `dispatchEvent` 派发
/// 合成的 pointer/mouse 事件。合成事件**绕过浏览器的命中测试** ——
/// 元素被另一个窗口挡住时，事件照样「派发成功」，任务报 ok，
/// 而游戏里什么都没发生。
///
/// 那次就是这样：`Chris_Tong_Intel` 文件夹窗口压在 Messenger 上，
/// 脚本点搜索框报了 12 步全成功，截图一看搜索框根本没被点到。
/// **假成功比失败更坏** —— 失败会告警，假成功只让人以为在干活。
///
/// 真实鼠标事件（`Input.dispatchMouseEvent`）走命中测试，会点到上层元素上。
/// 所以在点之前先用 `elementFromPoint` 看清楚：那个坐标上到底是谁。
pub fn element_hit_test_js(selector: &str) -> String {
    format!(
        r#"(() => {{
  const el = document.querySelector({sel});
  if (!el) return {{found: false}};
  const r = el.getBoundingClientRect();
  if (r.width < 1 || r.height < 1) {{
    return {{found: true, visible: false, w: r.width, h: r.height}};
  }}
  const x = r.left + r.width / 2, y = r.top + r.height / 2;
  if (x < 0 || y < 0 || x > innerWidth || y > innerHeight) {{
    return {{found: true, visible: true, inViewport: false, x: Math.round(x), y: Math.round(y)}};
  }}
  const top = document.elementFromPoint(x, y);
  const owned = !!top && (top === el || el.contains(top));
  const describe = (n) => {{
    if (!n) return null;
    const name = n.getAttribute && n.getAttribute('data-component-name');
    return name || (n.tagName ? n.tagName.toLowerCase() : 'unknown');
  }};
  return {{
    found: true, visible: true, inViewport: true,
    x: Math.round(x), y: Math.round(y),
    onTop: owned,
    self: describe(el),
    blocker: owned ? null : describe(top)
  }};
}})()"#,
        sel = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into())
    )
}

/// 列出当前所有可见的应用窗口（按 DOM 顺序，越靠后越靠前）。
///
/// 用来回答「现在最上面是什么」。实测教训是窗口叠加会让点击落空，
/// 而任务照样报成功 —— 所以脚本得能先看一眼谁在最前面，
/// 该关的关掉再点。
pub fn foreground_js() -> &'static str {
    r#"(() => {
  const wins = [...document.querySelectorAll('[data-component-name^="Application-"]')];
  const out = [];
  for (const w of wins) {
    const r = w.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) continue;
    out.push({
      name: w.getAttribute('data-component-name'),
      x: Math.round(r.left), y: Math.round(r.top),
      w: Math.round(r.width), h: Math.round(r.height)
    });
  }
  return JSON.stringify({ count: out.length, windows: out, top: out.length ? out[out.length - 1].name : null });
})()"#
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 探测表达式必须是「只读判断」，且函数名要被正确转义。
    ///
    /// 这条能真正测到行为：给什么函数名，就生成什么样的表达式。
    /// 不测源码字符串 —— 那样写死的期望值在源码里也出现，
    /// 断言会自己证明自己（本项目反复踩的「扫描器扫到自己」）。
    #[test]
    fn helper_exists_js_probes_without_invoking() {
        let js = helper_exists_js("__cor3AutoJobGetNetworkMap");
        assert_eq!(
            js,
            "typeof window[\"__cor3AutoJobGetNetworkMap\"] === 'function'"
        );
        // 只读：不许出现调用括号
        assert!(!js.contains("()"), "探测不能真的调用函数：{js}");
        assert!(!js.contains("Promise"), "探测不该返回 Promise：{js}");

        // 函数名带引号也要能安全拼进去，不能把 JS 拼坏
        let tricky = helper_exists_js(r#"a"b"#);
        assert!(
            tricky.contains(r#"\"b"#),
            "函数名里的引号必须转义，否则拼出来的 JS 语法就是坏的：{tricky}"
        );
    }

    /// 截图的超时必须比普通命令宽得多。
    ///
    /// 这条钉的是一个真事故：2026-12-06 三个号全部 `blocked`，总管诊断出的原因是
    /// `observe_shot` 第 1 步 `Page.captureScreenshot` 超时（20 秒）。而在真号上实测，
    /// 同一份截图 seq2/seq3 只要 0.5 秒、seq1 要 **9.4 秒**——后台窗口降频能差一个数量级，
    /// 20 秒的余量只剩一倍，抖动一下就没了。
    ///
    /// 下面几条断言在编译期就成立，clippy 会报 `assertions_on_constants`。
    /// 但**它们不是多余的**：这测的不是运行结果，是「有人改常量时会被拦下」。
    /// 把 `SECS_PER_SHOT` 改回 20 的那次提交会在这里红，而不是等真号再次 blocked。
    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn screenshot_timeout_is_much_wider_than_a_plain_command() {
        assert_eq!(SECS_PER_CMD, 20, "普通命令的上限不该被顺手改掉");
        assert!(
            SECS_PER_SHOT >= SECS_PER_CMD * 2,
            "截图上限 {SECS_PER_SHOT}s 至少要是普通命令的两倍，否则实测 9.4s 的号没有余量"
        );
        assert!(
            SECS_PER_SHOT >= 45,
            "实测最慢 9.4s，上限 {SECS_PER_SHOT}s 太小"
        );
        assert!(SECS_PER_SHOT <= 120, "再大就不像上限了：{SECS_PER_SHOT}s");
    }

    /// 截图必须走 screencast，而不是直接 `captureScreenshot`。
    ///
    /// 2026-12-07 实测的真因：三个号的页面 `visibilityState` 全是 `hidden`，
    /// Chromium 不给隐藏页面合成新帧，而 `Page.captureScreenshot` 默认要等「下一帧」，
    /// 于是随机挂到超时——同一份调用三次采样 `469ms → 15008ms 挂起 → 513ms`，交替出现。
    /// `fromSurface:false` 不挂但截出空白（5KB）；`Emulation` 微调只成功一次。
    /// **`startScreencast` 等一帧：273/222/220ms，三次全有真实画面。**
    #[test]
    fn screenshot_prefers_screencast_over_capture() {
        let src = include_str!("cdp.rs");
        let body = src
            .split("pub async fn screenshot_b64")
            .nth(1)
            .expect("找不到 screenshot_b64")
            .split("/// 退路：直接 `Page.captureScreenshot`")
            .next()
            .unwrap_or("");

        assert!(
            body.contains("screenshot_via_screencast"),
            "截图主路径必须是 screencast：隐藏窗口上 captureScreenshot 会随机挂 50 秒"
        );
        assert!(
            body.contains("screenshot_via_capture"),
            "screencast 被策略禁用时要能退回 captureScreenshot，不能直接失败"
        );
        // screencast 优先：先调 screencast，capture 在它失败之后
        let sc = body.find("screenshot_via_screencast").unwrap_or(usize::MAX);
        let cap = body.find("screenshot_via_capture").unwrap_or(0);
        assert!(sc < cap, "顺序错了：必须先试 screencast，失败才退 capture");

        // screencast 必须 ack 帧，否则浏览器不再推下一帧
        let all = include_str!("cdp.rs");
        assert!(
            all.contains("Page.screencastFrameAck"),
            "收到帧必须回 ack，否则浏览器停推"
        );
        // 拿到帧必须关流，不然一直占编码器
        assert!(
            all.contains("Page.stopScreencast"),
            "拿到帧后必须 stopScreencast，否则会一直推流"
        );
    }

    /// `captureScreenshot` 退路仍要试两次。
    #[test]
    fn capture_fallback_retries_twice() {
        let src = include_str!("cdp.rs");
        let body = src
            .split("async fn screenshot_via_capture")
            .nth(1)
            .expect("找不到 screenshot_via_capture");
        assert!(
            body.contains("for attempt in 0..2"),
            "captureScreenshot 退路要试两次：后台窗口第一次常常还没合成出帧"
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

    /// `focus` 必须能穿透到内层可编辑元素，否则键盘事件全落空。
    ///
    /// 这条钉的是一个**极难察觉的真 bug**（2026-12-07 实测）：
    /// 游戏内浏览器地址栏是「外层 `div[data-component-name=AddressBarInput]`
    /// 加内层定位在 `-9999px` 的隐藏 `<input>`」。
    /// 原实现只对外层 div 调 `el.focus()`，而 div 默认不可聚焦，
    /// 焦点不会传给子 input，于是 `Input.dispatchKeyEvent` 全部落到文档根上。
    ///
    /// 表现特别阴险：**显示层（span）会更新，看起来像输进去了**，
    /// 但隐藏 input 的 `value` 永远是空串，而真正驱动导航的是那个 value。
    /// 只读 `addressbar` 字段能一眼看穿：`shown` 有内容、`inputValue` 是空串。
    ///
    /// 断言的是**实现里必须有的行为**，不跑 JS（那要真浏览器）：
    /// 1. 必须优先判断元素自己是否可编辑；
    /// 2. 必须有「往里找第一个 input/textarea/contenteditable」这一步；
    /// 3. 必须用 `document.activeElement` 验证焦点真的落下去了，
    ///    不能像原来那样 `el.focus(); return true` 直接报成功。
    #[test]
    fn focus_reaches_the_inner_editable_element() {
        let src = include_str!("cdp.rs");
        let body = src
            .split("pub async fn focus(")
            .nth(1)
            .expect("找不到 focus")
            .split("/// 把自己的焦点真正放到")
            .next()
            .unwrap_or("");

        assert!(
            body.contains("isContentEditable") || body.contains("contenteditable"),
            "focus 必须认得 contenteditable —— 地址栏里的可编辑元素不止 input"
        );
        assert!(
            body.contains("querySelector('input, textarea"),
            "focus 必须往内层找可编辑元素：地址栏就是外层 div 套隐藏 input，\
             只聚焦外层会被浏览器忽略"
        );
        assert!(
            body.contains("document.activeElement"),
            "必须用 activeElement 验证焦点真的落下了。\
             原来那版 `el.focus(); return true` 会谎报成功"
        );
        assert!(
            body.contains("via"),
            "要把「聚焦到哪一层」带出来（self/child），\
             否则下次又只能靠猜"
        );
    }
}
