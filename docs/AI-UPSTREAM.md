# 总管用哪个模型：**opencode 自己的聚合路由**

> 2026-12-08 用户明确纠正过一次，这里写死，别再搞混。

## 决定

总管的模型请求**走 opencode 的聚合路由**，不经过 LiteLLM 网关。

| 项 | 值 |
|---|---|
| 上游地址 | `http://127.0.0.1:18736/v1` |
| 模型名 | `aggregate/deepseek-v4-1-flash` |
| Key | opencode 聚合路由的 key（与 `gateway\.env` 里的 `COR3_UPSTREAM_KEY` 同一个） |
| 客户端 | **仍然是 `crates/server/src/llm.rs`** |

## 用户原话（2026-12-08）

> 我说的是 ai 用的 token 用你现在用的这个 opencode 下面的聚合路由 deepseek4.1，不是网关

> 经过 llm 啊！我的意思是 token 来源！

**两条要点，都不能搞错：**

1. **token 的来源**是 opencode 聚合路由（`aggregate/deepseek-v4-1-flash`）。
   不是 LiteLLM 的 `deepseek-v4-1-flash`，不是别家 key。

2. **请求仍然经过 `llm.rs`**。
   改的是「往哪儿发、用哪个 key、报什么模型名」，
   不是「绕过项目自己的 LLM 客户端直接裸调 HTTP」。
   `llm.rs` 本来就是标准 OpenAI 兼容客户端，一行代码都不用改。

## 为什么 18736 能用

`18736` 是 `opencode-cli.exe` 进程自己在监听的端口，
它对外提供 OpenAI 兼容接口（`/v1/models` 返回 236 个模型，
其中就有 `aggregate/deepseek-v4-1-flash`），鉴权是 Bearer key。

2026-12-08 实测：

```
POST http://127.0.0.1:18736/v1/chat/completions
model = aggregate/deepseek-v4-1-flash
→ 200，正常返回
```

无 key 请求 `/v1/models` → 401，说明鉴权是真的开着。

## 为什么不再用 4000（LiteLLM）

`4000` 是我们自己维护的一层 LiteLLM。它唯一的作用是把上游包一层白名单/预算，
而：

- opencode 聚合路由**已经在跑**（opencode 在跑它就在跑），不额外占资源；
- 它自己持有各账号凭证、自己做账号间故障切换；
- LiteLLM 的 `max_budget` 需要 PostgreSQL，本项目没接数据库，
  **所以网关层预算根本不会拦人**，真正管钱的是 `planner.rs` 的每日调用闸。

**结论：留着 4000 只是一层会挂的空壳。去掉它，少一个能坏的东西。**

## 环境变量怎么设

```bat
set COR3_GATEWAY_URL=http://127.0.0.1:18736/v1
set COR3_MODEL=aggregate/deepseek-v4-1-flash
set COR3_GATEWAY_TOKEN=<opencode 聚合路由的 key>
```

`start-all.cmd` 已经这么配了，key 从 `gateway\.env` 的 `COR3_UPSTREAM_KEY` 读，
**不写死在脚本里**（`.cmd` 会被拷贝和提交）。

## 主模型被限流时：自动换便宜的模型（2026-12-13 加）

### 为什么要它

2026-12-13 `aggregate/deepseek-v4-1-flash` 的上游 trae 被限流，
网关一路返回 502：

```text
网关返回 502 Bad Gateway：aggregate: trae（deepseek-v4.1-flash）上游失败：
trae: We're sorry, your requests have exceeded the rate limit. (code=4011)
```

**总管连败 96 次，整个 6 小时观测窗口里一次都没成功。**
固定工作流照跑，但没有新任务 —— 面板上只有「总管」那一格在报连败。

等限流过去不是代码能做的事；换个便宜的模型继续跑是。

### 备用链是哪三个

**探测过 31 个 `aggregate/*` 候选，只有三个真能出活：**

```text
aggregate/minimax-m3-1-flash   200   2602ms   合法 JSON
aggregate/minimax-m4           200    966ms   合法 JSON
aggregate/auto                 200   5206ms   合法 JSON
```

其余 28 个全是 502，分两类：

- 「当前没有任何可用候选」—— 渠道被关或没参与轮换（20 个）
- 「上游限流 / 套餐不含」—— 账号侧问题（8 个）

**都试过一轮，不是照着模型清单猜的。** 清单上有 236 个模型，
能用的只有 3 个：光看清单会以为降级链随便写。

### 怎么配

```bat
REM 不设 = 用默认链（上面三个）
REM 换一批候选：
set COR3_MODEL_FALLBACKS=aggregate/minimax-m3-1-flash,aggregate/minimax-m4
REM 彻底关掉降级（主模型挂了就让总管失败，不悄悄换模型）：
set COR3_MODEL_FALLBACKS=off
```

**默认链写进代码里是故意的。** 放成「必须配环境变量才有」等于默认没有 ——
忘配一次，主模型一限流系统就整个停摆，而面板上只显示「总管连败」。

### 两种失败，两种处置

| 失败 | 处置 | 为什么 |
|---|---|---|
| 截断（`finish_reason=length`） | 翻倍 `max_tokens` 重试，**不换模型** | 换模型解决不了「提示词太长」 |
| 上游不可用（502/429/限流） | 换下一个模型 | 同一个模型再试还是同样的 502 |
| 认不出原因的失败 | 原样失败，**不换模型** | 乱换会把「真正的 bug」伪装成「模型不可用」 |

认错一个就是白试：把截断当成上游问题会换到一个同样截断的模型；
把 502 当成截断会翻倍三次再撞同一个墙。

### 冷却

一个模型失败后进 600 秒冷却期，期间直接跳过。
限流是几分钟到几十分钟的窗口，冷却期内再试只会白等一个 `timeout(180)`。
实测 deepseek 那一侧限流持续了整整 6 小时 —— 冷却表把
「每轮都先撞一次墙」变成「直接跳过它」。

### 额度

**每一次真发出去的请求都记额度**，包括换模型的重试。
不记的话备用链就是绕过每日额度闸的后门。

### 面板上能看出来

备用模型和主模型不是一个，输出风格会变。所以面板必须说出「现在是谁在管」：

- 顶栏那格：`总管 正常（备用 aggregate/minimax-m3-1-flash）`
- 「AI 推主线」区：`模型 xxx（主模型不可用，换的备用）`

不显示的话，「总管 正常」四个字就是假话 —— 看的人以为还是主模型。

### 守卫

- `crates/server/src/llm.rs` 的单测：判定两类失败、解析备用链、冷却窗口
- `crates/server/tests/model_fallback.rs`：起一个假网关真跑一遍
  （换模型、冷却跳过、截断不换、认不出不换、每次请求都记账、全链失败报清）


## 一个必须注意的坑

PowerShell 用 `ConvertTo-Json` 传中文给这个接口时，
中文会变成 `?`（控制台按 GBK 编码发出去）。
这是**调用方编码问题，不是接口问题** ——
Rust 的 `llm.rs` 用 `reqwest` 直接发 UTF-8 JSON，没有这个问题。

排查时不要因为看到乱码就怀疑上游坏了。

## 验收方式

```bash
# 1) 模型清单里要有这个名字
curl -s -H "Authorization: Bearer $KEY" http://127.0.0.1:18736/v1/models | grep aggregate/deepseek-v4-1-flash

# 2) 真发一次
curl -s -H "Authorization: Bearer $KEY" -H "Content-Type: application/json" \
  -d '{"model":"aggregate/deepseek-v4-1-flash","messages":[{"role":"user","content":"ping"}]}' \
  http://127.0.0.1:18736/v1/chat/completions

# 3) 服务器起来后，面板「总管」那格应显示「正常」，不是「连续 N 次失败」
```
