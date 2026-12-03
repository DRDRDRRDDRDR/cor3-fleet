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
6. 观察第一轮：看 `logs/server-YYYYMMDD.log` 里"总管运行结束"的返回、任务是否合法、有没有被护栏拒绝

## 白名单、预算、长度上限在哪

全在 `gateway/config.yaml`：

- `model_list`：只有列在这里的模型名能用
- `litellm_settings.max_budget` + `budget_duration`：预算上限
- `model_info.max_input_tokens`：单次输入上限（超过直接拒绝，不自动压缩）

服务器代码里一行网关逻辑都没有，换上游只改这个文件。

## 同名两条上游：换上游不换模型

`model_list` 里 `deepseek-v4-1-flash` 出现两次，`model_name` 逐字相同，只有 `api_base` / `api_key`
指向不同上游（`COR3_UPSTREAM_BASE` / `COR3_UPSTREAM_BASE_FALLBACK`）。LiteLLM 的 router 把它当成
同一个模型的两个 deployment：`simple-shuffle` 分流，失败按 `num_retries` 重试到另一个 deployment，
连续失败 `allowed_fails` 次后进入 `cooldown_time` 冷却。

**白名单、预算、上下文上限仍按 `model_name` 生效**，换的是上游不是模型：

- `/v1/models` 还是只返回一个 `deepseek-v4-1-flash`，服务器 `COR3_MODEL` 不用改；
- 预算闸在 `crates/server/src/planner.rs`（`COR3_PLANNER_DAILY_LIMIT`，按次计数），切上游不翻倍；
- `rpm` 是每条上游各自的（主 120、备 60），不是合并值；
- 两条的 `model_info` 要写一样，否则同一个模型会有两套上限。

反过来说，**别用新名字配 fallback**（`deepseek-v4-1-flash-backup`）：那是第二个模型，
白名单、上限、预算口径全要分两套，服务器还得改模型名才用得上。
`crates/server/tests/gateway_config.rs` 守着这条，也守着「不许在仓库里写死密钥」。

### 演练：把主上游打死，确认它真的切了

不碰真实上游也能验：把主上游指到一个没人监听的端口，等同于「主上游连接被拒」。

1. 先确认现在是好的：

   ```bash
   curl -s http://127.0.0.1:4000/v1/chat/completions \
     -H "Authorization: Bearer $COR3_GATEWAY_MASTER_KEY" -H "Content-Type: application/json" \
     -d '{"model":"deepseek-v4-1-flash","messages":[{"role":"user","content":"ping"}]}' | head -c 300
   ```

   应当拿到 `choices[0].message.content`。

2. 打死主上游：`gateway/.env` 里把 `COR3_UPSTREAM_BASE` 改成 `http://127.0.0.1:9/v1`，重启网关
   （`docker compose restart gateway` 或重跑 `litellm --config ...`）。

3. 再发同一条请求。**期望**：仍然 200 且有内容。网关日志里能看到主上游连接失败、随后换 deployment 成功
   ——具体日志字样随 LiteLLM 版本变，**待现场核实**，认「失败 + 紧接着成功」这个顺序即可。

4. 连发 3–4 次：不是偶尔蒙对。主上游冷却 30 秒后会被放回来试探，日志里应出现「试探→失败→再冷却」的循环，
   期间请求仍全部成功。

5. 反证：把 `COR3_UPSTREAM_BASE` 与 `COR3_UPSTREAM_BASE_FALLBACK` **都**指到死端口，重启后再发，
   应当拿到 5xx / 连接错误——说明步骤 3 的成功不是「什么都能返回 200」的假象。

6. 改回来重启，再发一次，确认回到正常；`gateway/.env` 不要提交。

演练只动本地 `.env`，不动仓库里的 YAML：YAML 里写的是 `os.environ/...` 引用，
密钥与地址永远不进版本库。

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
