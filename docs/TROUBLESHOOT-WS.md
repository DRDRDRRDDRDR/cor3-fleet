# 节点接不上游戏时的排查顺序

2026-12-12 / 13 实测总结。**按这个顺序查，每一步都有判据，不要跳。**

## 症状：任务报「没等到 WS 地图回执」

这是最常见的表现。它有三种完全不同的原因，必须先分辨：

1. 页面没进游戏（停在落地页/空白）
2. 扩展没注入（`__cor3AutoJob*` 函数不存在）
3. **扩展注入了但 WS 拦截层没跑起来**（函数都在，但从不发消息）

前两种好查。第三种最难，判据见下文。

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
- `functions` 列出全部名字。

**如果 `helper` 是 0**：扩展没注入，检查 BitBrowser 该环境里扩展是否启用。

## 第三步：分辨「注入了但 WS 没跑」—— 这一步是关键

看扩展自己的日志：

```json
{"do":"observe_page","fields":["solverLog"]}
```

**判据：日志里应该有 `[COR3 Helper] Tracking WebSocket: wss://...` 这类行。**

没有 → WS 拦截层没启动。这就是「函数都在、但一个消息都收不到」的状态。

### 再确认一次：对比函数清单里的缓存键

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

**实测对比（2026-12-13）**：

```
seq1（正常）  95 个函数，含上面 5 个缓存键
seq2（坏的）  91 个函数，上面 5 个全缺，多一个 __cor3UsolMercFetchInProgress
```

缺 `__cor3ServerTypeMap` 就等于「从来没收到过任何 WS 消息」——
这是最硬的判据，比看日志还准。

## 第四步：试刷新

```json
{"do":"reload_page","waitMs":28000}
```

`reload_page` 会回读 `FREEL_` 确认页面真的重新进游戏了。

**刷新对「扩展注入失败」有效，对「WS 拦截层没启动」无效**
（实测 seq2 刷新后仍然收不到回执）。

## 已知的假线索（不要浪费时间）

以下几条**看起来像原因，实际不是**：

| 现象 | 为什么不是原因 |
| --- | --- |
| `extension.present = false` | seq1 正常时也是 false，这个字段不可靠 |
| 页面上开着 Game Center 弹窗 | 弹窗在另一个渲染层，不影响 node 连的页面 |
| `__cor3ConsoleLogs` 里全是 market fetch timeout | 那是扩展在自动刷新市场，全部超时正是 WS 断了的**结果**，不是原因 |
| URL 是 `cor3.gg` 而不是 `os.cor3.gg` | seq6 在 `cor3.gg` 上能正常干活 |

## 目前没解决的

**seq2 和 seq4 收不到 `network-map` 和 `market` 类回执，但能收到 `loadout`。**

### 实测证据（2026-12-13，两条独立验证）

```
页面状态：健康
  FREEL_01A1BB70-E26A / 余额 3,600 / [0/200] / 成就 [2/2]
  任务栏图标全亮，无弹窗

扩展状态：健康
  helper = 92 个 __cor3* 函数
  [COR3 Helper] Tracking WebSocket: wss://svc-corie.cor3.gg:443/socket.io/...
  [COR3 Helper] WS connected — scheduling initial data fetch

缓存键（关键判据）
  __cor3LoadoutData      ✅ 有  ← 收到过 loadout 事件
  __cor3ServerTypeMap    ❌ 缺  ← 从没收到 network-map 事件
  __cor3HomeMarketCache  ❌ 缺  ← 从没收到 market 事件
```

### 对比正常账号

```
seq1  loadout ✅  get.map ✅  ServerTypeMap ✅  MarketCache ✅
seq3  loadout ✅  get.map ✅
seq2  loadout ❌  get.map ❌  ServerTypeMap ❌  MarketCache ❌
seq4  loadout ❌  get.map ❌  ServerTypeMap ❌  MarketCache ❌
```

### 已经排除的

| 试过的 | 结果 |
| --- | --- |
| 刷新页面（reload_page，回读 FREEL 确认进游戏） | 无效 |
| 关掉 BitBrowser 环境再打开 | 无效 |
| 关掉重复的 cor3.gg 页面（只留 os.cor3.gg） | 无效 |
| 确认扩展版本一致（manifest 1.7.0） | 一致 |
| 确认 msgpack codec 就绪（`[COR3 Codec] notepack.io loaded`） | 就绪 |
| 检查扩展 `errors` 字段 | 空（扩展自己没报错） |
| 检查 `autoFinishAllJobs` 等开关（与正常号逐项对比） | 完全一致 |
| 清空队列、关掉调度器避免抢槽位 | 无效 |

### 关键补充：连界面点击都失效（2026-12-13 再测）

原以为只是 WS 请求的问题，实测发现更严重：

```json
{"do":"ui_click","selector":"[data-component-name=\"TabBarItem-NETWORK_MAP\"]",
 "verify":"[data-component-name=\"Application-NETWORK_MAP\"]"}
```

报：

> 点击 TabBarItem-NETWORK_MAP 之后没有生效：等 3 秒仍看得到
> Application-NETWORK_MAP（元素不存在）。

**所以不是「WS 请求超时」，是整个游戏客户端不响应交互。**

`ui_click` 走的是真实鼠标事件（`Input.dispatchMouseEvent`），
它失败了说明页面的事件处理已经挂住 —— 而截图能看到界面正常渲染。

这是「渲染还在、逻辑已死」的状态。扩展和脚本都无能为力。

### 令牌已排除（2026-12-13，最后一个客户端侧检查）

从扩展的 service worker 读 `chrome.storage`（页面上下文里没有 `chrome` 对象，
那是 isolated world，所以必须走 service worker）：

```json
{"do":"ext_trigger","kind":"ext_state"}   // 返回里带 token 字段
```

结果：

```text
seq1（正常）  sync: {present:false}
              local: {present:true, len:328, head:"Bearer e", jwtLike:false}
seq2（异常）  sync: {present:false}
              local: {present:true, len:328, head:"Bearer e", jwtLike:false}
```

**完全一致。** 长度一样、前缀一样、都不是 JWT 形状（是 `Bearer xxx` 格式）。

所以「令牌过期」这个假设被排除。

顺带说明为什么只给指纹不给值：那是能拿去冒充账号的凭据。
诊断只需要「有没有 / 多长 / 前 8 位」，不需要看全文。

### 剩下的可能（需要人决定）

1. **彻底重建环境。**
   `/browser/delete` 再重建，会丢登录态，要重新登游戏。
   这是唯一还能在客户端侧试的。

2. **BitBrowser 内核与游戏不兼容。**
   两个坏号在 node-a 和 node-b 上都有，排除了单机问题。
   但它们的共同点是**都是最近才重启过环境的**。




## 顺带确认的事

- **B 机和 A 机的扩展版本一致**（manifest 1.7.0）。
- **B 机 `node.json` 的 `extensionDir` 是空**，A 机是 `C:/cor3-helper-dist`。
  这不影响运行（扩展是 BitBrowser 装的，不是节点装的），
  但空着意味着节点不会做扩展一致性维护。
- **B 机 `node.json` 的 server 指向 `114.28.145.65:27070`**，那**就是 A 机的公网地址**。
  不是另一个 server。（`ipify` 报的 134.195.101.188 是代理出口，不是真入口。）
