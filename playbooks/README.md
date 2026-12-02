# 脚本库

脚本是一串动作，存放在本目录，文件名即脚本名。总管只能引用这里的脚本，不能执行目录外的任何东西。

## 现有脚本

| 脚本 | 做什么 | 写操作 | 备注 |
|---|---|---|---|
| `status-snapshot` | 读余额、截图、读页面进度与扩展状态 | 否 | 安全，可随时跑 |
| `daily-ops` | 终端 `daily` 打开每日任务，等待，前后各截一张图 | 是 | 还没接求解器，需要人工或后续版本补 |
| `market-refresh` | 刷新四个市场、截图、列出可接委托 | 是（只刷新与读取） | 只读委托列表，不接单 |
| `valuable-sell` | 扫值钱文件与日志、列出可卖、批量卖、前后读余额 | 是 | 卖货会改变账号状态 |
| `expedition-collect` | 拉远征与佣兵列表、一键收取 | 是 | 收取不改风险 |

## 函数名需要现场核实

下面这些 `__cor3*` 函数名来自旧项目的交接文档，没有在当前游戏版本上逐个验证。第一次在真实环境跑之前，先用 `observe_page` 或页面的 `Object.keys(window).filter(k=>k.startsWith('__cor3'))` 导出一次完整清单，逐一对照：

- `__cor3RefreshAllMarketsSequential`
- `__cor3AutoJobGetMarketOptions`
- `__cor3ValuableFileSearch`
- `__cor3ValuableLogSearch`
- `__cor3ValuableGetSellableItems`
- `__cor3ValuableSellItems`
- `__cor3RequestExpeditions`
- `__cor3RequestMercenaries`
- `__cor3CollectAll`

某个名字对不上，改对应 JSON 里的 `fn` 即可，不用改代码。函数名不存在时，`helper_call` 会在页面里报错，任务按 `unknown` 结束，不会被当成成功。

## 写脚本的规矩

1. 只允许动作表里的动作（见 `schemas/action.schema.json`）。
2. 开头先 `observe_status`，结尾再 `observe_status`，这样账本能算出这次操作的净收益。
3. 关键步骤后加 `observe_shot`，出问题时有图可查。
4. 不要放 `terminal_cmd: restore`，服务端和节点都会拒。
5. 需要参数的步骤（例如接哪一单）用 `helper_call` 的 `args`，由总管在任务里填，不要把具体单号写死在脚本里。
