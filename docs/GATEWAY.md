# 接网关（今晚）

## 现在的状态

- 服务器的总管（`planner.rs`）已经写好：调一个 OpenAI 兼容接口，让模型返回任务 JSON，
  经 `validate_task` 校验后入队。不合格的整批丢弃。
- 但 `COR3_PLANNER=off`，现在是调度器的六条固定工作流在派活，不经过模型。
- 网关还没跑：本机没有 Docker，没装 LiteLLM。

## 需要你给三样

| 项 | 说明 |
|---|---|
| 上游地址 | OpenAI 兼容的 base，形如 `https://xxx/v1`。你旧的中转（agentrouter 之类）也能直接用 |
| 上游 Key | 对应上游的密钥 |
| 模型名 | 要和上游 `/v1/models` 返回的一致，比如 `deepseek-v4-1-flash` |

## 我做的事（约 10 分钟）

1. `pip install litellm[proxy]`（清华源）
2. 写 `gateway/.env`：上游地址、Key、网关自己的 master key
3. 起网关：`litellm --config gateway/config.yaml --port 4000`
4. 验证：
   - `curl http://127.0.0.1:4000/v1/models` 只返回白名单里的模型
   - 发一条 chat 请求，确认能通、有回包
   - 故意的超长输入应当被网关拒绝
5. 服务器侧：`COR3_GATEWAY_URL=http://127.0.0.1:4000/v1`、`COR3_GATEWAY_TOKEN=<master key>`、
   `COR3_PLANNER=on`、`COR3_PLANNER_INTERVAL_SECS=1800`
6. 观察第一轮：看 `server.log` 里"总管运行结束"的返回、任务是否合法、有没有被护栏拒绝

## 白名单、预算、长度上限在哪

全在 `gateway/config.yaml`：

- `model_list`：只有列在这里的模型名能用
- `litellm_settings.max_budget` + `budget_duration`：预算上限
- `model_info.max_input_tokens`：单次输入上限（超过直接拒绝，不自动压缩）

服务器代码里一行网关逻辑都没有，换上游只改这个文件。

## 总管现在能做什么、不能做什么

**能**：读六个账号的余额、名望、进度、最近任务结果，决定该跑哪个 playbook，产出任务 JSON。

**不能**：执行任何动作。它只能引用 `playbooks/` 里的脚本，或者调度器那六种工作流。
动作表是封闭的 11 种，`restore` 和任何刷新/导航在服务器和节点两层都会被拒。

**第一版先只让它做一件事**：每 30 分钟看一遍六个号，判断谁该跑 `daily-ops`、谁该跑
`valuable-sell`、谁卡住了需要换方法，产出的任务和调度器的固定工作流并存。
跑顺了再让它接管主线。

## 实测记录（2026-12-03 08:55）

- `litellm[proxy]` 已装（清华源没有这个包，用官方 PyPI）
- 网关跑在 `127.0.0.1:4000`，`/v1/models` 只返回 `deepseek-v4-1-flash`、`glm-5-3`，无 key 返回 401
- **预算这块有个坑**：`litellm_settings.max_budget` 必须有 PostgreSQL 才生效，
  给 sqlite 会直接报 `DATABASE_URL uses unsupported scheme 'sqlite'` 并退出。
  为了一条预算装 PG 不划算，所以钱改在服务器侧管：
  `crates/server/src/planner.rs` 有调用次数闸，默认每天 48 次，
  用 `COR3_PLANNER_DAILY_LIMIT` 调。网关层保留每个模型的 `rpm` 限制。
