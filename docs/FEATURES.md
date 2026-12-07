# 功能清单与测试覆盖

> 这两节原本在 `README.md` 里，2026-12-07 把 README 砍成产品首屏时**被误删了**
> （同一批误删的还有「还没做」，那个第二天就恢复了；这两节直到 12-08 才被找回来）。
> 搬到这里而不是塞回首屏：README 是给第一次打开的人看的，
> 他要的是「这是什么、怎么跑起来」；而下面这些是「它到底做到了什么程度」，
> 属于查证用的材料。
>
> **注意**：下面的测试项数（201）是当时的数字，现在更多（见 CI 徽章）。
> 具体项数以 `cargo test --all` 的实际输出为准，这里保留原文是为了不破坏当时的判断依据。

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
| 脚本库 | 9 个：6 个在派（状态快照、每日任务、市场刷新、卖货、远征收取、保活），3 个是「动作细版」（`*-steps`，逐个调 `__cor3*` 函数，标着待现场核实、总管不派）；`${参数}` 由任务填，缺参的步骤自动跳过；执行/跳过步数写进回执；`playbooks/README.md` 标出待现场核实的函数名 |
| 脚本名口径 | 完成：服务器列给总管的脚本名与节点能跑的一组，只认 `.json`（`cor3_common::playbook_stem`）；节点按名字在目录里找文件而不是拼路径，名字带 `../` 也出不了脚本目录 |
| 节点自检 | `cor3-node --check node.json`：不开浏览器，检查配置、密钥、目录、服务器端口、令牌，报出 spool 里待补发的回执条数，并把 `playbookDir` 里每个脚本按动作表验一遍（少拷/写坏/`restore` 当场点名；非 `.json` 只提示不算失败） |
| 状态文件损坏 | 完成：每次读得动就留一份 `<原名>.prev.json`（可回退）；读不出来时把原件挪成 `<原名>.bad-<时间>`、打 error 日志、落 `state.recovered` 事件（带错误原文、备份路径、可回退的那份与其时间），再以空状态启动；字段不全（老版本写的）按默认值补齐，不算损坏 |
| 日志落文件 | 完成：stdout 之外再写 `logs/server-YYYYMMDD.log`（节点是 `node-YYYYMMDD.log`），每天一个、跨天自动换、留 7 天；`COR3_LOG_DIR=off` 可关；写不进去只影响文件那一份、不拦启动；`--check` 报「日志目录可写」 |
| 面板看日志 | 完成：`GET /api/admin/log`（管理员令牌）返回当天 `server-YYYYMMDD.log` 末 N 行，面板底部可折叠；文件名由服务器拼、`date` 只认 8 位数字，路径穿越没有入口；大文件只读末尾 256 KiB；`COR3_LOG_DIR=off` 时明说「只能看 stdout」；另有 `GET /api/admin/logs` 列出 `logs/` 里现成有哪几天（日期+大小、倒序、不读内容），面板日期改成下拉、今天有就默认今天否则选有日志的最新一天，可勾「只看 WARN/ERROR」（前端过滤，不重新请求） |
| 部署演练 | 完成：README 按「网关 → 服务器 → 节点」排好顺序并给三段各自的「起完必须看到」；三个密钥（master_key / 管理员令牌 / 注册码）的参数对照表写在同一处，附「串了的表现」；`docs/DEPLOY.md` 补服务器 17 个环境变量的默认值与说明、21 项核对清单、Windows 生成令牌写法；演练默认 `COR3_SCHEDULER=off`（否则账号一上线就派卖货） |
| 脚本跳过汇总 | 完成：`/api/admin/overview` 的 `playbooks` 按脚本名累计执行次数、走了几步、跳过几步与跳过比例（跳过 = `${参数}` 没填上、那一步没执行，任务却仍是 `done`）；按跳过比例排序，`noSteps` 单独标「一步没跑」，`recentSkips` 点名最近三个任务；面板新增「脚本（跳过比例）」表，任务表的结果列直接标「跳过 N 步」 |
| 脚本连续跳过告警 | 完成：同一份脚本**连着 3 条任务**都在跳（或一步没跑）就落一条 `playbook.skipping` 事件（每脚本每天一条，去重照 `workflow.stalled`），`overview.playbooks.flagged` 给脚本名、连续条数、这几条一共跳了几步、覆盖哪些账号；面板黄色横幅点名脚本与「多半是总管没把 `${参数}` 填进 args」，脚本表里标红「连续 N 次在跳」；**只告警不改状态**——跳过不是失败 |
| 跳过的原因 | 完成：节点把每份脚本**实际收到的 args 快照**写进回执 `playbooks[].args`（`cor3_common::args_snapshot`：key 排序、字符串 64 字符/数组 4 项/对象 16 键封顶、密钥键与令牌形状的值打码），服务器落库前再压一次并带进 `recentSkips`；面板「最近跳过」直接写出这一轮的参数，并分开说「参数未记录（老回执）」/「没给 args」/具体值 |
| expect 判定 | 完成：任务可带 `expect`，回执落库时按 `anyOf` 与**这条任务开始前**的读数比较，写进 `result.expectMet`（`true`/`false`/`null` + 每条的当时值与基数）；不达标只记录、不改任务状态；总管提示词允许模型带 `expect`，落库前过白名单（认不出的指标整条丢掉）；三种指标都必须是节点真读得到的（`credits` / `renown` / `progress`，最后一个来自面板 `[n/m]`）；`overview.expects` 按今天/累计数达标、未达标、无法判定，面板概览给数字、任务表标「达标 / 未达标 / 无法判定」 |
| 连续未达标告警 | 完成：同一账号 × 同一工作流最近连续 3 条判定未达标就落 `expect.unmet`（每工作流每天一条），`overview.expects.flagged` 给账号、工作流、连续条数、没满足的指标；**只告警不停发**；`overview.expects.adoption` 给**两个**分母——`ended/checked/rate`（今天跑完的全部任务）与 `judgeable/judgeableRate`（其中跑完真有读数可比的，顶层动作或脚本展开后有 `observe_status`），面板概览一格「expect 采纳」用后者，低于 10% 标黄——回答「告警为什么没响」 |
| 调度器带预期 | 完成：调度器建的六条工作流各有自己的 `expect`，只写在该「读得到数」的那几条上（`auto-jobs`、`valuable-seller` 判余额涨没涨；`monitor`/`keep-alive`/`refresh-markets`/`collect-all` 不写，回执里没有可判的数）。两条守卫：带 `expect` 的工作流动作里必须有 `observe_status`；调度器写的预期必须能过总管那套 `sanitize_expect`（两边入口不同，规则不许分叉） |
| 缺预期告警 | 完成：采纳率只在面板上看得见，没人盯面板时「一批任务全都没带 expect」不留痕迹。同一账号 × 同一工作流最近连续 3 条「判得动却没带 `expect`」落一条 `expect.missing`（每账号 × 每工作流每天一条），`overview.expects.missing` 给账号、工作流、连续条数与「靠什么读到的数」（`reads`），面板黄条点名；**只告警**，不停发、不改状态、不进达标率分母。口径更窄：读不到数的任务既不计数也不打断；`monitor`/`keep-alive`/`refresh-markets`/`collect-all` 这些「按设计就不带预期」的整条跳过，名单从 `default_jobs()` 推导而不是手抄 |
| 告警先后 | 完成：四种告警（空转 / 跳过 / 未达标 / 缺预期）每一条都带 `since`——这一串连续的**第一条**何时结束（恒 `<= lastAt`），与 `lastAt`（最近一次）分开给；面板把四条合成**一条**带子，按「拖了多久」排序，最久的排最前，每条写明「拖了 3 天 / 2 小时 / 30 分钟」，缺 `since` 的老数据沉到最后而不是冒充「刚发生」；`workflow.stalled` / `playbook.skipping` / `expect.unmet` / `expect.missing` 四个事件里也带上 `since`，事后回看才知道拖了多久 |
| 告警清单 | 完成：`/api/admin/overview` 的 `alerts` 把四种告警合成**一张**清单（`kind` / `account` / `accounts` / `workflow` / `script` / `streak` / `since` / `lastAt` / `entries`），按 `since` 升序排好，`alertsCount` 给条数；空转按工作流合并成一条（`streak` 取最严重的号、`since` 取最早的号），跳过连的是脚本（`account` 为 `null` 而不是空串）。面板只渲染，不再自己 merge、不再自己 sort——「现在有几条待处理」换到哪儿数都是同一个数 |

## 测试

```bash
cargo test
```

**228 项**（2026-12-08 实测，按 crate 分）：

| crate / 测试文件 | 项数 | 主要覆盖 |
|---|---|---|
| cor3-common | 26 | 动作表、脚本参数、参数快照、护栏规则、脚本校验、行尾守卫 |
| cor3-log | 21 | 日志落文件、跨天换名、过期清理、可写探针 |
| cor3-node | 45 | 执行器、脚本目录扫描、回执暂存、配置示例、环境变量覆盖、扩展目录检查、BB 错误分类 |
| cor3-server（lib） | 109 | 存储、总管解析、脚库、调度器、面板、告警合并、expect 判定 |
| dmin_log | 5 | 日志接口（末 N 行、日期列表、路径穿越） |
| deploy_drill | 8 | 文档与实现一致：三段顺序、参数对照、环境变量、README 待办节 |
| gateway_config | 7 | 同名双上游、字面密钥扫描（自带反证） |
| hard_rules | 2 | 绝不导航/刷新/关环境（文本扫描 + 反证） |
| line_endings | 2 | .gitattributes 与全仓 LF |
| ws_flow | 3 | 端到端：注册、领任务、交回执、注册码校验无副作用 |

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

其中 `expect_*` 一批守着判定本身：前值必须是这条任务**开始前**的余额（走 `finish_task` 走一遍，
账本先写后取就会变成自己跟自己比）；没设 expect 的任务不进分母，达标/未达标/判不出来分开数，
未达标的那几条点名并带上没满足的子句；余额跌了任务仍是 `done`、账号仍是 `idle`
（改了状态会连带 G9 与空转停发）。`prompt_explains_expect` / `expect_from_the_model_is_whitelisted` /
`decision_carries_expect` 三项守着总管那一头：提示词必须写出这个字段，模型给的 expect 只收
`credits`/`renown`/`progress` 与五个比较符，认不出来的整条丢掉，一条不剩就当没写；
而且提示词里**不许再出现 `dailyDone`**——回执里从来没有那个字段（见下面「判不出来的指标」）。

其中「连续未达标」六项守着告警的口径：两条不报、三条才报；达标一条就清零、只数最近那一段；
`met: null` 既不计数也不清零（不然一条忘了带 `observe_status` 的任务就能把连续洗白）；
换个号、换条工作流不许串成一条；事件每账号 × 每工作流每天一条，且那三条任务仍然是 `done`、
账号仍然 `idle`。`scheduler_reports_expect_that_keeps_missing` 从 tick 里走一遍：第一轮落一条、
下一轮不重复写，**并核对那条工作流照常发**——空转那条会跳过，未达标不许停发。
`expect_adoption_counts_all_finished_tasks` 守着采纳率的分母（含不带 expect 的任务），
`expect_adoption_also_counts_the_judgeable_denominator` 守着第二个分母：动作里没有 `observe_status`
的任务只进全量分母、不进「判得动」那个（4 条跑完、2 条判得动、1 条带 expect → `rate` 25%、`judgeableRate` 50%），
`judgeable_follows_playbook_steps_not_just_top_level_actions` 守着「脚本里的那一步也算判得动」，
`playbooks_reading_status_reads_steps_not_names` 守着它按**文件内容**判而不是按名字猜
（真实脚本目录里 `valuable-sell.json` 只截图，必须算判不动）；
节点那三项 `status_from_panel_*` 守着 `progress` 的来源：真实回包里 `"24"` 是字符串也要认、
没读到 `[n/m]` 时**不许写 0**、没有余额就整条读数作废（否则会记出一笔「余额归零」的假账）。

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

`playbooks::scan` 六项守着自检的落点：好脚本计数、坏脚本点名（含原因）、目录不存在不 panic 只报错、
「自检说通过的名字执行器都找得到」、待核实的脚本照样算通过但要单独列出来（能跑 ≠ 可以派）；
`repo_playbooks_all_pass` / `repo_steps_playbooks_stay_pending` 直接把仓库里那 9 个脚本过一遍扫描器，
脚本或动作表被改坏、或者谁把 `pending` 悄悄删了这条先红。

其中「脚本文件两种写法」三项守的是本轮新增的口径：裸数组仍算已核实、对象形式要把 `note`/`pending`
读出来（去重、空白裁掉）、`pending` 里挂一个谁都不调用的名字要报错（备注过期比没写更糟），
字段写错要说清是哪个字段（不是一句「data did not match any variant」）。
总管那一侧 `only_verified_playbooks_may_be_dispatched` 守着「不派」是真的：名字不在清单里就拒，
观察类动作不受影响。


脚本名的规则只有一份（`cor3_common::playbook_stem`）：只认 `.json`、扩展名大小写不敏感，
`.yaml` / `.md` 都不算脚本。**服务器列名字给总管、节点判断该读哪个文件，用的是同一个函数**——
以前服务器把 `.yaml` 也列进名字清单，目录里多放一个 YAML 就会出现「总管看得到、节点跑不了」，
而且失败表现是回执里的「跳过 N 步」，看着像参数没给对。
节点读脚本也不再拼 `路径/名字.json`，而是按名字在目录里比对文件名（`playbooks::resolve`）：
名字里带 `../` 出不了脚本目录，`Upper.JSON` 这种大小写在 Windows 上也不再是「自检过、跑起来找不到」。

脚本的执行情况会进回执：结果里有 `playbooks: [{"name":"daily-ops","ran":4,"skipped":0}]` 与 `skippedSteps`，
失败与护栏中断的结果也带着这两个字段。看到「跳过 2 步」就是参数没对上，不是跑成功了。

### 「这个函数我没验过」也是一种状态

脚本库里最需要写下来的一句话是「这个 `__cor3*` 函数名我没在真实环境核对过」，
而 JSON 没有注释。所以脚本文件除了裸动作数组，还可以写成带备注与待核实清单的对象：

```json
{"note":"来自旧交接文档，未在当前版本核对","pending":["__cor3ValuableSellItems"],
 "steps":[{"do":"helper_call","fn":"__cor3ValuableSellItems","args":[]}]}
```

裸数组照旧，等于「已核实、没有备注」。`pending` 不是摆设，它有两处硬后果：

- **服务器不把它列给总管**；而且 `accept` 会把模型返回的脚本名对着这份清单再核一遍——
  模型编个名字、或者指到待核实的脚本，都会被拒（`rejected` 里写明「不在可派清单里」）。
  不核这一遍的话，「不派」只是一句建议：名字清单在提示词里，模型完全可以不看。
- **`cor3-node --check` 逐条点名**，连备注一起打，例如
  「脚本 valuable-sell-steps 4 个函数名待现场核实：… / 核实后从 pending 里删掉这些名字，总管才会派它」。

为什么非拦不可：这类脚本语法没问题、能跑起来，只是 `helper_call` 在页面里找不到函数、
任务按 `unknown` 结束。一串 `unknown` 会让那条工作流连续失败，最后被「空转停发」——
表现是系统自己把自己关了，而日志里只有一串 unknown，极难反查到「是函数名写错了」。

所以细粒度那一版（`*-steps`）现在是**能手工跑、但不能被派**：核实只能人做，
而人需要一条能跑的路（`playbooks/README.md` 里给了手工下发的 curl 与五步核实流程）。

`pending` 里也不许挂幽灵：写了名字却没有一步在调用它，自检验证不过——
那种备注会一直挂着，让整份脚本永远停在「待核实」而没人看得出为什么。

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

