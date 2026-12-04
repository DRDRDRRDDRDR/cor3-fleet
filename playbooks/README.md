# 脚本库

脚本是一串动作，存放在本目录，文件名即脚本名。总管只能引用这里的脚本，不能执行目录外的任何东西。

## 两种写法，分工不同

同一件事这里有两份脚本，名字差一个 `-steps`：

- **不带后缀**（`market-refresh`、`valuable-sell`、`expedition-collect`）：一个 `ext_trigger` 把活交给浏览器扩展里已经写好的工作流，扩展自己刷市场、挑单、接单、解任务。这是**现在真在跑的那一套**，在真号上验过（seq1 6,504→7,747 CR、seq3 6,799→7,863 CR）。
- **带 `-steps` 后缀**：自己一步一步调页面的 `__cor3*` 函数，能控制「先刷新、再把这一单接了、再接下一单」。好处是细，坏处是**这些函数名来自旧项目交接文档，没有在当前游戏版本上逐个核对过**，所以这几份都标着「待现场核实」，总管不会派它们。

## 现有脚本

| 脚本 | 做什么 | 写操作 | 谁在派 |
|---|---|---|---|
| `status-snapshot` | 读余额、截图、读页面进度与扩展状态 | 否 | 总管 |
| `keep-alive` | 调扩展的防挂机保活 | 否（只发心跳） | 总管 |
| `daily-ops` | 触发扩展的每日任务流程，等待，截图 | 是 | 总管 |
| `market-refresh` | 触发扩展刷新四个市场 | 是 | 总管 |
| `valuable-sell` | 触发扩展卖值钱物品 | 是 | 总管 |
| `expedition-collect` | 触发扩展收远征与佣兵 | 是 | 总管 |
| `market-refresh-steps` | 刷新市场 → 取可接单 → 接单 → 完成（不给 `jobId` 就只刷新） | 是 | **不派**，待现场核实 |
| `valuable-sell-steps` | 扫值钱文件与日志 → 取可卖清单 → 批量卖 | 是 | **不派**，待现场核实 |
| `expedition-collect-steps` | 请求远征 → 请求佣兵 → 一键收取 | 是 | **不派**，待现场核实 |

## 「待现场核实」是怎么表达的

JSON 没有注释，而这批脚本最需要写下来的恰恰是「这个函数名我没验过」。所以脚本文件除了裸动作数组，还可以写成对象：

```json
{
  "note": "写给人看的备注：从哪来、哪里不确定、启用前要做什么",
  "pending": ["__cor3ValuableSellItems"],
  "steps": [
    {"do": "observe_status"},
    {"do": "helper_call", "fn": "__cor3ValuableSellItems", "args": []}
  ]
}
```

裸数组（`[{...}, {...}]`）仍然照旧，等于「已核实、没有备注」。

`pending` 有两个后果，都是刻意的：

1. **服务器不把它列给总管**（`playbook_names_in` 只列 `pending` 为空的）。总管那边还有第二道：`accept` 会把模型返回的脚本名对着这份清单核一遍，编个名字或指到待核实的脚本都会被拒，`rejected` 里写明原因。
2. **`cor3-node --check` 会逐条点名**，连备注一起打出来：

```
[ok]   脚本目录                         9 个脚本通过，3 个待现场核实
[warn] 脚本 valuable-sell-steps      4 个函数名待现场核实：__cor3ValuableFileSearch、…
       备注：动作细版卖货：先扫值钱文件与日志、取可卖清单、再批量卖，前后各一个余额读数。…
       核实后从脚本的 pending 里删掉这些名字，总管才会派它
```

**为什么不直接删掉这几份？** 因为「细粒度控制」是明确想要的方向，只是不能在没核对过的函数名上开跑。留着它们并明确标出来，比让它们消失在某个文档的角落里强。

**`pending` 里不许挂幽灵。** 写了名字却没有一步在调用它，`--check` 与测试都会报错——那种备注会一直挂着，让整份脚本永远停在「待核实」，而没人看得出为什么。

### 怎么核实并解禁

1. 在一个真号上先跑 `status-snapshot`（只读），确认页面停在游戏里；
2. 用 `observe_page` 的 `functions` 字段，或直接在控制台 `Object.keys(window).filter(k => /cor3/i.test(k))` 导出一次完整清单；
3. 逐个对照 `pending` 里的名字与参数形状（`__cor3AutoJobTake` 是按位置传单号：`"args": ["${jobId}"]`）；
4. 对不上的改 `fn`，对得上的从 `pending` 删掉；
5. `cor3-node --check node.json` 再看一次——那个脚本不该再出现在 `[warn]` 里，服务器下一轮就会列给总管。

第一次想手工试跑某一单（**会真的动账号，自己确认清楚再发**）：

```bash
curl -X POST http://<服务器>:8421/api/admin/tasks \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" -H "Content-Type: application/json" \
  -d '{"id":"manual-1","requestKey":"seq1/manual/steps-1","account":"seq1","kind":"market",
       "actions":[{"do":"playbook","name":"market-refresh-steps","args":{"jobId":"FREEL_XXXX"}}]}'
```

手工下发不经过总管那份清单，所以待核实的脚本也跑得起来——这是有意的：核实只能人来做，而人需要一条能跑的路。

## 函数名清单

下面这些名字来自旧项目的交接文档，**没有在当前游戏版本上逐个验证**：

| 函数 | 用在哪个脚本 |
|---|---|
| `__cor3RefreshAllMarketsSequential` | `market-refresh-steps` |
| `__cor3AutoJobGetMarketOptions` | `market-refresh-steps` |
| `__cor3AutoJobTake`（参数按位置传单号） | `market-refresh-steps` |
| `__cor3AutoJobComplete`（同上） | `market-refresh-steps` |
| `__cor3ValuableFileSearch` | `valuable-sell-steps` |
| `__cor3ValuableLogSearch` | `valuable-sell-steps` |
| `__cor3ValuableGetSellableItems` | `valuable-sell-steps` |
| `__cor3ValuableSellItems` | `valuable-sell-steps` |
| `__cor3RequestExpeditions` | `expedition-collect-steps` |
| `__cor3RequestMercenaries` | `expedition-collect-steps` |
| `__cor3CollectAll` | `expedition-collect-steps` |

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
6. 没验过的函数名写进 `pending`，别默默当它能跑。

## 参数怎么传

脚本里用 `${名字}` 占位，调用时由总管填：

```json
{"do": "playbook", "name": "market-refresh", "args": {"jobId": "JOB-1234"}}
```

- 整串就是一个占位符（`"${jobId}"`）→ 原样取参数值，数字还是数字、数组还是数组；
- 占位符夹在文字里（`"接 ${jobId} 这一单"`）→ 按文字拼接；
- **参数没给 → 这一步整步跳过**，不会把 `${jobId}` 当文字打进页面。
  所以 `market-refresh` 不给 `jobId` 就是纯刷新，给了就顺带接单，不用维护两份脚本。

同一个脚本里所有步骤都被跳过时，任务按失败结束，不会假成功。
