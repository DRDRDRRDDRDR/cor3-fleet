# 脚本库

脚本是一串动作，存放在本目录，文件名即脚本名。总管只能引用这里的脚本，不能执行目录外的任何东西。

## 现有脚本

| 脚本 | 做什么 | 写操作 | 备注 |
|---|---|---|---|
| `status-snapshot` | 读余额、截图、读页面进度与扩展状态 | 否 | 安全，可随时跑 |
| `daily-ops` | 终端 `daily` 打开每日任务，等待，前后各截一张图 | 是 | 还没接求解器，需要人工或后续版本补 |
| `market-refresh` | 刷新四个市场、列出可接委托；给了 `jobId` 时接着接单并完成 | 是（刷新；接单时改状态） | 不给 `jobId` 就只刷新，接单那几步自动跳过 |
| `valuable-sell` | 扫值钱文件与日志、列出可卖、批量卖、前后读余额 | 是 | 卖货会改变账号状态 |
| `expedition-collect` | 拉远征与佣兵列表、一键收取 | 是 | 收取不改风险 |

## 函数名需要现场核实

下面这些 `__cor3*` 函数名来自旧项目的交接文档，没有在当前游戏版本上逐个验证。第一次在真实环境跑之前，先用 `observe_page` 的 `functions` 字段（或页面的 `Object.keys(window).filter(k => /cor3/i.test(k))`）导出一次完整清单，逐一对照：

- `__cor3RefreshAllMarketsSequential`
- `__cor3AutoJobGetMarketOptions`
- `__cor3AutoJobTake`（参数按位置传单号，`args: ["${jobId}"]`）
- `__cor3AutoJobComplete`（同上）
- `__cor3ValuableFileSearch`
- `__cor3ValuableLogSearch`
- `__cor3ValuableGetSellableItems`
- `__cor3ValuableSellItems`
- `__cor3RequestExpeditions`
- `__cor3RequestMercenaries`
- `__cor3CollectAll`

某个名字对不上，改对应 JSON 里的 `fn` 即可，不用改代码。函数名不存在时，`helper_call` 会在页面里报错，任务按 `unknown` 结束，不会被当成成功。

## 改完怎么确认没写坏

```bash
cor3-node --check node.json     # 不开浏览器，只把 playbookDir 里的脚本过一遍
cargo test playbooks            # 仓库里这两条：脚本库解析 + 目录扫描
```

`--check` 会打「脚本目录 N 个脚本通过」；有问题的逐条点名，例如
`[fail] 脚本 danger.json  第 0 步：终端命令被禁止：restore`。节点执行器跑脚本前用的是同一个校验函数，
所以自检绿了、跑起来也不会因为脚本本身被拦。

文件名必须落在 `playbookDir` 里、扩展名必须是 `.json`——执行器拼的是 `<名字>.json`，
放成 `.yaml` 只会被服务器列进名字清单、节点读不到（`--check` 会对这种文件报 `[warn]`）。

## 写脚本的规矩

1. 只允许动作表里的动作（见 `schemas/action.schema.json`）。
2. 开头先 `observe_status`，结尾再 `observe_status`，这样账本能算出这次操作的净收益。
3. 关键步骤后加 `observe_shot`，出问题时有图可查。
4. 不要放 `terminal_cmd: restore`，服务端和节点都会拒。
5. 需要参数的步骤（例如接哪一单）用 `helper_call` 的 `args`，由总管在任务里填，不要把具体单号写死在脚本里。

## 参数怎么传

脚本里用 `${名字}` 占位，调用时由总管填：

```json
{"do": "playbook", "name": "market-refresh", "args": {"jobId": "JOB-1234"}}
```

- 整串就是一个占位符（`"${jobId}"`）→ 原样取参数值，数字还是数字、数组还是数组；
- 占位符夹在文字里（`"接 ${jobId} 这一单"`）→ 按文字拼接；
- **参数没给 → 这一步整步跳过**，不会把 `${jobId}` 当文字打进页面。
  所以 `market-refresh` 不给 `jobId` 就是纯刷新，给了就顺带接单并完成，不用维护两份脚本。

同一个脚本里所有步骤都被跳过时，任务按失败结束，不会假成功。
