# cor3-fleet

六个 COR3 账号的自动化系统：**网关 + 总管在一台服务器上，指纹浏览器分散在其它机器上，由服务器管理的独立软件操作。**

节点与服务器是 Rust；网关用现成的 LiteLLM，配置是一份 YAML。没有 Agent 宿主，没有子会话，模型不碰键盘。

## 结构

```
crates/
  common/    共用的数据结构与护栏规则（纯逻辑，可单测）
  logs/      日志落文件：每天一个、自动轮转与过期清理（服务器与节点共用）
  server/    服务器程序：状态库、任务队列、总管、只读面板
  node/      节点：连接服务器，操作本机指纹浏览器，护栏 + 执行器
gateway/     网关：LiteLLM 的 config.yaml 与 compose 文件
schemas/     任务、动作、总管输出的 JSON Schema
playbooks/   已审核的脚本（动作序列）
docs/        交接文档：复盘与游戏知识
```

## 已实现

| 部分 | 状态 |
|---|---|
| 动作表与任务校验 | 完成，31 项测试（含 2 项端到端） |
| 护栏 G1–G9 | 完成，每条一个测试 |
| 网关 | 用 LiteLLM，`gateway/config.yaml` 里配白名单、预算、速率、上下文上限；同一 `model_name` 两条上游 = 自动故障切换（换上游不换模型，见下） |
| 服务器：注册、长连接、心跳、任务领取、回执、账本、事件、暂停、G9 自动 blocked | 完成 |
| 总管：组装输入、调模型、校验输出、入队 | 完成 |
| 节点：指纹浏览器接口、CDP、执行器 | 完成 |
| 扩展桥：写 `chrome.storage.sync` 开关、回读校验、检查并按需注册定时器、30 分钟维持 | 完成 |
| 回执落盘与断线补发 | 完成（`spool/`，服务器 ack 后删除） |
| 严重护栏事件后停止领任务 | 完成（节点 halted + 服务器全局暂停，双重） |
| Windows 服务安装脚本 | 完成（`scripts/install-service.ps1`） |
| 面板 | 完成，只读，含全局暂停横幅与需填理由的恢复；每账号显示今日收益与最近任务 |
| 工作流统计 | 完成：`/api/admin/overview` 的 `workflows` 给每个账号 × 每条工作流的次数、成功率、平均耗时；撤销不算分母，跑过 3 次一次没成标「空转」；面板按问题优先级排序 |
| 空转自动停发 | 完成：同一账号 × 工作流最近连续 3 条没成就本轮不发（`workflow.stalled` 事件每工作流每天一条），`overview.stalled` 进面板黄色横幅与「已停发」标注，成一次自动恢复 |
| 总管健康度 | 完成：总管失败写 `planner.failed`（头三次每轮一条、之后每小时一条，详情始终带 `streak`），`overview.planner` 给连败数、最近错误、今日额度；连败 2 次面板挂橙色横幅并给 `curl /v1/models` 自查命令；暂停与额度用完的跳过不算失败 |
| 暂停语义 | 完成：暂停时不派活、队列就地作废；恢复只按当前时间槽发，不补跑暂停期间积压 |
| 历史裁剪 | 完成：每小时裁一次任务与账本（`COR3_KEEP_DAYS` 默认 14 天、`COR3_KEEP_TASKS` 默认 3000 条），今日账本与每账号最新结果永不裁剪 |
| 脚本库 | 6 个：状态快照、每日任务、市场刷新、卖货、远征收取、保活；`${参数}` 由任务填，缺参的步骤自动跳过；执行/跳过步数写进回执；`playbooks/README.md` 标出待现场核实的函数名 |
| 脚本名口径 | 完成：服务器列给总管的脚本名与节点能跑的一组，只认 `.json`（`cor3_common::playbook_stem`）；节点按名字在目录里找文件而不是拼路径，名字带 `../` 也出不了脚本目录 |
| 节点自检 | `cor3-node --check node.json`：不开浏览器，检查配置、密钥、目录、服务器端口、令牌，报出 spool 里待补发的回执条数，并把 `playbookDir` 里每个脚本按动作表验一遍（少拷/写坏/`restore` 当场点名；非 `.json` 只提示不算失败） |
| 状态文件损坏 | 完成：每次读得动就留一份 `<原名>.prev.json`（可回退）；读不出来时把原件挪成 `<原名>.bad-<时间>`、打 error 日志、落 `state.recovered` 事件（带错误原文、备份路径、可回退的那份与其时间），再以空状态启动；字段不全（老版本写的）按默认值补齐，不算损坏 |
| 日志落文件 | 完成：stdout 之外再写 `logs/server-YYYYMMDD.log`（节点是 `node-YYYYMMDD.log`），每天一个、跨天自动换、留 7 天；`COR3_LOG_DIR=off` 可关；写不进去只影响文件那一份、不拦启动；`--check` 报「日志目录可写」 |
| 面板看日志 | 完成：`GET /api/admin/log`（管理员令牌）返回当天 `server-YYYYMMDD.log` 末 N 行，面板底部可折叠；文件名由服务器拼、`date` 只认 8 位数字，路径穿越没有入口；大文件只读末尾 256 KiB；`COR3_LOG_DIR=off` 时明说「只能看 stdout」；另有 `GET /api/admin/logs` 列出 `logs/` 里现成有哪几天（日期+大小、倒序、不读内容），面板日期改成下拉、今天有就默认今天否则选有日志的最新一天，可勾「只看 WARN/ERROR」（前端过滤，不重新请求） |
| 部署演练 | 完成：README 按「网关 → 服务器 → 节点」排好顺序并给三段各自的「起完必须看到」；三个密钥（master_key / 管理员令牌 / 注册码）的参数对照表写在同一处，附「串了的表现」；`docs/DEPLOY.md` 补服务器 17 个环境变量的默认值与说明、21 项核对清单、Windows 生成令牌写法；演练默认 `COR3_SCHEDULER=off`（否则账号一上线就派卖货） |
| 脚本跳过汇总 | 完成：`/api/admin/overview` 的 `playbooks` 按脚本名累计执行次数、走了几步、跳过几步与跳过比例（跳过 = `${参数}` 没填上、那一步没执行，任务却仍是 `done`）；按跳过比例排序，`noSteps` 单独标「一步没跑」，`recentSkips` 点名最近三个任务；面板新增「脚本（跳过比例）」表，任务表的结果列直接标「跳过 N 步」 |
| 脚本连续跳过告警 | 完成：同一份脚本**连着 3 条任务**都在跳（或一步没跑）就落一条 `playbook.skipping` 事件（每脚本每天一条，去重照 `workflow.stalled`），`overview.playbooks.flagged` 给脚本名、连续条数、这几条一共跳了几步、覆盖哪些账号；面板黄色横幅点名脚本与「多半是总管没把 `${参数}` 填进 args」，脚本表里标红「连续 N 次在跳」；**只告警不改状态**——跳过不是失败 |
| 跳过的原因 | 完成：节点把每份脚本**实际收到的 args 快照**写进回执 `playbooks[].args`（`cor3_common::args_snapshot`：key 排序、字符串 64 字符/数组 4 项/对象 16 键封顶、密钥键与令牌形状的值打码），服务器落库前再压一次并带进 `recentSkips`；面板「最近跳过」直接写出这一轮的参数，并分开说「参数未记录（老回执）」/「没给 args」/具体值 |

## 测试

```bash
cargo test
```

155 项：动作与消息 6、脚本参数 4、参数快照 4、脚本校验 5、护栏 10、节点执行器 6、脚本目录扫描 4、回执暂存 1、节点配置示例 3、存储 45、总管解析 4、脚本库 3、调度器 6、面板 8、网关配置 7、日志 21、日志接口 5、日期参数 1、行尾守卫 2、硬规矩守卫 2、部署演练 6、端到端 2。

`cargo test` 现在零告警。清理时顺手关掉了两条「看着像留着、其实是后门」的死代码：
`BitBrowser::close`（唯一能关掉指纹浏览器环境的入口，没人调用，留着就等哪天有人顺手用）与
`link.rs` 里的 `busy` 标志（任务是在循环里 inline await 的，跑到任务时回不到判断点，所以它恒为假）。
`cor3-node --check` 还会多打一行「待补发回执 N 条」，断线补发有没有卡住一眼就能看出来。
其中 `gateway_config.rs` 七项守着「同名两条上游 = 换上游不换模型」：两条 deployment 的
`api_base` / `api_key` 必须指向不同上游且都是 `os.environ/...` 引用、两条上限必须写一样、
`num_retries` / `allowed_fails` / `cooldown_time` 必须生效、不许给备用上游另起名字、
README 与 `docs/GATEWAY.md` 必须写清预算口径，另有一项扫全仓文本文件抓字面密钥
（`sk-` 长串、GitHub 令牌），它还自带一个反证用例，确保扫描器不是永远返回空。

其中 `line_endings` 两项守换行符：`gitattributes_pins_lf_and_marks_binaries` 检查 `.gitattributes` 里还写着
`* text=auto eol=lf`、图片与 exe 被标成 `binary`；`tracked_text_files_use_lf` 会扫一遍全仓文本文件，
谁把 CRLF 提交进来就直接失败并列出文件名。

其中 `hard_rules` 两项守「绝不刷新 / 绝不导航 / 绝不关环境」：`node_never_navigates_reloads_or_closes_environments`
扫 `crates/node/src` 全部 `.rs`，出现 `Page.navigate`、`Page.reload`、`browser-close`
任何一处就失败并给出行号；另一项是反证，确保扫描器本身不是永远返回空。
这类调用是拼字符串发给 CDP 的，编译期没痕迹，只能按文本守——代价是注释里也不能写这几个词，
那正好当成红线提示。

其中 `stalled_*` / `stall_*` 四项守着空转判定：要连续三条失败才算、中间成过一次就清零、
撤销既不计也不打断、事件每账号每工作流每天只写一条；调度器那两项验证卡住的工作流被跳过、
别的工作流照发、修好之后下一轮自动恢复。

其中 `workflow_*` 四项守着工作流统计的口径：按账号分组不串行、撤销不算失败、
跑过三次一次没成才叫空转、任务 id 不合规时退回任务类型。

其中 `playbook_skips_*` / `playbook_rollup_*` 四项守着「跳过」的口径：按脚本名累计而不是按任务累计
（同一个脚本在一条任务里跑两次算两次）、没跑脚本的任务不凭空多一行、比例按
「跳过 / 总步数」算且高的排前面、0 走 0 跳标 `noSteps` 而不是 0%、今天的跳过数按本地零点分开算。
面板那一项守的不只是 `id="books"` 还在，还有「参数没对上」「一步没跑」两句人话和任务表上的跳过标记——
表在、字没了，等于这张表又回到要人自己猜。

其中 `skipping_*` / `a_clean_run_*` / `one_task_calling_*` / `skip_events_*` 五项守着「连续跳过」的口径：
两条不报、三条才报；中间成过一条就清零且只数最近三条；0 走 0 跳一起算且比例为 `null`；
一条任务里调同一脚本两次只算一轮（否则一步任务就能凑够「连续三条」）；
事件每脚本每天一条、换个脚本不受影响、第二天还能再报，且 `details` 里带 `streak / skippedSteps / lastTask`。
调度器那一项 `scheduler_reports_a_script_that_keeps_skipping` 从 tick 里走一遍：
三轮之前一条事件都没有、第一轮落一条、下一轮不重复写，**并核对那三条任务状态仍然是 `done`**——
跳过只告警，不许把任务改成失败（改了会连带触发 G9 与空转停发，等于用一次参数没填对停掉整条工作流）。

其中 `args_snapshot_*` 四项守着参数快照：同样内容的 args 换个 key 顺序必须产出**逐字节相同**的快照
（否则测试与 diff 一直在抖）；`token` / `api_key` / `Authorization` / 值像 `Bearer …`、`ghp_…` 的一律打码，
而 `FREEL_1` 这种正常单号不许被误杀；超长字符串按**字符**截到 64（中文不会被劈开）、数组 4 项、对象 16 键、
第三层嵌套整段折叠；没给参数是 `{}` 不是 `null`，空串原样留着——「给了个空串」正是要诊断的那种。
节点侧 `playbook_report_counts_skipped_steps` / `playbook_report_never_leaks_tokens` 两项守着回执里那份；
服务器侧 `recent_skips_carry_the_args_the_script_actually_got` 与 `recent_skips_scrub_tokens_even_if_the_node_forgot`
两项守着落库那一份：老回执（没带 args）不许被伪造成「参数是空的」，节点漏打码时服务器也得把令牌挡在 `overview` 之外。

其中 `prune_*` 三项守着历史裁剪的边界：排队/执行中的任务不删、每账号最新一条结果不删、
今日账本一条不删（否则「今日收益」会在凌晨掉数）。

其中 `planner_*` / `overview_reports_planner_*` / `fresh_store_gets_*` 五项守着总管健康度：
一次失败只算抖动、两次才 `alert`；成功清零但保留上次错误；事件头三次每轮一条、之后每小时一条
而计数不许丢；`overview.planner` 的连败数与额度口径和状态一致；新装的状态文件必须拿到 48 次额度。

其中 `corrupt_state_is_backed_up_and_reported` 与 `healthy_state_reopens_quietly` 两项守着「坏文件不能一声不响地清空」：
坏文件必须在同目录留下 `<原名>.bad-<时间>` 备份（内容逐字不变）、事件表必须有一条 `state.recovered`
（带错误原文、字节数和备份路径）、原件挪走之后第二次启动不再重复报；反过来，好文件不许被误伤、
也不许凭空多出备份。文件「字段不全」不算坏——`Db` 带容器级 `#[serde(default)]`，
老版本写的状态按默认值补齐照样读，否则每加一个字段，升级一次就等于把六个号清一次。

`rollback_copy_sits_next_to_the_state_file` / `healthy_state_keeps_a_rollback_copy` /
`corrupt_state_points_at_the_rollback_copy` / `first_start_makes_no_rollback_copy` 四项守着「退路」：
命名固定在同目录（`cor3-state.json` → `cor3-state.prev.json`，扩展名大小写不影响）、
每次读得动就覆盖上一份（只留最近一次）、坏掉时事件里点名它的路径与时间并给出 `cp` 再重启的步骤、
**照着那条提示真回退一遍账号必须回来**，以及首次启动不许凭空造一份空副本
（那等于把「退回空状态」说成「可回退」）。

端到端测试（`crates/server/tests/ws_flow.rs`）真的起了一个服务器，用一个假节点走完注册 → 鉴权 → 领任务 → 交回执 → 账本落库，并验证严重护栏事件会让全局暂停、恢复必须带理由。

`playbooks_parse_and_are_safe` 会把 `playbooks/*.json` 全部按动作表解析一遍，脚本写错动作名或塞进 `restore` 都过不了测试。
它调的是 `cor3_common::validate_playbook`——和 `cor3-node --check` 同一个函数，所以「测试绿了」等于「新机器自检也会绿」。

其中 `deploy_drill` 六项守「文档别自己走丢」：文档里出现的每个 `COR3_*` 都必须真的有人读
（代码里的 `env_or` / `env::var`，或网关的 `.env.example`），反过来代码读的每个也必须写进
`docs/DEPLOY.md`——这条一加就抓到 `COR3_SCHEDULER_INTERVAL_SECS` 一直没进文档；
另外守三段顺序（网关 → 服务器 → 节点）、参数对照表的三列、以及**演练期间必须关调度器**
（少这一句，新人第一遍演练就在六个真号上跑了卖货与收远征）。扫描器自带一条反证，
确保它不是永远返回空。这些只读文件，不起服务器、不碰浏览器。

其中 `example_config_*` 三项守 `configs/node.example.json`：它必须能被当前版本解析
（加了必填字段却忘了改示例，新人 `cp` 之后第一句就是「配置文件格式不对」）、
**不许默认 `allowOpen`**（`cp` 一份示例就该是一份「不擅自开环境」的配置）、
缺字段按默认值补齐（老配置不该因为加了新字段就起不来）。


其中 `playbook_*` 四项守着脚本校验的边界：合法脚本照解析、参数占位原样留着等调用方填；
`restore` / 不在白名单的应用 / 未知扩展工作流 / 等待超 60 秒逐条拒绝；
空脚本、坏 JSON、脚本里再套脚本（执行器没有递归上限，A 调 A 会一直转到超时）也拒；
步骤超过 60 个拒——护栏是按任务算上限的，脚本展开后不能偷偷超标。

`playbooks::scan` 四项守着自检的落点：好脚本计数、坏脚本点名（含原因）、目录不存在不 panic 只报错、
「自检说通过的名字执行器都找得到」；`repo_playbooks_all_pass` 直接把仓库里那 6 个脚本过一遍扫描器，
脚本或动作表被改坏这条先红。

脚本名的规则只有一份（`cor3_common::playbook_stem`）：只认 `.json`、扩展名大小写不敏感，
`.yaml` / `.md` 都不算脚本。**服务器列名字给总管、节点判断该读哪个文件，用的是同一个函数**——
以前服务器把 `.yaml` 也列进名字清单，目录里多放一个 YAML 就会出现「总管看得到、节点跑不了」，
而且失败表现是回执里的「跳过 N 步」，看着像参数没给对。
节点读脚本也不再拼 `路径/名字.json`，而是按名字在目录里比对文件名（`playbooks::resolve`）：
名字里带 `../` 出不了脚本目录，`Upper.JSON` 这种大小写在 Windows 上也不再是「自检过、跑起来找不到」。

脚本的执行情况会进回执：结果里有 `playbooks: [{"name":"daily-ops","ran":4,"skipped":0}]` 与 `skippedSteps`，
失败与护栏中断的结果也带着这两个字段。看到「跳过 2 步」就是参数没对上，不是跑成功了。

### 换行符只有一种：LF

以前本机 `core.autocrlf=true`，同一份改动在 Windows 上按 CRLF 检出、再按 CRLF 提交，
远端就多出一条「内容一样、行尾不同」的历史——每次合并都像整个文件被重写，
`1dee220` 与 `3875424` 那次就是这么来的。

现在根上掐掉：`.gitattributes` 写死 `* text=auto eol=lf`，属性优先级高于 `core.autocrlf`，
谁检出都是 LF；图片、exe、`.key` 标 `binary`，不做任何转换。本仓库的 `core.autocrlf` 也改成了 `false`，
免得两套规则打架（新克隆的机器不用管，属性已经管住了）。

工作区里存量文件如果还是 CRLF，让它按新属性重新检出一次即可，内容不会变：

```bash
git ls-files --eol | grep 'w/crlf' | sed -E 's/^.*\t//' | while read -r f; do rm -f "$f"; done
git checkout -- .
```

改完跑 `cargo test`，`tracked_text_files_use_lf` 会告诉你还有没有漏的。

## 还没做

- 脚本库目前是 JSON（`playbooks/*.json`），不是 YAML。
- 游戏主线的具体脚本：需要按攻略逐个实测补齐。
- `market-refresh` 里接单/完成两步用的 `__cor3AutoJobTake` / `__cor3AutoJobComplete` 还没在真实环境验证过（见 `playbooks/README.md`），第一次上机先用 `observe_page` 的 `functions` 字段导出真实函数名再跑。

## 构建

需要 Rust 1.80 以上。本机是 `x86_64-pc-windows-gnu` 工具链，如果出现 `dlltool could not create import library`，说明缺少 binutils 的 `as.exe`：把 mingw binutils 的 `as.exe` 与 `ld.exe` 放进 PATH 即可。

```bash
cargo build --release
# 产物
# target/release/cor3-server(.exe)
# target/release/cor3-node(.exe)
```

部署演练见上文「部署演练：从零到六个号」，细节与 21 项核对清单在 `docs/DEPLOY.md`（网关、服务器、节点三段，含验证命令）。

## 面板

- 公网：**http://114.28.145.65:27070/**
- 内网：http://172.16.0.67:27070/

三张表：账号（今日收益、最近任务）、工作流（每账号 × 每条工作流的成功率与平均耗时，空转标红）、
任务与事件（含截图，点开看大图）。工作流表排在账号表下面，从上往下就是「先修哪条」。
最底下还有一块可折叠的「服务器日志」：展开即读当天 `server-YYYYMMDD.log` 的末尾若干行，
日期是下拉（磁盘上有哪几天就列哪几天，默认今天、没有今天就看最新一天），勾一下只剩 WARN/ERROR，
不用为了一眼日志再去 ssh（细节见下面「面板上就能看日志」）。
有空转停发的工作流时，顶部会出现一条黄色横幅，写明哪个号连续几次、怎么恢复；
同一份脚本连着几轮都在跳时，同一条带子后半段点名脚本（「连续 N 次在跳」），脚本表里也标红。
总管连续失败时另有一条橙色横幅（连败 2 次起），写明最近一次错误并给出网关自查命令；
头部「总管」标签平时显示正常、上次失败多久前，或额度用完 48/48。

两台机器的地址、端口、B 机部署方式见 `docs/NETWORK.md`。

## 自动刷是怎么跑的

服务器内置**调度器**，不依赖模型、不依赖网关，进程起来就开始按表派活。

| 工作流 | 间隔 | 做什么 |
|---|---|---|
| `monitor` | 10 分钟 | 读余额、名望、进度，截一张图 |
| `keep-alive` | 15 分钟 | 调扩展的防挂机保活 |
| `auto-jobs` | 30 分钟 | 让扩展自己刷新市场、挑工单、接单、解任务 |
| `refresh-markets` | 2 小时 | 刷新四个市场数据 |
| `collect-all` | 2 小时 | 收远征与佣兵 |
| `valuable-seller` | 6 小时 | 卖值钱物品 |

同一账号同一时刻只跑一个任务；任务超过 15 分钟没回执会被回收成失败，不会把账号堵死。
每个任务 id 是 `账号-工作流-时间槽`，重复触发同一时间槽会被幂等丢掉。

关掉调度器：`COR3_SCHEDULER=off`。改节奏：改 `crates/server/src/scheduler.rs` 里的 `default_jobs()`。

**暂停就是真的停。** 全局暂停期间调度器一条都不发，队列里已经排着的当场撤销（状态 `cancelled`，
不算失败、不进 G9 的连续无进展、账号留在 `idle`）。恢复后从当前时间槽重新排，
不会把暂停几个小时的积压一次性放出去。节点掉线导致排队超过 30 分钟的任务同样作废，
不补跑过期数据。

**状态文件不会无限长。** 任务表与账本只增不减，六个账号一天几百行，全塞进一个 JSON 里，
几个月后每次落盘都要几十兆，锁一长服务器就卡。所以每小时裁一次：

- 排队中 / 执行中的任务永远不删；
- 每个账号最近一条已结束任务留着（面板「最近任务」列、调度器的最小间隔都靠它）；
- 其余已结束任务早于 `COR3_KEEP_DAYS`（默认 14 天）的删掉，再多就按 `COR3_KEEP_TASKS`（默认 3000 条）从最旧的补删；
- 账本只留 `COR3_KEEP_DAYS` 天，**但今天一条都不删**——`delta` 是落库时算好的，删旧行不会让「今日收益」变少。

裁过一次会在事件表留一条 `state.pruned`，带删了多少条，方便回头对账。

### 状态文件写坏了会怎样

`state.json` 一坏就是大事：六个账号、节点令牌、账本、事件全在那一个文件里。
以前 `Store::open` 解析失败走的是 `unwrap_or_default()`——照常起服务，但等于从零开始，
日志里一个字都没有；更要命的是下一轮落盘会把坏文件覆盖掉，事后连证据都找不到。

现在解析失败分三步：

1. **先备份**：原件挪到 `<原名>.bad-<时间>`（如 `cor3-state.json.bad-20261203T180723`）。
   改名优先，跨设备或被占用时退回复制、复制成功再删原件；备份失败也不拦着启动，
   只在事件里把 `backup` 记成 `null`。
2. **再报**：日志一条 error（文件、错误原文、字节数、备份路径），并直说「账号与节点令牌需要重新注册」；
   最后还多一行「可回退的上一次好状态：`<原名>.prev.json`（什么时候的，多少字节）——把它复制回去再启动即可」。
3. **落事件**：`state.recovered`，`details` 是
   `{file, error, bytes, backup, emptyStart: true, rollback: {file, at, atLocal, bytes, howTo}}`，
   面板的事件表里能直接看到——看日志的人在现场，看面板的人不在。

备份挪走之后，第二次启动读不到该文件，走正常的「首次启动」分支，不会每次启动都报一遍、
把目录堆满 `.bad-` 文件。

**但 `.bad-` 只是证据，不是退路。** 它本来就解析不了，照着它回退等于再坏一次。
所以每次**读得动**状态文件时（也就是正常启动），会先把它逐字复制成 `<原名>.prev.json`：
同目录、`*.json` 后缀、只留最近一份（覆盖上一次）。它是唯一「复制回去就能起来」的文件。
`.bad-*` 与 `.prev.json` 分工很清楚：前者用来查「为什么坏的」，后者用来「先把服务救回来」。

回退只有三步，写在 `docs/DEPLOY.md` 第 6 节：停服务器 → `cp <原名>.prev.json <原名>` → 重启。
**必须先停服务器**，否则后台落盘线程会把空状态写进 `state.json`，把退路也盖掉。
回退丢的是「上次启动到现在」这段账本与事件，账号与节点令牌都在。

首次启动本来就没有「上一份」，这时不会凭空造 `.prev.json`——拿空副本当退路等于骗人。

**「字段不全」不算坏。** `Db` 带容器级 `#[serde(default)]`，少字段按默认值补齐，
老版本写下的状态文件升级后照样能读。这一条是有代价才换来的：不加的话，
以后每加一个新字段，升级一次就等于把六个号清一次——「解析失败就用默认值」这个坑，
从静默挪到了明面上，但根子得一起断。

真遇到 `state.recovered`：先看 `error` 里那行（通常是 `key must be a string at line 1 column N` 之类的语法错，
多半是磁盘写满或断电时写了半个文件），确认没有更值得保留的内容之后按上面三步退回 `.prev.json`。
实在没有 `.prev.json`（比如那份也一起丢了）才走空启动：节点连不上会自动删掉本地 `tokenFile`、
拿注册码重换令牌，账号行按注册信息自动建回来，下一个心跳周期就恢复——只是账本和事件从这一刻重新开始记。

### 日志不再只在内存里

以前两台程序都只往 stdout 写。服务器用 Windows 服务跑起来之后，那份 stdout 往往直接丢进虚空：
面板能看事件，但「节点为什么没起来」「总管昨晚连挂了几次」只在启动那几行里，
事后只能靠人回忆，而人对昨晚的记忆一般只有「好像报了个错」。

现在两边都写两处——stdout 一份，文件一份：

| 程序 | 文件 | 目录由谁定 |
|---|---|---|
| 服务器 | `logs/server-YYYYMMDD.log` | 环境变量 `COR3_LOG_DIR`，默认 `./logs` |
| 节点 | `logs/node-YYYYMMDD.log` | `node.json` 的 `logDir`（默认 `./logs`），`COR3_LOG_DIR` 可临时改道 |

- **每天一个文件**，按本地日期跨天自动换（`server-20261203.log` 之后是 `server-20261204.log`），
  文件名排序就是时间排序；
- **换文件时顺手清旧的**，只留最近 7 天，且**只删 `{前缀}-YYYYMMDD.log` 这一种名字**——
  目录是用户给的，`other-20200101.log`、`server-notes.txt` 一个都不碰；
- `COR3_LOG_DIR=off`（`none` / `0` / `false` 同理）关掉落文件，只写 stdout；
  设成空串当没设，免得一个手滑的 `export COR3_LOG_DIR=` 把日志静默关掉而人以为还在记；
- **写文件失败不拦启动**：磁盘满、目录只读、文件被别人锁住，都只让文件那一份消失，
  stdout 照旧、进程照跑——日志系统自己出事，不该把业务拖下水；
- `cor3-node --check` 多一行「日志目录可写」（`logDir` 设成 `off` 时显示「已关闭」），
  开机先跑一次，别等真出事那天才发现日志一直是空的。

实现放在 `crates/logs`（服务器与节点共用，免得两边格式与清理规则慢慢分叉）：
`DailyLog` 直接实现 `tracing_subscriber` 的 `MakeWriter`，接线只有一行 `with_writer(...)`，
所以两台程序的日志格式仍然完全一致。清理与命名是纯函数（`file_name` / `date_of` / `is_expired`），
列目录（`list`）同样只看名字不看内容，21 项测试守着：跨天换文件、旧文件不动、只删自己的、
列出来的是倒序且不含 `node-*.log` / `*.txt`、普通文件当目录用也不 panic。

**文件那一份不带颜色。** stdout 是给人盯着的终端，`\x1b[2m` 有用；文件是给 `tail`、`grep`
和面板看的，那些字节只会变成噪音（面板上看着像日志坏了）。所以同一个 writer 分两路：
stdout 原样，文件过滤掉 SGR 转义（`ESC [ … 终止字节`）。转义可能被拆在两次写入之间，
过滤器带状态；别的转义、单独的 `ESC`、中文的 UTF-8 字节一个都不吞。
读尾巴时也过一遍同一个过滤器——过滤是这轮才加到写入端的，7 天内的老文件里还有颜色码。

### 面板上就能看日志

日志有文件了，但以前还得 ssh 上去 `tail`。人发现异常的时候一般已经站在面板上了，
所以面板底部多了一个可折叠的「服务器日志」：展开即读当天文件的末尾 200 行（行数可改，
日期是下拉、回车或点「读取」都行），读到的内容自动滚到最底，勾上「只看 WARN/ERROR」就只剩要看的那些行。

背后是 `GET /api/admin/log?lines=200&date=YYYYMMDD`（管理员令牌）：

- **文件名是服务器拼的**，调用方只能给日期，而且只认 8 位数字（`20261203`）——
  `../`、`server-20261203.log`、`2026-12-03` 一律 400。所以「读哪个文件」不是用户输入，
  目录穿越从一开始就没有入口，不需要事后过滤；
- `lines` 收敛在 1–2000，默认 200；
- 文件很大时只读**末尾 256 KiB**，并把从中间切进去的那半行扔掉——
  面板点一下不该把服务器内存拖下水；前面还有内容就回 `truncated: true`，面板标「只显示末尾」；
- 当天没有日志（还没写过，或 `COR3_LOG_DIR=off`）回 404，并把**期望的文件名**说出来，
  免得人去翻目录；`off` 时明说「只能看 stdout」；
- 返回里只有文件名、不带目录——面板不需要知道服务器上日志放哪。

**日期不用手抄。** 上面这条接口要求人先猜对 `YYYYMMDD`，猜错就是一个 404，第二种尴尬是
「昨天到底有没有日志文件」得靠记忆。所以另有一条只列清单的接口：

`GET /api/admin/logs`（管理员令牌）→ `{ok, today, count, files:[{date, compact, name, bytes, today}]}`

- **按日期倒序**，最新的在最前；只认 `server-YYYYMMDD.log`，`node-*.log`、`notes.txt`、子目录一个都不算；
- **不读内容、只给大小**（列表要能一眼看出「那天几乎没写东西」），所以它不是第二条读日志的接口，
  读内容仍然只有 `GET /api/admin/log` 那一条路，路径穿越也就仍然只有零个入口；
- `compact` 就是 `YYYYMMDD`，面板原样填进 `?date=`，不需要在前端拼日期；
- `COR3_LOG_DIR=off` 时同样 404 说「只能看 stdout」，不能一条接口说关了一条报 500。

面板的日期因此从输入框换成下拉：选项 = 磁盘上真有的那几天（带大小），今天还没写也列一条标「还没写」；
默认选**今天**，今天没有就选**有日志的最新一天**。手选过的那天如果还在就留着，不会被刷新冲掉。
「只看 WARN/ERROR」是纯前端过滤（`logRaw` 留着原样，勾选只重绘），勾来勾去不会重新打服务器。

测试在 `crates/server/tests/admin_log.rs`（真起一个服务器）：无令牌 / 错令牌 401、
末 N 行与 `truncated` 口径、四种穿越写法全 400、无日志日期 404 且带文件名、
清单倒序且不带 `node-*`、`COR3_LOG_DIR=off` 时两条接口都说明「落文件被关了」而不是一个看不懂的 500。

### 任务看着成功，其实一步没跑

脚本里带 `${参数}` 的步骤，参数没给就**整步跳过**——一份脚本能当两份用，代价是
「跳过」和「真的执行了」在回执里长得一样：任务状态都是 `done`，收益也照记。
以前只有点开某条任务的 `result` 才看得到 `skippedSteps: 2`，而单看一条还分不清是
「脚本本来就这么设计」还是「总管一直没把单号给对」。

所以按脚本名累计，进 `/api/admin/overview` 的 `playbooks`：

```json
{"todaySkipped":2,"totalSkipped":7,"skipping":1,
 "books":[{"name":"market-refresh","runs":4,"ranSteps":9,"skippedSteps":6,"skipRate":40,
           "noSteps":false,"skipping":true,"lastTask":"seq1-auto-jobs-7",
           "accounts":["seq1"],"recentSkips":[{"taskId":"seq1-auto-jobs-7","skipped":2,"at":1796345338}]}]}
```

- **数据源是已结束任务的结果**（`result.playbooks`），不另存状态：历史任务立刻统计得到，
  也不会因为加字段跟旧状态文件打架；
- **跳过比例 = 跳过 / (走了 + 跳过)**，按比例从高到低排——这一列才是「派了但没真跑」，
  次数多只说明勤快；
- **`noSteps`**（0 走 0 跳）不是「跳过 0%」，是脚本加载完一步都没走就失败了，单独标「一步没跑」，
  排在真跳过的后面、正常跑完的前面；
- 排队中 / 执行中的任务不进统计，否则每轮开始比例都跳一下；
- `recentSkips` 最多给三条（任务 id、账号、跳了几步、什么时候），再多人也不看。

面板因此多一张「脚本（跳过比例）」表，表头一行汇总「共跳过 N 步（今天 M 步，K 个脚本在跳）」；
任务表的结果列里，跳过不为零的任务直接红字标「跳过 N 步」——不用展开 JSON。

**跳过不是错误，但连着跳就是故障。** 看到某个脚本比例一直掉不下来，先查两件事：
总管有没有把 `${单号}` 之类的参数写进 `args`（见 `playbooks/README.md` 的参数表），
以及那份脚本名在服务器与节点两边是不是同一个（少拷 `playbooks/` 只会静默跳步，见第 7 节第 2 条）。

**但没人会天天去盯那张表。** 上一轮的脚本表仍然要人主动打开面板、按比例排序、回想「这个比例算不算高」——
而「跳过」本身不变红、不报错，任务还是 `done`，所以在任何告警里都不会出现。
所以让它自己吭声：同一份脚本**连着 3 条任务**都在跳（或者 0 走 0 跳、一步没跑），
调度器每轮就落一条 `playbook.skipping` 事件，并在 `overview.playbooks` 里给出 `flagged`：

```json
{"flaggedCount":1,"streak":3,
 "flagged":[{"name":"market-refresh","streak":3,"skippedSteps":5,"ranSteps":5,
             "skipRate":50,"noSteps":false,"lastTask":"seq2-auto-jobs-1",
             "lastAt":1796000202,"accounts":["seq1","seq2"]}]}
```

口径上有几处是刻意的：

- **3 条才报，2 条不报**：一份脚本本来就可能有可选步骤（`market-refresh` 不给 `jobId` 就只刷新），
  连着两条跳过是常态；连着三条才说明参数一直没给对。这个阈值是 `SKIP_STREAK`，与 `STALL_STREAK` 分开写。
- **连的是脚本，不是「账号 × 脚本」**：同一份脚本在 seq1、seq2 上都在跳，根子是同一个参数没填，
  分成两行只会让人以为要修两处。
- **一条任务里调同一个脚本两次 = 一轮**：先按脚本名把这一条任务里的调用合并，再记成一轮，
  否则「一份任务跳两步」会被误算成「连着两条任务在跳」。
- **一条「干净跑完」（有步走过、一步没跳）立刻清零**，与空转那套一致：修好了就该消失，不能挂一辈子。
- **`noSteps`（0 走 0 跳）也算**：那不是「跳过 0%」，是脚本加载完一步都没走就失败，比跳过更该修。
- **每脚本每天至多一条事件**，去重直接回查事件表（不另存状态，重启与裁剪都不会对不上）；
  但 `overview.playbooks.flagged` 是每次现算的，所以**面板横幅不吃「一天一条」的限流**——
  事件是给人回查「什么时候开始的」，横幅是给人现在就看。
- **只告警，不改任何任务状态**：跳过是「派了但没真跑」，不是失败；把它标成 failed 会连带触发 G9 与空转停发，
  那等于用一次参数没填对把整条工作流停掉。

面板因此把黄色横幅扩成两段：先空转（任务真失败、已停发），再脚本跳过（任务成功但没执行），
后者附一句「多半是总管没把 `${参数}` 填进 args」；脚本表里对应的行标红「连续 N 次在跳」，
表头汇总也多一句「N 个连着跳」。

#### 可是总管到底给了什么参数

告警只说了「在跳」，没说为什么在跳。`skipped: 2` 这一个数字底下有三种完全不同的原因：
总管**没写** `jobId`、写成了 `jobID`、或者写了 `{"jobId": ""}`。三种在库里长得一模一样，
于是每轮排查都得去翻总管日志猜——而总管日志里那一次调用的原文早被后来的调用挤走了。

所以节点在执行脚本之前，先把 **args 快照**存进这次统计里，跟着回执一起回来：

```json
{"name":"market-refresh","ran":1,"skipped":2,
 "args":{"jobId":"","market":"ore","token":"***"}}
```

快照的生成只有一份实现（`cor3_common::args_snapshot`），节点写、服务器落库前再压一次：

- **按 key 排序**：同一份参数不管原本怎么排，出来的字节必须一样，否则面板与测试都在抖；
- **截断**：字符串 64 个字符（按字符，不按字节，中文不会被劈开）、数组 4 项、对象 16 键、
  嵌套到第三层直接折叠成 `{1 个键}`——回执是会被整份复制进聊天窗口的，不能让它长到没人看；
- **不含令牌**：键名像密钥（`token` / `secret` / `password` / `cookie` / `authorization` / `api_key`…）的值打码成 `***`，
  值本身以 `sk-` / `ghp_` / `Bearer ` / `eyJ` 开头的也打码。**只认这几个明确前缀，不按「够长就算」**——
  单号、名字、URL 也可能很长，误杀会让这份快照失去诊断价值；
- **空串留着**：`{"jobId": ""}` 与 `{}` 是两条完全不同的结论（「给了但没填」vs「压根没给」），
  压成同一坨就等于把答案抹了。

服务器把它带进 `recentSkips`，面板「最近跳过」那一列每一条都多一行，三种情况分开说：

| 面板上看到 | 意思 | 接着查什么 |
|---|---|---|
| `参数未记录（老回执）` | 这条任务是在本次改动之前跑的 | 等新一轮任务，不是故障 |
| `没给 args`（红字） | 回执说 `args` 是空的 | 总管提示词里没让它给参数，或它自作主张省了 |
| `args {"jobId": ""}` | 给了，值是空串 | 总管知道要这个键，但没把单号填进去 |
| `args {"jobID": "FREEL_9A1"}` | 给了，键名大小写不对 | 脚本要 `${jobId}`，总管写成了 `jobID` |

这一份是**诊断信息，不是判定依据**：跳过仍然只告警、不改任务状态，
`overview.playbooks` 的结构与排序也没变——多的只是「为什么」。

### 哪条工作流在空转，面板直接说

`/api/admin/overview` 里的 `workflows` 是每个账号 × 每条工作流的累计：次数、成功、失败、撤销、
成功率、平均耗时、最近一次状态与时间。口径写死在这几条上，免得两个人算出两种成功率：

- 工作流名从任务 id 的 `账号-工作流-时间槽` 中段取；手工任务（id 不合规）退回任务类型，如 `daily`；
- **撤销不算分母**：暂停时排队被作废的任务从未下发，算成失败会把成功率无故拉低；
- 失败包括 `failed`、`unknown`、`blocked`；
- 平均耗时只算同时有 `started_at` 与 `finished_at` 的任务，排队中被撤销的没有开始时间，不参与平均；
- 排队中 / 执行中的任务不进统计，否则每轮刚开始成功率都被拉低一次；
- 跑过 3 次以上、一次没成 → `spinning: true`，面板打红字「空转」。

排序就是为了「一眼看出该调哪条」：空转的排最前，然后按成功率升序、次数降序、名字。
调间隔之前先看这一列——成功率 0 的工作流把间隔调密只会更快烧掉账号。

### 空转了就不发，别指望有人盯着面板

看得见不等于会去修。调度器每轮先算一遍「最近连续失败」，
同一账号 × 同一条工作流**最近连续 3 条都没成**，这条工作流本轮就不发：

- 撤销的任务既不算失败、也不打断连续——暂停时排队被作废的那些从未下发，不能拿它们洗白；
- 任何一条 `done` 立刻清零，下一轮照常发；
- 每账号 × 每工作流每天最多落一条 `workflow.stalled` 事件，避免把事件表刷满；
- `overview.stalled` 给 `[{account, workflow, streak, lastAt}]`，面板顶部黄色横幅 + 工作流表「已停发」；
- **只跳过该工作流，账号本身照常**：monitor 卡住不影响 collect-all 继续跑，也不会把账号标 blocked。

停的是「按原间隔继续发」，不是把功能关死。修好之后有两种恢复方式：
等这条工作流下一次成功（任何来源都算），或者手工发一条同工作流的任务验证：

```bash
curl -X POST http://<服务器>:8421/api/admin/tasks \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" -H "Content-Type: application/json" \
  -d '{"id":"seq1-monitor-9","requestKey":"seq1/manual/monitor-1","account":"seq1","kind":"observe","actions":[{"do":"observe_status"}]}'
```

id 必须是 `账号-工作流-纯数字时间槽`，否则会被算成任务类型（`observe`），归不到 `monitor` 头上。

### 总管断了，面板直接说

调度器不依赖模型，所以网关挂掉之后一切看着都还正常：固定工作流照跑、账号照常回执、收益还在涨，
只是不会再有总管派的新任务。这种情况以前只在 `logs/server-YYYYMMDD.log` 里留一行 `总管运行失败`，没人会去看。

现在总管每一轮的成败都记账：

- 失败累加连续次数，把错误原文带上下文存进状态（例如「总管输出不是合法的 JSON：...」）；
- 落 `planner.failed` 事件：头三次每轮一条，之后每 6 次一条（约一小时一条），
  详情里始终带当前的 `streak`——连着挂几天也不会把 500 条的事件表刷满、把护栏事件挤出去；
- 成功一次就清零，但**上一次的错误原因留着**：「上次报什么错」比「现在正常」有用；
- **暂停中、今日额度用完导致的跳过不算失败**，否则每天花完额度都会假装网关挂了；
- `/api/admin/overview` 多一个 `planner` 段：
  `{ok, alert, consecutiveFailures, lastError, lastErrorAt, lastOkAt, budget:{day,used,limit,exhausted}}`；
- 面板头部多一个「总管」标签（正常 / 上次失败 x 分前 / 连续 N 次失败 / 额度用完 48/48），
  连败 ≥ 2 次时顶部出现橙色横幅，横幅里直接给自查命令：

```bash
curl -s -H "Authorization: Bearer $COR3_GATEWAY_TOKEN" http://127.0.0.1:4000/v1/models
```

一条命令就能分清是「网关进程没了」（连不上 4000）还是「上游全挂」（网关在、返回空列表或 502）。

**为什么是 2 次不是 1 次**：一次失败很可能只是上游超时，网关会按 `num_retries: 1`
换个 deployment 重试；连续两轮（默认间隔 10 分钟）还失败，就不是抖动。

额度用完是另一回事：标签写「额度用完 48/48」，不挂横幅——那不是故障，是今天的钱花完了，
明天自动恢复（跨天在 `overview` 里顺手清零，凌晨不会继续显示昨天的次数）。

**顺带修掉一个一直存在的坑。** `Db::default()` 是 derive 出来的，拿不到 serde 的
`default = "default_planner_limit"`，所以新装的第一份状态文件里 `plannerDailyLimit` 是 0，
再被 `max(1)` 一比，等于「每天只调一次总管」——开盘一次就静默停到第二天，日志里只有一行
「已达到上限 1」。现在 `Store::open` 会把 0 就地补成 48（老状态文件里写着 0 的同样修好），
`fresh_store_gets_the_default_planner_budget` 守着这条。

### 收益主要来自扩展，不是我们下发的动作

`auto-jobs` 只做一件事：连扩展后台，把 `autoFinishAllJobs` 这个 alarm 提前触发一次。
剩下的刷市场、挑单、接单、解任务全是扩展自己的代码在跑。
实测 seq1 触发后扩展队列里有 4 个真实工单（File Decryption / Data Upload / Log Download），
其中 2 个 `done`、2 个 `failed`；seq3 队列 5 个，2 done、3 failed。

**失败的是需要主线进度的单**（File Decryption 一类），这是游戏内容瓶颈，不是系统问题。

## 网关：换的是上游，不是模型

`gateway/config.yaml` 里 `deepseek-v4-1-flash` 被登记了**两次**，两条的 `model_name` 逐字相同，
只有 `api_base` / `api_key` 指向不同上游（`COR3_UPSTREAM_BASE` 与 `COR3_UPSTREAM_BASE_FALLBACK`）。
LiteLLM 的 router 把它当成同一个模型的两个 deployment：平时按 `simple-shuffle` 分流；
一条超时、5xx、429 时按 `num_retries: 1` 换个 deployment 重试一次；
同一条连续失败到 `allowed_fails: 2` 就打发去冷却（`cooldown_time: 30` 秒），冷却期内只打另一条，到点放回来试探。

关键在「不换模型」：服务器那边一个字段都不用改，`COR3_MODEL` 还是 `deepseek-v4-1-flash`，
`/v1/models` 也只返回一个名字。所以限制口径不会被切成两套：

| 维度 | 谁管 | 切上游之后 |
|---|---|---|
| 白名单 | `model_list` 里的 `model_name` | 还是那一个名字，不因为多一条上游多开一个口子 |
| 预算 | `crates/server/src/planner.rs` 的每日次数闸（`COR3_PLANNER_DAILY_LIMIT`，默认 48） | 按「一次总管运行」计数，不按上游计数，切几次都不翻倍 |
| 上下文 / 输出上限 | 两条 deployment 各自的 `model_info` | 两条必须写成一样（现在都是 16000 / 4096），否则同一个模型两套上限 |
| 速率 | 每条上游自己的 `rpm`（主 120、备 60） | 各自算，不是合并 180；备用额度小是有意的，切换期间慢一点好过打爆上游 |

两个坑，都是「多配一条」反而更容易踩到的：

1. **给备用上游起新名字**（`deepseek-v4-1-flash-backup`）：那就不再是 fallback，而是第二个模型。
   白名单要多开口子、上下文上限和预算口径分成两套，服务器还得改 `COR3_MODEL` 才用得上。
   `crates/server/tests/gateway_config.rs` 会拦住这种写法。
2. **以为网关层的 `max_budget` 能兜底**：它需要 PostgreSQL 才生效（见 `docs/GATEWAY.md` 的实测），
   本机没接数据库，所以钱只由服务器侧的次数闸管。多一条上游既不会让预算变多，也不会变少。

主上游挂掉时到底是不是它在切、怎么看、怎么切回来，`docs/GATEWAY.md` 里有一段可照做的演练
（把主上游指到死端口，不碰真实上游也能验）。

## 两条硬规矩（不可改）

1. **绝不刷新、绝不导航、绝不自己打开环境。** 登录态保存在指纹浏览器的 profile 里，刷新或重开会让页面重新走授权，可能直接掉号。
   - 节点启动只探测端口，环境没开就报错退出，不调用 `browser-open`（要允许自动打开，配置里显式写 `"allowOpen": true`）
   - 护栏 G10：任何隐含 `reload` / `navigate` / `location.href` / `window.open` 的调用，或点击「刷新」类文字，一律拒绝并按严重事件处理
   - 代码里没有任何 `Page.navigate` / `Page.reload`；CDP 只 attach 到已存在的页面 target，不新建标签
2. **一个环境里有多个标签时，优先 `os.cor3.gg` 游戏页。** 指纹浏览器的控制台标签和 `cor3.gg` 启动页都在同一个调试端口上，选错就会截到白屏。

## 部署演练：从零到六个号

三段有先后：**网关 → 服务器 → 节点**。顺序反了不是起不来，而是「起来了但一直重试」，
日志里全是连接失败，看着像代码坏了（`docs/DEPLOY.md` 第 7 节按现象反查）。

| 顺序 | 起什么 | 在哪 | 起完必须看到 | 它给下一段什么 |
|---|---|---|---|---|
| 1 | 网关（LiteLLM） | 服务器 | `curl /v1/models` 只回一个模型名 | master_key 给服务器 |
| 2 | 服务器 | 同上一台 | `/healthz` 回 `ok`，面板能开 | 注册码给节点，管理员令牌给人 |
| 3 | 节点 | 每台跑指纹浏览器的机器 | `--check` 全 `[ok]`，面板「节点」在线 | 账号行自动出现 |

演练全程只发**只读动作**（`observe_status` / `observe_shot`）：不点任何按钮、不接单、不卖东西，
在真号上走一遍也不会改动游戏里的任何东西。但这要靠下面那条 `COR3_SCHEDULER=off`——
调度器不等演练结束，账号一上线它就按表派活（先派的是 6 小时一次的 `valuable-seller` 与 2 小时一次
的 `collect-all`，实测注册后几秒内就进了队列）。**全绿之后再打开它**，否则「演练」两个字是假的。

### 参数只在这几处传

三个「密钥」长得很像，用途完全不同，串了就是「明明填了却一直 401 / 一直注册失败」：

| 参数 | 谁生成 | 写在哪 | 谁用 |
|---|---|---|---|
| 上游地址与密钥 | 模型供应商 | `gateway/.env` 的 `COR3_UPSTREAM_*` | 网关（`config.yaml` 里 `os.environ/...` 引用） |
| 网关 master_key | 自己定 | `gateway/.env` 的 `COR3_GATEWAY_MASTER_KEY` | 网关鉴权；**同一个值**还要填进服务器的 `COR3_GATEWAY_TOKEN` |
| 管理员令牌 | 自己生成，≥ 8 位 | 服务器的 `COR3_ADMIN_TOKEN` | 面板登录、所有 `/api/admin/*` 的 curl |
| 注册码 | 自己生成 | 服务器的 `COR3_REGISTER_CODE` + 节点的 `registerCode` | 节点首次启动换节点令牌 |
| 指纹浏览器 API Key | 指纹浏览器里复制 | 一个单行文件，路径填节点的 `bitbrowserKeyFile` | 节点连本机浏览器 |

- master_key 是**网关 ↔ 服务器**之间的，管理员令牌是**人 ↔ 服务器**之间的，
  注册码是**节点 ↔ 服务器**之间的；
- 注册码只在首次注册用一次，之后靠 `tokenFile` 里的令牌；
- 换掉注册码不会踢掉已注册的节点（令牌还在），但新节点注册会失败。

### 1. 网关

```bash
cd gateway
cp .env.example .env        # 编辑：COR3_UPSTREAM_BASE / COR3_UPSTREAM_KEY / COR3_GATEWAY_MASTER_KEY
docker compose up -d
```

起完必须看到这一条——只回白名单里的模型名，说明鉴权与 `model_list` 都通了：

```bash
curl -s http://127.0.0.1:4000/v1/models \
  -H "Authorization: Bearer $COR3_GATEWAY_MASTER_KEY"
```

反过来，**不带** `Authorization` 应当被拒（401）。两条都验过，才能确定「通」是因为 key 对，
而不是因为这个端口谁都能进。

### 2. 服务器

```bash
export COR3_LISTEN=0.0.0.0:8421
export COR3_STATE=./cor3-state.json
export COR3_ADMIN_TOKEN=<管理员令牌，至少 8 位>
export COR3_REGISTER_CODE=<节点注册码>
export COR3_GATEWAY_URL=http://127.0.0.1:4000/v1
export COR3_GATEWAY_TOKEN=<与 LiteLLM 的 master_key 相同>
export COR3_MODEL=deepseek-v4-1-flash
export COR3_LOG_DIR=./logs
export COR3_SCHEDULER=off          # 演练期间关掉；链路验完再改成 on 重启
export COR3_PLANNER=on
export COR3_PLANNER_INTERVAL_SECS=600
./cor3-server
```

**`COR3_SCHEDULER=off` 不是可选项。** 调度器不看「演练」两个字：账号一上线它就按表派活，
第一批里就有卖值钱物品与收远征。关掉它，只留总管（总管没账号数据时也派不出东西），
这样第 5 节那条手动只读任务就是你唯一发出去的动作。等 `docs/DEPLOY.md` 第 8 节的核对清单全过，再改成 `on`。

生成两个串（本机没有 `openssl` 时用后两种）：

```bash
openssl rand -hex 16                                   # Linux / macOS / Git Bash
python -c "import secrets;print(secrets.token_hex(16))" # 有 Python 就行
# PowerShell：$b=New-Object byte[] 16;[Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b);-join($b|%{$_.ToString('x2')})
```

起完必须看到这两条：

```bash
curl -s http://127.0.0.1:8421/healthz        # 输出 ok
curl -s -o /dev/null -w '%{http_code}\n' \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" \
  http://127.0.0.1:8421/api/admin/overview   # 200；去掉令牌应当 401
```

浏览器打开 `http://<服务器>:8421/`，填管理员令牌，就是只读面板。令牌短于 8 位时服务器照常启动，
只在日志里 warn 一句「管理接口将无法通过鉴权」——所以**别靠启动成功判断令牌对不对**，用上面那条 200。

### 3. 节点

```bash
cp configs/node.example.json node.json
./cor3-node --check node.json     # 先自检，不开浏览器
./cor3-node node.json
```

`node.json` 的字段含义见 `docs/DEPLOY.md` 第 3 节。第一次启动会用注册码换节点令牌，写进 `tokenFile`。

节点只做出站连接，不需要公网 IP，不需要开放端口。

### 4. 账号会自动出现

节点第一次注册时会把本机的「账号别名 → 环境 ID」一起报上去，服务器自动建账号行，默认 `automation`，不需要手工登记。

需要改模式或临时冻结时再用管理接口：

```bash
curl -X POST http://<服务器>:8421/api/admin/accounts \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"alias":"seq1","nodeId":"node-a","envId":"<环境ID>","mode":"automation","frozen":false}'
```

### 5. 手动下发一个任务（调试用）

```bash
curl -X POST http://<服务器>:8421/api/admin/tasks \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"id":"t1","requestKey":"seq1/manual/1","account":"seq1","kind":"observe","actions":[{"do":"observe_status"}]}'
```

### 6. 触发一次总管

```bash
curl -X POST http://<服务器>:8421/api/planner/run -H "Authorization: Bearer $COR3_ADMIN_TOKEN"
```

### 7. 三个「照做也起不来」的坑

按顺序起完了却还是不通，先看这三条——都不是配置写错，而是漏了一步：

1. **`--check` 之前没放指纹浏览器 key 文件。** 节点启动时先读 `bitbrowserKeyFile`，读不到就直接
   `读不到指纹浏览器密钥 <路径>` 退出，**自检的 `[fail]` 一行都还没打**。这不是配置错，是缺文件：
   把 key 写进那个文件（单行、别带引号）再跑 `--check`。
2. **`playbooks/` 没跟着节点拷。** 服务器那份只用来把名字列给总管看，节点跑的是本机那份。
   少了不会报错，只会在回执里显示「跳过 N 步」，看着像参数没给对。两边对一下数：
   `ls playbooks/*.json | wc -l`，应当等于 `--check` 报的「N 个脚本通过」。
3. **把 master_key 填进了 `COR3_ADMIN_TOKEN`。** 两者都是「一长串」，混了之后网关照样通，
   但面板和 `curl /api/admin/*` 一律 401，且日志里没有任何错误——它只是不认识这个令牌。
   判据：`/healthz` 不校验令牌（永远 `ok`），`/api/admin/overview` 才验；后者 401 就是令牌本身错了。

节点连上之后一直刷「环境不可用」「扩展开关维持失败 403」也不算启动失败：前者是那个环境没在
指纹浏览器里打开（程序故意不代开），后者是 key 不是 Local API Token。两种都在
`docs/DEPLOY.md` 第 3 节末尾与第 7 节的排查表里写了怎么处理。

## 护栏

| 编号 | 规则 |
|---|---|
| G1 | 终端命令黑名单：只拦 `restore`，其它命令（包括未知命令）都放行 |
| G2 | 输入文字里出现 restore / reset / confirm / delete / wipe 即拒绝 |
| G3 | 单独的确认词（y / yes / 确认 / 确定 / ok）且最近三步页面出现 WARNING / 永久 / 删除 / 重置时拒绝 |
| G4 | 冻结账号只允许观察动作 |
| G5 | 每任务最多 60 个动作 |
| G6 | 同一动作最多重复 5 次 |
| G7 | 同一位置最多点击 5 次 |
| G8 | 每分钟最多 120 次按键 |
| G9 | 同一账号连续 2 个任务没有进展 → blocked |

G1–G4 命中是**严重事件**：节点立即断开所有浏览器、停止领任务；服务器进入全局暂停，面板出现红色横幅，只能由人填理由后恢复。

## 协议

节点与服务器之间是一条 WebSocket，JSON 消息，`t` 字段区分类型：

- 节点 → 服务器：`hello`、`beat`、`claim`、`progress`、`receipt`、`guard`
- 服务器 → 节点：`task`、`control`、`policy`、`ack`、`error`

回执先落盘再上传，收到 `ack` 才算送达；结果为 `unknown` 的任务不会被自动重发。

## 许可

私有项目，未授权请勿使用。

## 进度

按时间倒序。每轮改完测试、提交、推送后写一行。

**下一轮打算：** 参数快照有了，但「脚本要什么」还只写在脚本正文里。
现在面板能看出「总管给了 `jobID`」，却没人告诉它「这份脚本要的是 `${jobId}`」——得人去翻 `playbooks/*.json`。
下一步让服务器读脚本目录、把每份脚本里出现的 `${...}` 名字收成 `wants`（去重、排序），
放进 `overview.playbooks.books[]`，再与 `recentSkips[].args` 的键做对照：
缺的键、大小写近似的键（`jobID` ≈ `jobId`）各列一行，面板直接在跳过那一行点出来。
这样「跳过」从头到尾闭环：哪个脚本要什么、总管给了什么、差在哪，一张表内看完。

- 2026-12-04 11:40 跳过的原因：前两轮把「跳过」从没人看见做到会自己吭声，但它始终只说「跳了 2 步」——
  是**没写** `jobId`、写成 `jobID`、还是写了空串，三种在库里一模一样，只能去翻总管日志猜。
  现在节点在执行脚本前先把 **args 快照**存进 `playbooks[]`（`cor3_common::args_snapshot`，节点与服务器同一份实现）：
  key 排序、字符串按字符截 64、数组 4 项、对象 16 键、第三层折叠、密钥键与令牌形状的值打码成 `***`，
  空串原样留着（「给了但没填」和「压根没给」是两条结论）。
  服务器落库前**再压一次**（回执是外部输入，不能只信节点一遍），带进 `recentSkips`；
  面板「最近跳过」每条多一行，`参数未记录（老回执）` / `没给 args` / 具体值 三种分开说，
  悬停看完整 JSON。老回执不带 args 时**不补空对象**——把「没记录」伪造成「参数是空的」比不显示更坏。
  （155 项测试，零 warning）

- 2026-12-04 10:20 连续跳过自动告警：脚本表看得见「跳过比例」之后，问题变成「没人天天去看它」——
  跳过不报错、不变红、任务还是 `done`，所以在任何告警里都不会出现。
  现在同一份脚本**连着 3 条任务**都在跳（或 0 走 0 跳、一步没跑）就落一条 `playbook.skipping` 事件
  （每脚本每天一条，去重照 `workflow.stalled` 回查事件表，不另存状态），
  `overview.playbooks` 多出 `flagged`/`flaggedCount`/`streak`：脚本名、连续条数、这几条一共跳了几步与覆盖账号。
  口径上几处刻意：连的是**脚本**不是「账号 × 脚本」（同一参数在两个号上跳，根子是同一个）；
  一条任务里调同一脚本两次只算一轮（否则一份任务就能凑够「连续三条」）；
  一条干净跑完立刻清零；`noSteps` 一起算但比例给 `null`；
  **只告警不改任务状态**——标成失败会连带触发 G9 与空转停发，等于用一次参数没填对停掉整条工作流。
  面板黄色横幅扩成两段（空转在前、脚本跳过在后，后者附「多半是总管没把 `${参数}` 填进 args」），
  脚本表对应行标红「连续 N 次在跳」，表头汇总多一句「N 个连着跳」。
  （147 项测试，零 warning）

- 2026-12-04 08:55 脚本跳过汇总：`result.skippedSteps` 与 `playbooks[].skipped` 以前只躺在单条任务里，
  任务看着 `done`、实际那几步因为 `${参数}` 没填上根本没执行。现在按脚本名累计进
  `/api/admin/overview` 的 `playbooks`——执行次数、走了几步、跳过几步、跳过比例（跳过 / 总步数）、
  覆盖账号、最近三条跳过的任务；**按跳过比例排序**，比例高的排最前。
  `noSteps`（0 走 0 跳）单独标出来：那不是「跳过 0%」，是脚本加载完一步没走就失败，
  排序夹在「在跳」与「正常跑完」之间。数据源就是已结束任务的结果，不另存状态，
  历史任务立刻统计得到。面板新增「脚本（跳过比例）」表（表头一行「共跳过 N 步 / 今天 M 步 / K 个脚本在跳」），
  任务表的结果列直接红字标「跳过 N 步」，不用点开 JSON。
  （140 项测试，零 warning）

- 2026-12-04 07:40 部署演练：README 的「运行」改成按顺序走的「部署演练：从零到六个号」——
  网关 → 服务器 → 节点，每段末尾一条「起完必须看到」（网关要验「不带 key 401」，
  服务器要验「`/healthz` 是 ok 但 `/api/admin/overview` 去掉令牌 401」），
  另加三个密钥（master_key / 管理员令牌 / 注册码「谁生成 → 写在哪 → 谁用 → 串了的表现」）的对照表
  与三条「照做也起不来」的坑。
  **冒烟才发现的一件真事**：`COR3_SCHEDULER` 默认 `on`，账号一注册调度器 30 秒内就派活
  （先派 6 小时的卖值钱物品与 2 小时的收远征）——所谓「只读演练」在自己搭的环境里根本不成立，
  于是演练默认改成 `COR3_SCHEDULER=off`，核对清单第 21 项才是「打开调度器」。
  `docs/DEPLOY.md` 补服务器 17 个环境变量的默认值（顺手发现 `COR3_SCHEDULER_INTERVAL_SECS`
  从来没进过文档）、Windows 生成令牌写法、节点自检的真实输出（含「环境不可用」「扩展开关 403」
  这两种一看就像崩了的 WARN 怎么处理）、21 项核对清单。
  新增 `deploy_drill` 六项守卫：文档里的 `COR3_*` 必须真有人读、代码读的必须进文档、三段顺序、
  参数表三列、演练必须关调度器；`example_config_*` 三项守示例配置可解析且不默认 `allowOpen`。
  （135 项测试，零 warning）

- 2026-12-04 06:20 日志清单与下拉：新增 `GET /api/admin/logs`（管理员令牌）列出 `logs/` 里现成的
  `server-YYYYMMDD.log`——倒序、只给日期与字节数、**不读内容**，`node-*.log` / `*.txt` / 子目录一个不算；
  面板的日期从手输框换成下拉（选项带大小，今天还没写也列一条标「还没写」），
  默认今天、今天没有就选**有日志的最新一天**，手选过的那天如果还在不会被刷新冲掉；
  「只看 WARN / ERROR」做成前端过滤（原样留着 `logRaw`，勾选只重绘，不重新请求）。
  `compact` 直接给 `YYYYMMDD`，前端不用自己拼日期；`COR3_LOG_DIR=off` 时两条接口口径一致
  （都说「只能看 stdout」）。清单同样不开口子：读内容仍然只有 `GET /api/admin/log` 一条路。
  （126 项测试，零 warning）

- 2026-12-04 05:20 面板看日志：`GET /api/admin/log`（管理员令牌）返回当天 `server-YYYYMMDD.log`
  的末 N 行（默认 200、上限 2000），大文件只读末尾 256 KiB 并丢掉切开的半行，`truncated` 告诉面板
  「前面还有」；**文件名由服务器拼、`date` 只认 8 位数字**，四种穿越写法全 400，不需要事后过滤；
  无日志 404 并把期望的文件名说出来，`COR3_LOG_DIR=off` 时明说只能看 stdout。
  面板底部多一个可折叠的「服务器日志」块，展开即读、自动滚到底、可改行数与日期。
  顺带修掉一个冒烟才看出来的问题：**文件那一份原来带着 ANSI 颜色码**（`tail` 与面板里都是噪音），
  现在写入端把 SGR 转义滤掉（跨两次写入也能滤、别的字节不吞），读尾巴时对老文件再滤一遍。
  （122 项测试，零 warning）

- 2026-12-03 20:35 日志落文件：新增 `crates/logs`（服务器与节点共用），stdout 之外写
  `logs/server-YYYYMMDD.log` / `logs/node-YYYYMMDD.log`，每天一个、本地日期跨天自动换、留 7 天，
  换文件时顺手清过期的（**只删 `{前缀}-YYYYMMDD.log` 这一种名字**，目录里别的东西一个不碰）；
  `COR3_LOG_DIR=off` 关掉落文件、空串当没设；写文件失败只丢文件那一份、不拦启动；
  节点配置新增 `logDir`，`--check` 多一行「日志目录可写」（`off` 时显示「已关闭」）。
  以前服务跑起来 stdout 进虚空，「节点为什么没起来」只能靠人回忆。
  （107 项测试，零 warning）

- 2026-12-03 19:20 状态文件有了退路：每次**读得动**就留一份 `<原名>.prev.json`（同目录、逐字复制、只留最近一份，
  启动时覆盖），坏掉时 error 日志与 `state.recovered` 事件直接点名「可回退的那份在哪、什么时候的、多少字节、
  怎么退（`cp … ` 后重启）」，`details.rollback` 带 `file/at/atLocal/bytes/howTo`；首次启动不凭空造空副本。
  `docs/DEPLOY.md` 新增第 6 节「状态文件坏了怎么回退」（三类文件的分工表 + 三步，强调先停服务器再 `cp`，
  否则后台落盘会把空状态写进去把退路盖掉）。真实二进制冒烟：好文件启动后出现 `st.prev.json` → 写坏重启后
  日志/事件点名 `.prev.json` 与 `.bad-*` → 按提示 `cp` 回去重启，`accounts: ['seq1']` 回来且无新 `state.recovered`
  （97 项测试，零 warning）

- 2026-12-03 17:57 合并远端 `main`（`afe5a8c`）收敛分叉：远端那条「修服务器反复退出」直接建在
  `5663910` 上，与本地同主题但不等价——`store.rs` 在远端多出 `Store::path` 与 `persist()`，
  两边都没有调用点（落盘早已移到后台线程），本地在清零告警那轮已删，取本地版本免得死代码复活；
  README 远端停留在 78 项 / 5 脚本，本地已写到 91 项，取本地版本；`docs/INCIDENT-DEADLOCK.md`
  两边内容一致。合并后全量测试 91 项全绿。未改 remote、未 force push、未改写历史。

- 2026-12-03 18:15 状态文件损坏不再静默清空：`Store::open` 解析失败先把原件挪成
  `<原名>.bad-<本地时间>`（改名优先、失败退回复制、重名自动加序号），打 error 日志
  （文件/错误原文/字节数/备份路径）并落 `state.recovered` 事件（带 `emptyStart`），再以空状态启动；
  备份成功即挪走原件，第二次启动不会重复报、不会堆满 `.bad-` 文件。
  顺带给 `Db` 补容器级 `#[serde(default)]`：字段不全按默认值补齐，只有真读不懂才算损坏——
  否则以后每加一个字段，升级一次就等于把六个号清一次（原有那条「0 补成 48」的测试
  此前其实是「解析失败走默认值」碰巧过的）；README 新增「状态文件写坏了会怎样」一节（93 项测试，零 warning）

- 2026-12-03 16:50 脚本名口径对齐：抽出 `cor3_common::playbook_stem`（只认 `.json`，扩展名大小写不敏感），
  服务器 `playbook_names()` 改走它、不再把 `.yaml` 列进总管的名字清单（此前会出现「总管看得到、节点跑不了」，
  表现是回执里的「跳过 N 步」）；节点加载脚本改用 `playbooks::resolve` 按名字在目录里找文件，不再拼路径
  （名字带 `../` 也出不了脚本目录，`Upper.JSON` 这类大小写不再是「自检过、跑起来找不到」）；
  `--check` 对非 `.json` 只打 `[warn]` 不算失败；`docs/DEPLOY.md` 补「脚本库要跟节点一起拷」的核对命令
  （91 项测试，零 warning）

- 2026-12-03 15:30 `--check` 校验脚本目录：新增 `cor3_common::check_action`（从 `validate_task` 抽出来，
  任务与脚本共用一套红线）与 `validate_playbook`（解析 + 逐动作校验 + 拒空脚本/脚本套脚本/超 60 步）；
  节点新增 `playbooks::scan`，`--check` 多一行「脚本目录 N 个脚本通过」并对坏文件逐条点名，
  `.yaml` 报「节点读不了」；执行器加载脚本改走同一个 `validate_playbook`，坏脚本在执行第一步之前就失败；
  服务器那条脚本库测试也换成同一个函数（87 项测试，零警告）

- 2026-12-03 14:15 `cargo test` 清零告警（原 9 条），顺手删掉两处「留着就是后门」的死代码：`BitBrowser::close`（唯一能关掉指纹浏览器环境的入口）与 `link.rs` 里恒为假的 `busy` 标志（任务 inline await，跑到任务时回不到判断点）；`NodeConfig.allow_open` 是 `Executor` 那份的重复副本，删掉；`cdp::click_xy` 留用并写明理由；`--check` 多报一行「待补发回执 N 条」；新增 `crates/server/tests/hard_rules.rs` 两项（扫节点源码禁导航/刷新/关环境 + 扫描器反证）；冒烟验证 `--check` 通过/失败两条路径（80 项测试，零 warning）

- 2026-12-03 12:51 总管连败可见：失败累加连败数并存错误原文，`planner.failed` 事件头三次每轮一条、之后每小时一条（详情始终带 `streak`，不刷满事件表）；`/api/admin/overview` 新增 `planner` 段（连败数、最近错误、今日额度），面板头部「总管」标签 + 连败 2 次时的橙色横幅与 `curl /v1/models` 自查命令；暂停/额度用完的跳过不算失败；顺带修掉新装状态文件 `plannerDailyLimit=0` 导致「每天只调一次总管」的坑（78 项测试）

- 2026-12-03 11:37 网关故障切换写清楚：README 新增「换的是上游，不是模型」（白名单/预算/上限/速率四个维度逐条说明切换后不变，附两个常见误配：给备用上游另起名字、以为网关层 `max_budget` 能兜底）；`docs/GATEWAY.md` 加同名双上游小节与「把主上游指到死端口」的六步演练（含全部上游都打死时的反证）；`router_settings` 补 `cooldown_time: 30`；新增 `crates/server/tests/gateway_config.rs` 七项（含全仓字面密钥扫描）（72 项测试）

- 2026-12-03 10:35 换行符断根：新增 `.gitattributes`（`* text=auto eol=lf`，png/exe/key 标 `binary`），本仓库 `core.autocrlf` 改 `false`，53 个受控文件重新检出后全部 LF；新增 `crates/server/tests/line_endings.rs` 两项守卫（属性文件本身 + 全仓扫 CRLF）（65 项测试）

- 2026-12-03 09:20 空转自动停发：调度器每轮先算「最近连续失败」，同一账号 × 工作流连续 3 条没成就本轮不发（撤销不计也不打断、成一次即清零），每天每工作流最多一条 `workflow.stalled` 事件；`/api/admin/overview` 新增 `stalled`，面板顶部黄色横幅 + 工作流表「已停发」，横幅写明哪个号几次、怎么恢复；只跳工作流不封账号（63 项测试）

- 2026-12-03 07:35 工作流统计：`/api/admin/overview` 新增 `workflows`，按账号 × 工作流统计次数、成功率、平均耗时、最近结果；撤销不算分母，无 `started_at` 的不参与平均，跑过 3 次一次没成标「空转」并按问题优先级排序；面板新增「工作流」表（每账号一行，空转红字）（55 项测试）

- 2026-12-03 05:56 历史裁剪：每小时裁一次任务与账本（`COR3_KEEP_DAYS` 14 天 / `COR3_KEEP_TASKS` 3000 条），排队中与每账号最新结果不删、今日账本一条不删，裁完留 `state.pruned` 事件；`push_event` 也补上 500 条上限（此前只有内部路径限流）（51 项测试）
- 2026-12-03 04:47 暂停就真的停：调度器在全局暂停时不再派活，`set_paused(true)` 同步撤销队列里排着的任务（新状态 `cancelled`，不算失败、不进 G9）；节点掉线导致排队超 30 分钟的任务也作废，恢复后不补跑积压（48 项测试）
- 2026-12-03 03:17 脚本参数接进两端：总管提示词写清 `args` 与 `${名字}`（不给参数就整步跳过、不许编单号），动作表补上 `args` 字段；节点把脚本执行情况写进回执（`playbooks` 明细 + `skippedSteps`），失败与护栏中断也带着，中途报错也能看出跑到第几步（44 项测试）
- 2026-12-03 02:20 脚本参数 `${名字}`：整串占位保留类型、文字里按拼接、缺参整步跳过；`market-refresh` 补上“刷新 → 接单 → 完成”闭环（不给 `jobId` 就只刷新）；`observe_page` 诊断字段 `functions`/`storageKeys` 收进封闭表并修掉 `chrome.storage.sync` 的 Promise 误用（40 项测试）
- 2026-12-03 13:25 修服务器反复退出： 让任何一处 panic 直接杀掉进程且不留日志；改 unwind、锁中毒容忍、加 panic hook，服务改用 :loop 包装启动
- 2026-12-03 08:55 LiteLLM 装好并跑通（127.0.0.1:4000，白名单与鉴权已验证）；发现它的 `max_budget` 必须 PostgreSQL 才生效、明确拒绝 sqlite，改成服务器侧的应用层预算闸（每天 48 次调用，`COR3_PLANNER_DAILY_LIMIT` 可调）
- 2026-12-03 08:05 页面判定改成看内容（找 `FREEL_` 编号）而不是看 URL——进游戏后地址栏可能还停在 cor3.gg；调度器改成重任务优先，修掉 monitor 每 10 分钟占账号导致 2h/6h 任务永远排不上的问题；新增 `docs/GATEWAY.md`
- 2026-12-03 05:50 修服务器卡死：状态落盘移出锁、事件表 500 条、evidence 不再存 base64；CDP 连接与 RPC 加超时；release 改 thin LTO（fat LTO 一次编译 40 分钟）。B 机用 CuAgent 的 `/exec` 完成全自动部署，六个号同时在线（见 `docs/INCIDENT-DEADLOCK.md`）
- 2026-12-03 02:50 定时自动刷落地：服务器调度器 + `ext_trigger` 动作（5 种封闭工作流）+ 任务超时回收。三个号实测自动接单：seq1 6,504→7,747 CR，seq3 6,799→7,863 CR（41 项测试）
- 2026-12-03 01:52 关掉自动打开环境、新增护栏 G10（禁刷新/导航）、页面选择优先 `os.cor3.gg`、`observe_status` 改为直接读右上角账号面板（不开终端）。三个号实测读到 6,504 / 3,600 / 6,799 CR（34 项测试）
- 2026-12-03 01:00 `expect` 判定落地：回执落库时按 `anyOf` 里的指标与前值比较，写进 `result.expectMet`；取不到值记 `null`，不猜（31 项测试）
- 2026-12-03 01:12 新增 `docs/DEPLOY.md`：网关/服务器/节点三段部署、链路验证、护栏验证、故障排查表
- 2026-12-03 01:08 新增三个脚本（市场刷新、卖货、远征收取）与 `playbooks/README.md`；网关 YAML 加同名 fallback 上游；面板加「今日收益」「最近任务」两列；节点加 `--check` 自检（32 项测试）

## 未推送

网络不通时，提交留在本地，攒着下次一起推。每行写清本地提交号与原因。

- `eb57f56`（连续跳过告警）2026-12-04 10:25：3 次 `git push` 全是**零输出被 timeout 杀掉**（rc=124，
  60 秒一次，输出文件 0 字节，一句提示都没有）；同一刻 `git ls-remote origin main` 秒回 `afe5a8c`
  ——读通写不通，**全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `e8f9165`（脚本跳过汇总）2026-12-04 09:02：3 次 `git push` 全失败——
  第 1、2 次都是 `Recv failure: Connection was reset`（各隔 10 秒），
  第 3 次 100 秒零输出被 `timeout` 杀掉（rc=124）；同一刻 `git ls-remote origin main` 秒回 `afe5a8c`
  ——读通写不通，**全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `820e05b`（部署演练 + 参数对照表）2026-12-04 07:52：3 次 `git push` 全失败——
  第 1、2 次都是 90 秒零输出被 `timeout` 杀掉（rc=124，一句提示都没有），
  第 3 次 `Recv failure: Connection was reset`；同一刻 `git ls-remote origin main` 也是同样的
  `Connection was reset`，所以是**整条链路不通**，不是凭据（全程没有 401）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），网络恢复后 `git push origin main` 一次推上去即可，
  不需要 merge、不需要 rebase。

- `858fe0e`（日志清单 + 日期下拉）2026-12-04 06:25：3 次 `git push` 全失败——
  第 1 次 `Recv failure: Connection was reset`；第 2 次 60 秒零输出被 `timeout` 杀掉；
  第 3 次又是 `Recv failure: Connection was reset`。这轮连**读方向也残缺**：同一刻
  `git ls-remote origin main` 报 `fatal: expected flush after ref listing`（数据只收到一半），
  所以是整条链路不稳，**全程没有 401**。按规程未改 remote、未 force push、未动凭据文件，
  重试满 3 次即停。本地与远端没有分叉（远端仍停在 `afe5a8c`），网络恢复后
  `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `36aa3d6`（面板看日志 + 文件去颜色码）2026-12-04 05:20：3 次 `git push` 全是
  `Recv failure: Connection was reset`（每两次之间等 10 秒），第 3 次之后同一刻
  `git ls-remote origin main` 也变成 `Failed to connect to github.com:443 after 21058 ms`
  ——这一轮是**整条链路不通**，不是凭据（全程没有 401）。按规程未改 remote、未 force push、
  未动凭据文件，满 3 次即停。本地与远端没有分叉（远端仍停在 `afe5a8c`），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `5b8653b`（日志落文件）2026-12-03 20:45：3 次 `git push` 全部 60 秒零输出被超时杀掉（rc=124，
  一句提示都没有），同一刻 `git ls-remote origin main` 秒回 `afe5a8c`——读通写不通，
  **全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，重试满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `18dc468`（状态文件损坏后可回退）2026-12-03 19:25：3 次 `git push` 全失败，两种表现——
  第 1 次 `Recv failure: Connection was reset`，第 2 次 75 秒零输出被超时杀掉（rc=124），
  第 3 次 `Failed to connect to github.com:443 after 21415 ms`。同一刻 `git ls-remote origin main`
  也是 `Connection was reset`——这轮**整条链路不通**（不是凭据：全程没有 401）。
  按规程未改 remote、未 force push、未动凭据文件，重试满 3 次即停。
  本地与远端**没有分叉**，只是一串线性领先的提交（条数每轮都变，不写死），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `20a085f`（合并远端 `afe5a8c`）与 `b849c11`（状态文件损坏不再静默清空）2026-12-03 18:20：
  本轮 4 次 `git push` 全部失败，三种表现——第 1 次 90 秒零输出被超时杀掉；
  第 2 次 `GIT_CURL_VERBOSE=1` 显示 TLS 握手就花了 **90 秒**（`Trying 57.155.223.240:443`
  → `ALPN: server accepted http/1.1`），请求头刚发完就
  `schannel: server closed abruptly (missing close_notify)`；第 3、4 次又是零输出超时。
  同一刻 `git ls-remote origin main` 秒回 `afe5a8c`（读通写不通），所以不是凭据（全程没有 401），
  是这条链路对上传方向不通。按规程未改 remote、未 force push、未动凭据文件。
  **分叉已经合上了**：本地与远端现在没有分叉，只是一串线性领先的提交（本轮新增 3 条：
  合并、功能、本条记录），网络恢复后 `git push origin main` 一次推上去即可，不需要再 merge、不需要 rebase。

- `08504dc`（脚本名口径对齐）2026-12-03 16:52：3 次 `git push` 仍不通，但这次**没有 401**——
  第 1 次 60 秒零输出被杀，第 2 次 `GIT_CURL_VERBOSE` 显示 `Trying 20.205.243.166:443` 后
  `Failed to connect ... after 21091 ms`，第 3 次又是 60 秒零输出；同一刻 `git ls-remote origin main`
  秒回 `afe5a8c`（读通写不通）。按规程未改 remote、未 force push、未动凭据。
  **注意这次有分叉**：远端 `main` 已到 `afe5a8c`（另一条线的「修服务器反复退出」，直接建在 `5663910` 上，
  与本地 `2c992e1` 同主题但内容不等价——`store.rs` 那条带了 467 行改动，本地这条只有 22 行）。
  本地比远端多 29 条、远端多 1 条，网络恢复后不能直接 push，要先 `git fetch && git merge origin/main`
  看冲突（`store.rs`、`README.md`、`docs/INCIDENT-DEADLOCK.md` 三处会撞），合并后重跑 `cargo test` 再推。
  这条分叉是两条线并行改同一批文件造成的，和换行符无关（`.gitattributes` 已经挡住了那种）。
  **（已处理：见本表最上面 `20a085f`，2026-12-03 17:57 已合并，只剩「本地领先」不再是分叉。）**

- `ade6a77`（`--check` 校验脚本目录）2026-12-03 15:35：3 次 `git push` 全是
  `Recv failure: Connection was reset`，第三次 60 秒超时被杀；同一刻 `git ls-remote origin main`
  也是同样的 reset——这次是**整条链路不通**，不是凭据（没有出现 401）。按规程未改 remote、未 force push。
  本地比远端多 26 条，包含之前攒着的 24 条。网络恢复后 `git push origin main` 一次推上去即可，
  本地与远端没有分叉（远端从未走到本地之外的提交），不需要 rebase。
  若这次恢复后出现 **401**，那就是凭据又过期了（`~/.git-credentials` 里 github 那条仍是
  `Dec 3 00:45` 的 `x-access-token`），需要换一个有效 PAT 或 `gh auth login`。

- `6059e5c`（清零告警）2026-12-03 14:22：还是 **401**，第四次了，原因没变。
  `GIT_CURL_VERBOSE=1` 显示 `GET .../info/refs?service=git-receive-pack` 回
  `HTTP/1.1 401 Unauthorized`，随后 push 挂住（45 秒超时杀掉）；同一刻
  `git ls-remote origin main` 匿名读正常返回 `afe5a8c` —— 读通写不通，卡在凭据。
  `~/.git-credentials` 里 github 那条仍是 `Dec 3 00:45` 写的 `x-access-token`（已失效），
  本机没有 `gh`。按规程未改 remote、未 force push、未动凭据文件。本地比远端多 24 条。
  **换掉这条凭据（有效 PAT 或 `gh auth login`）之后 `git push origin main` 一次推上去即可**，
  本地与远端没有分叉、无需 rebase；在那之前重试只会再撞 401。

- `1397862`（总管连败可见）2026-12-03 13:07：还是 **401**，和 11:37 那次一模一样。
  `GIT_CURL_VERBOSE=1` 显示 `GET .../info/refs?service=git-receive-pack` 回
  `HTTP/1.1 401 Unauthorized`，随后 push 挂到超时（20 秒与 40 秒两次都在 401 之后就没了声音）。
  `~/.git-credentials` 仍是 `Dec 3 00:45` 写入的 `x-access-token`，本机没有 `gh`，
  匿名 `git ls-remote` 正常读。按规程未改 remote、未 force push、未动凭据文件。
  **凭据没换之前不用再试**：401 是确定的，每次只会白等。本地比远端多 21 条。
  换 PAT 或 `gh auth login` 之后 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。

- `2809367`（网关故障切换写清楚）2026-12-03 11:37：又是 **401 Unauthorized**，不是链路问题。
  `GIT_CURL_VERBOSE=1` 显示 `GET .../info/refs?service=git-receive-pack` 直接回
  `HTTP/1.1 401 Unauthorized`（`www-authenticate: Basic realm="GitHub"`），
  同一刻 `git ls-remote` 匿名读正常返回 `5663910`。`~/.git-credentials` 里 github 那条是
  `x-access-token`（安装令牌，`Dec 3 00:45` 写入，已失效），本机无 `gh`。
  按规程未改 remote、未 force push、未动凭据文件，3 次重试后停止。本地比远端多 19 条。
  **下次先修凭据**（换一个有效 PAT 或装 `gh` 登录），否则重试只会再撞 401。

- `f7cb0bd`（换行符统一）与 `b4090bf`（README）2026-12-03 10:35：四种表现混在一起，都不是我们这边能改的。
  第一次 `git push` 无输出，`GIT_CURL_VERBOSE` 显示握手正常后直接 `HTTP/1.1 401 Unauthorized`——
  `~/.git-credentials` 里 github 那条是 `x-access-token`（安装令牌，已过期），本机无 `gh`、环境变量里也没有可用令牌；
  隔 10 秒重试两次，又变成 `Recv failure: Connection was reset`（schannel error 56）。fetch 是匿名读，所以一直正常。
  按规程未改 remote、未 force push、未动凭据文件，重试已满 3 次即停。
  凭据更新 + 网络恢复后 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。

- `7f45392`（空转自动停发）2026-12-03 09:30：3 次 `git push` 全失败——两次
  `Recv failure: Connection was reset`，第三次 `Failed to connect to github.com:443`（21 秒超时）；
  同一刻 `git ls-remote` 也连不上，说明整条链路断了，不是凭据问题（此前一次 push 走通过，
  远端已到 `5663910`）。未改 remote、未 force push。本地比远端多 13 条（含本轮之前合并的重复副本）。
  网络恢复后 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。
- `b607fa7`（工作流统计）2026-12-03 07:44：3 次 `git push` 各 100 秒无任何输出，超时杀掉；
  同一刻 `git ls-remote` 秒回 `3875424`（读没问题，是上传方向不通）。提交都在本地，含上一批。
  本地比远端多 8 条：`b607fa7`、`7079a77`、`26b00b3`、`1a1f39e`，以及上次合并时保留下来的
  `1dee220`、`bc70397`、`d5b5350`、`7520deb`（与远端同内容的第二份历史）。推上去之后
  GitHub 上会看到内容重复的两条线，这是「不合、不改写历史」的代价，功能不受影响。
- `1a1f39e`（历史裁剪）与 `7520deb`（合并远端）2026-12-03 05:56：`git push` 重试 8 次全部失败。
  `github.com:443` 时通时不通——`Recv failure: Connection was reset`、`Failed to connect`（21 秒超时）；
  能连上的那几次，push 在发对象阶段卡死（输出重定向到文件后 100 秒仍是空的，被超时杀掉），
  而同一时刻 `git ls-remote` 正常返回 `3875424`。凭据没问题，是链路对上传不通。
  下次网络稳时 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。

（`bc70397` 那条 401 已翻篇：凭据后来恢复，远端 `3875424` 已含这批内容。
  该提交与本地的 `1dee220` 内容逐字节一致，只是远端按 CRLF、本地按 LF 存的，
  整文件看起来全变了。用 `--ignore-cr-at-eol` 比对为空后按 merge 合上，没有 force push、没有改写历史。
  想根治换行符问题，得加 `.gitattributes`（`* text=auto eol=lf`）再统一 renormalize，
  那是一次动所有文件的大改，留到专门一轮做。）
