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
