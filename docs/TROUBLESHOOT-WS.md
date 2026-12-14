# 节点接不上游戏时的排查顺序

2026-12-12 / 13 实测总结。**按这个顺序查，每一步都有判据，不要跳。**

> **2026-12-13 重要更正**
>
> 本文原先有一段结论说 seq2/seq4「收不到 network-map 回执」「渲染还在、逻辑已死」。
> **那两条都是错的。** 两个账号没有任何故障 —— Network Map 这个应用在它们的存档里
> 还没解锁。真因、判据与解锁链见文末「误判复盘」。
>
> 保留那段的过程记录，是为了下次别再走同一圈。

## 症状：任务报「没等到 WS 地图回执」

这是最常见的表现。它有四种完全不同的原因，必须先分辨：

1. 页面没进游戏（停在落地页/空白）
2. 扩展没注入（`__cor3AutoJob*` 函数不存在）
3. 扩展注入了但 WS 拦截层没跑起来（函数都在，但从不发消息）
4. **扩展和 WS 都正常，只是这个账号还没解锁要用的那个应用**

前三种是故障。第四种不是 —— 那是剧情进度，点多少下都不会有反应。
第 4 种判据在「误判复盘」一节，先看那里再动手。

## 第一步：确认页面在不在游戏里

```powershell
# A 机（BitBrowser 在本机）
$h = @{ "x-api-key" = (Get-Content "C:\Users\Administrator\.dsh\runtime-secrets\cor3-local\bitbrowser.key" -Raw).Trim() }
$body = @{ id = "<envId>" } | ConvertTo-Json -Compress
$ports = Invoke-RestMethod "http://127.0.0.1:54345/browser/ports" -Method Post -Headers $h -ContentType "application/json" -Body $body
$port = $ports.data."<envId>"
Invoke-RestMethod "http://127.0.0.1:$port/json/list" | Where-Object { $_.type -eq "page" }
```

**判据：`/browser/ports` 有端口 = 环境开着。** 不要信 `/browser/list` 的 status 字段，
也不要用 chrome 进程数判断（进程名是 `BitBrowser`）。

游戏是 SPA，**地址栏停在 `cor3.gg` 或 `os.cor3.gg` 都可能是正常在游戏里**。
真正的判据是页面上有没有 `FREEL_` 编号 —— 那是账号面板。

## 第二步：确认扩展注入了

```json
{"do":"observe_page","fields":["helper","functions"]}
```

- `helper` = `__cor3*` 函数的数量。正常 91~95 个。
- 少于 80 就是没注入，去查 BitBrowser 的扩展开关与 `content-early.js` 是否被拦。

## 第三步：确认 WS 拦截层真的跑起来了

```json
{"do":"observe_page","fields":["functions"]}
```

正常收过消息的页面会有这些（由 WS 回调写入）：

```
__cor3ServerTypeMap      ← 收到 network-map 数据后写的
__cor3HomeMarketCache    ← 收到 market 数据后写的
__cor3LastMarketId
__cor3LoadoutData
__cor3AntiAfkTimer
```

**注意：这几个键缺失不能直接判「WS 死了」。**

2026-12-13 实测：seq2 缺全部 5 个键，当时的结论是「从来没收到过任何 WS 消息」。
错。**游戏只在真正用到某个应用时才发起对应的请求**，应用没解锁就不会请求，
扩展也就没有东西可拦截。键缺失是「这个号还没走到那一步」的表现，
和「拦截层没启动」长得一模一样。

分清两者要看得是：

| 判据 | 说明 |
| --- | --- |
| `__cor3LoadoutData` 有没有 | loadout 是登录就会拉的，缺它才是真的收不到任何消息 |
| `__cor3LastMarketId` 有没有 | 同样的登录期数据 |
| `network-map` 类键 | **依赖剧情解锁，缺它不构成故障证据** |

加载器数据在、只是 network-map 与 market 类键缺 —— 大概率是第 4 种原因，
转到「误判复盘」看锁判据。

## 第四步：试刷新

```json
{"do":"reload_page","waitMs":28000}
```

`reload_page` 会回读 `FREEL_` 确认页面真的重新进游戏了。

**刷新对「扩展注入失败」有效，对「WS 拦截层没启动」无效，
对「应用没解锁」当然也无效** —— 后两者不是页面状态问题。

## 已知的假线索（不要浪费时间）

以下几条**看起来像原因，实际不是**：

| 现象 | 为什么不是原因 |
| --- | --- |
| `extension.present = false` | seq1 正常时也是 false，这个字段不可靠 |
| 页面上开着 Game Center 弹窗 | 弹窗在另一个渲染层，不影响 node 连的页面 |
| `__cor3ConsoleLogs` 里全是 market fetch timeout | 那是扩展在自动刷新市场，全部超时是结果不是原因 |
| URL 是 `cor3.gg` 而不是 `os.cor3.gg` | seq6 在 `cor3.gg` 上能正常干活 |
| 任务栏图标「全亮」 | 亮度判不出来。带锁的图标照样是亮的，只有结构里的锁节点能判 |
| `bearerToken` 长度/前缀不一致 | 实测两个坏号与正常号完全一致，都是 `len=328 head="Bearer e"` |

---

# 误判复盘：seq2 / seq4 的 Network Map 未解锁

2026-12-13。这段记录两个连续的错误结论，以及推翻它们的对照实验。

## 错误的结论是怎么来的

第一步错在把「`network-map` 回执缺失」当成 WS 故障。
于是刷新页面、重启 BitBrowser 环境、关重复标签页、对比扩展开关、
检查 msgpack codec —— 全在症状上打转。

第二次错得更远。发现连界面点击也没反应后，判成「渲染还在、逻辑已死」，
即整个游戏客户端的事件处理挂住了。这一步推理本身有漏洞：
**点击没反应也可能是「这个按钮在当前存档里本来就不接受点击」。**

还去读了扩展 service worker 的 `chrome.storage`，对比 `bearerToken`：

```text
seq1（正常）  sync: {present:false}
              local: {present:true, len:328, head:"Bearer e", jwtLike:false}
seq2（异常）  sync: {present:false}
              local: {present:true, len:328, head:"Bearer e", jwtLike:false}
```

完全一致。长度一样、前缀一样、都不是 JWT 形状。
**令牌这条线索从一开始就是死路**，两轮排查里有一整轮花在它上面。

诊断只需要「有没有 / 多长 / 前 8 位」，不需要看全文 —— 那是能拿去冒充账号的凭据。

## 推翻它的对照实验

同一份任务、同一套代码、三个账号，分别点两个图标：

| 账号 | 点 TERMINAL（无锁） | 点 NETWORK_MAP | `lockInside` |
| --- | --- | --- | --- |
| seq2 | ✅ 窗口打开 | ❌ 没反应 | 🔒 `true` |
| seq4 | ✅ 窗口打开 | ❌ 没反应 | 🔒 `true` |
| seq1 | — | — | 无锁 |

**同一个页面、同一个点击实现，点 TERMINAL 成功、点 NETWORK_MAP 失败。**
如果是「客户端逻辑已死」，两个都该失败。所以客户端是好的，点击逻辑也是好的。
差别只有一处：目标有没有锁。

截图在 `data/evidence/2026-12-13/`：

- `diag-seq2-142956.png`、`diag-seq4-142959.png`：任务栏上 NETWORK_MAP 图标
  右下角有一个小锁，TERMINAL 没有
- `msg-seq2-145310.png`：Messenger 里 Aurana 的最后一句停在
  「Go through all the files as thoroughly as possible, find his profile in
  the DATABASE, and check the link he left in one of the screenshots.
  Please contact me after you do all that.」
- `db-seq2-145758.png`：`CORIE 顾问 v143.01` 已可打开，命令为
  `PERSON [姓名] [姓]` / `WEBSITE [詢問]` / `DATE [詢問]`

seq1 的 Messenger 里则有这条，说明它已经走完了那一步：

```text
Draggable item NETWORK_MAP was dropped over droppable area NETWORK_MAP
```

## 判据：结构里的锁节点

`observe_page fields:["taskbar"]` 早就给出了这个字段：

```
lockInside  ← 锁节点在图标元素内部
lockNearby  ← 锁节点在父级/兄弟层，是独立浮层
```

两种都要查。实测不同应用的 DOM 结构不一样：Loadout / Stash 的锁在内部，
任务栏主项是外部浮层。只查一种会漏判一半。

选择器固定为：

```js
'[class*="lock" i],[data-component-name*="Lock"]'
```

用的是**结构**，不是坐标、不是颜色 —— 后两者会随分辨率与主题变。

## `ui_click` 现在会直接说出来

2026-12-13 起，命中测试新增 `locked` 字段，`ui_click` 在**发真实鼠标事件之前**
拦住带锁的目标，报错原文：

```text
点击失败 [data-component-name="TabBarItem-NETWORK_MAP"]：这个应用在游戏里还没解锁（任务栏图标带锁）。
锁是剧情状态，不是故障 —— 点了必然没反应，而且问题不在浏览器、不在扩展、不在点击逻辑。
要往前走剧情解锁它。查当前卡在剧情哪一步：
{"do":"observe_page","fields":["taskbar","text"]}
带锁的应用清单在 taskbar 的 lockInside 字段里。
```

改动之前，同样的动作报的是「点击之后没有生效：等 3 秒仍看得到 …」，
那句话把方向指向事件派发与渲染 —— 这正是上面那两轮误判的形状。

守卫测试在 `crates/server/tests/locked_app_click.rs`，
反证做过七种变异，除锚点没命中的四种外每种都让测试变红。

`optional` 不放宽带锁：`optional` 的语义是「目标不存在时跳过」，
锁是「存在、可见、但剧情没解锁它」，属于必须报出来的真实状态。

## ACT 3 解锁链

Network Map 是 ACT 3 由对话驱动的工具。seq2 / seq4 卡在同一个位置：

1. 读 `Chris_Tong_Intel` 里的 diary 与文件
2. Messenger 给 Aurana 发消息
3. 打开对话里提到的那份文件，点截图里的链接
   `https://cito16-storage.corie`
4. 回 Messenger 再联系 Aurana

第 3 步点完链接之后，Messenger 里才会出现把 NETWORK_MAP 拖入任务栏那一步。

CORIE 数据库在小游戏里已经可用，命令格式：

```text
PERSON [姓名] [姓]        → PERSON Christopher Tong
WEBSITE [詢問]           → 查域名归属
DATE [詢問]              → 查日期相关记录
```

输入框是 `div[role="textbox"]`，`nearText=TerminalLine`，size `479x58`，
当前值显示 `CORIE 顾问: $ `。不要用 styled-components 哈希类名做选择器，
那个 `div.go3392374533` 每次构建都会变。

## 2026-12-14 更新：seq2 已真的解锁，锁判据得到闭环验证

本文此前把 seq2 的 `NETWORK_MAP` 带锁判定为「剧情没走到」。
当天下午在 seq2 上把这一环走完了，**判定正确，解锁也确实发生了**。

实测证据链：

| 时刻 | 读数 |
|---|---|
| 解锁前 | `taskbar` 里 `NETWORK_MAP` 的 `lockInside=true lockNearby=true` |
| 走完 Aurana 对话 | 余额 3,600 → 5,600，对话中出现「I'm adding a NETWORK MAP」 |
| 点完最后一个选项 | `lockInside=false lockNearby=false` |
| 同步后 | 服务端 `/api/users/me` 的 `systemVersion` 从 3.01 变 **3.02** |

同一时刻 `EXPEDITIONS` 仍是 `lockInside=true lockNearby=true`，符合「3.03 才解锁」。
12 个任务栏项里只有它一个带锁，其余全 false —— 这说明锁字段有区分度，不是恒真。

补充两条容易踩的：

1. **`window.__cor3SystemVersion` 会滞后。** 它只是扩展在 WS 连上时写入的缓存。
   长连接被掐断过就不更新，读出来还是 3.01。判版本用 `/api/users/me`，或者 `Page.reload` 后再读。
2. **`ui_click` 打 CORIE 终端输入框会报 `ClickThroughBlocker`。** 这个报错是对的，
   不要绕过它 —— 直接 `ui_type selector=div[role="textbox"]`，它会自己聚焦内层 `<input>`。

完整链路见 `docs/MAINLINE-ACT3.md`。

## 现在该做什么

带锁 = 剧情没走到，不是故障。处置顺序：

1. `observe_page fields:["taskbar","messenger","text"]` 看当前对话停在哪
2. 按「ACT 3 解锁链」往前推一步
3. 推完再点应用，`ui_click` 的 `locked` 变 `false` 才算真的解锁

不要做的事：重建 BitBrowser 环境、重新登录、查令牌、重装扩展。
实测这些对带锁目标一个都不管用，而且重建环境会丢登录态。

---

## 顺带确认的事

- **B 机和 A 机的扩展版本一致**（manifest 1.7.0）。
- **B 机 `node.json` 的 `extensionDir` 是空**，A 机是 `C:/cor3-helper-dist`。
  这不影响运行（扩展是 BitBrowser 装的，不是节点装的），
  但空着意味着节点不会做扩展一致性维护。
- **B 机 `node.json` 的 server 指向 `114.28.145.65:27070`**，那**就是 A 机的公网地址**。
  不是另一个 server。`ipify` 报的 134.195.101.188 是代理出口，不是真入口。
