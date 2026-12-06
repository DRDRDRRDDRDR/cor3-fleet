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

下面这些名字**已于 2026-12-06 在 seq1 真号页面上核对过**：11 个名字全部存在，签名与参数如下。
（认证方式：CDP 连 `os.cor3.gg`，`Object.keys(window).filter(k=>k.startsWith('__cor3'))` 导出 94 个名字，
再 `String(fn)` 读每个函数的形参表。）

| 函数 | 真实签名 | 用在哪个脚本 |
|---|---|---|
| `__cor3RefreshAllMarketsSequential` | `(callback, opts)` 都可省 | `market-refresh-steps` |
| `__cor3AutoJobGetMarketOptions` | `(marketId)` **必需** | `market-refresh-steps` |
| `__cor3AutoJobTake` | `(marketId, jobId)` **两个都必需** | `market-refresh-steps` |
| `__cor3AutoJobComplete` | `(marketId, jobId)` **两个都必需** | `market-refresh-steps` |
| `__cor3ValuableFileSearch` | `(serverId)` **必需** | `valuable-sell-steps` |
| `__cor3ValuableLogSearch` | `(serverId)` **必需** | `valuable-sell-steps` |
| `__cor3ValuableGetSellableItems` | `(marketId)` **必需** | `valuable-sell-steps` |
| `__cor3ValuableSellItems` | `(marketId, items)` **两个都必需** | `valuable-sell-steps` |
| `__cor3CollectAll` | `(expeditionId)` **必需** | `expedition-collect-steps` |
| `__cor3RequestExpeditions` | `()` 无参 | `expedition-collect-steps` |
| `__cor3RequestMercenaries` | `(marketId, callback)` 都有内部兜底 | `expedition-collect-steps` |

### 核对时发现的三个真 bug（已修）

名字是对的，**参数形状几乎全错**——而少传参数不会报错：拼出来的 WS 消息只是缺一段，
服务端收到畸形帧静默丢弃，页面函数照样返回 `true`。于是任务记成 `done`，账本上一个数都没动。

1. `__cor3AutoJobTake` / `__cor3AutoJobComplete` 原本只传 `["${jobId}"]`：
   单号被塞进 `marketId` 的位置，`jobId` 是 `undefined`。
2. `__cor3ValuableFileSearch` / `__cor3ValuableLogSearch` / `__cor3ValuableGetSellableItems` /
   `__cor3ValuableSellItems` 原本全按无参调用：`serverId`、`marketId`、`items` 全是 `undefined`。
3. `__cor3CollectAll` 原本无参调用，但它是 `(expeditionId)`——**按 ID 收，不是「收全部」**，
   名字有误导性；传 `null` 会被拼成字符串 `"null"` 发出去。

`marketId` 是**类型定义 ID**，六个号同为 `019d3ea4-85bd-7389-904d-8f7c85841134`（2026-12-06 实测 seq1/seq3 一致）；
`serverId`、`items`、`expeditionId` 随账号/时刻变，脚本里用 `${serverId}` 之类占位，调用方不给就整步跳过。

### 为什么核对了名字还是留在 `pending`

**核对的是「名字与形状」，没核对「执行效果」。** 这三份脚本里有接单、卖货、收取这类写操作，
README 的硬约束是不对真实账号执行写操作。参数对不对可以只读地看一眼页面函数就断定，
但「这单接下去之后账本真的动了」必须真跑一次才知道。所以 `pending` 保留，
总管仍然不派——解禁条件从「名字没核」变成「**执行效果没验**」，要人在真号上手工下发一次确认。

### 新增的硬拦截

`Action::HELPER_MIN_ARGS` 记下这 9 个函数的必需位置参数个数，
`check_helper_args` 在**两处**拦：
- 脚本解析（`validate_playbook`）——`--check` 与节点执行器共用，部署时当场点名；
- 节点执行 `helper_call`——总管直接下发的任务不经过脚本解析，这是它唯一的防线。

不认识的新函数不拦，免得扩展加了函数反而被堵死。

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
