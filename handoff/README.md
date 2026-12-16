# Todo 与白板离线交接 v4

发布者只分发本目录的 `handoff.cjs`、`closure.cjs`、`test.cjs`、`example.cjs`、`README.md`。无需 npm 安装，建议 Node.js 18 及以上。将这些文件复制到任意工作目录运行。不要打包生成的样例、计划、日志或本机清单。输入必须预先脱敏，计划包含项目键、任务键、标题和必要的卡片标识。只使用可信本地普通文件。

```sh
node test.cjs
node example.cjs
```

示例命令会在当前工作目录新建独立目录并打印路径。将下方 `DEMO` 替换为该路径。快照有效一小时。预期焦点为 `demo/verify`，白板依次为 `update`、`create`、`hold`。

```sh
node handoff.cjs plan "DEMO/tasks.json" "DEMO/cards.json"
node handoff.cjs plan "DEMO/tasks.json"
node handoff.cjs audit "DEMO/tasks.json"
```

标准输出为 JSON。退出码 0 仅表示生成结果成功，逐项检查 `hold`。1 表示读取、解析或输入校验出错。2 表示旧版、缺失版本、过期、未来快照或项目修订落后，当前状态统一 `unknown`，没有同步操作。`audit` 只做汇总，`historicalFlags` 可重叠，不代表当前状态。它不核对远端版本，也不生成计划。离线工具不联网、不派工、不更新 Todo 或白板。

## 输入契约

两个 JSON 根对象都有 `schema: 4`、`project`、正整数 `revision`、带时区的 ISO 时间 `asOf` 和 `expiresAt`。本机时间需在有效期内。任务清单的 `revision` 是单调递增的项目版本，远端快照的 `revision` 是导出版本。另用 `lastRevision` 表示已知同步到远端的最新项目版本，首次可为 0。请勿靠修改时间或版本重新激活历史记录。

任务清单含 `tasks` 数组。每项必填永久唯一 `id`、脱敏 `title` 和相对路径数组 `scopes`。项目和任务键区分大小写，使用字母、数字、下划线、连字符和非首位点号。稳定键为 `project/id`，标题或顺序变化后继续沿用。只读任务用空数组。路径按目录段、大小写无关和正反斜杠判断父子重叠，禁止绝对路径、通配符和 `..`。请先统一链接别名。除已结束且未运行的任务外都保留范围，重叠双方进入 `hold`。

状态按优先顺序判断。`stopped:true` 人工停止并取消焦点，`failed:true` 失败需修复，只有明确的 `repairOwner` 表示修复已接手，原 `owner` 不算。其后依次为 `blocker` 非空阻塞原因、`accepted:true` 已验收、`delivered:true` 待验收、`running:true` 有本次快照的运行证据、`owner` 已分配、其余无人承接。输入方必须核实运行证据。沉默时长不参与判断。

`todo` 为本次建议清单。焦点按待验收、失败未接手、运行中、修复已接手、已分配、无人承接排序，同级按输入顺序。冲突、停止、阻塞、完成项不占焦点。没有可推进项时 `focus` 为 null。`in_progress` 只标记本会话建议焦点，实际任务状态见 `state`。合入现有 Todo 时保留无关条目，不整表覆盖。

## 白板交接

`board` 是逐项待核对清单。远端文件必须明确 `complete:true`，且 `cards` 为全量卡片数组。没有文件、过期、项目不符、卡片缺键或远端 ID 重复时全体暂缓。只有确认完整的空数组才代表没有卡。先人工核对旧卡归属并补齐稳定键，避免重命名后重复建卡。

每张卡提供 `key`、远端 `task_id`、最后同步的项目 `revision`、当前 `title`、`status`、最新 `updated_at` 和上次成功读回时保存的 `baseHash`。摘要算法为 UTF-8 `JSON.stringify([title,status])` 的 SHA-256 小写十六进制。禁止用当前人工修改后的内容倒推旧基线。

- `create` 只建议补缺，`skip` 表示受管字段一致。
- `update` 只建议修改 `fields` 中的标题和状态，沿用 `task_id`。保留 Markdown、清单和其他字段。执行前重新读取核实 `expected_updated_at`、`ifRevision` 和 `ifMatch`。读回吻合后才保存新基线。
- `hold` 表示暂停操作，查看 `reason`。人工差异、缺少基线、同版本分歧、更新版本、重复键、停止或范围冲突都不覆盖。重新核实归属、手工合并并导出新快照后再生成计划。

无持久队列或锁。实际同步由唯一维护者另行核准并逐项读回。重复运行不会自行写入任何远端数据。

## 全量交接与结束核对

```sh
node handoff.cjs reconcile handoff.json
```

此入口补足组件完成后无人续接的核对。它只读输入并输出建议，不执行任何派工或源记录修改。此次按用户要求仅实现和读回代码，未运行该新入口或代码测试，旧测试日志不代表新入口通过。

输入沿用根对象的 schema、project、revision、asOf、expiresAt，`tasks` 是原目标的完整任务清单。每项新增稳定 `key`、当前 `attempt`、`originalOwner`、`originalSession`、`scopes`、`dependsOn` 任务键数组和 `acceptance` 数组。验收项含 `id`、`kind`、`accepted`、`evidence`，至少一项 `kind: business`，每项通过均需证据，组件验收不代替业务结果。人工停止设 `stopped: true`，取消设 `cancelled: true`，全项目停止可放根对象。

根对象还需 `todos`、`cards`、`receipts` 三个完整快照，每个含 schema、project、revision、asOf、expiresAt、complete 和 items。每个来源都用同一 `key` 关联。不使用 title 匹配。Todo、白板各项可带 stopped、cancelled、status 或 state 停止标记。缺来源、重复同键目标或卡片、过期快照等均未核实。全量范围是四个来源的任务键并集，孤立卡片或遗漏 Todo 不被吞掉。

回执项提供 key、attempt、eventId、递增非负整数 sequence、state、owner、sessionID、evidence、writeReleased。回执只取当前 attempt，旧轮次不代表在途。相同 eventId 同内容静默合并，内容冲突转未核实。sequence 表示同一轮次工具回执顺序，不使用沉默超时。回执 state 为 running、dispatched、idle、failed、blocked、delivered、accepted 或 unclaimed。unclaimed 是有证据的明确未承接，可省 owner；缺回执不等于无人承接。writeReleased 必须为 true 才建议续接空闲、失败或解除阻塞项。Todo 或卡片标完成而当前回执尚未验收时，转为未核实，先消除冲突。

输出逐项给出 originalOwner、currentOwner、receipt、evidence、state、next 和 automaticDispatch:false。缺负责人建议维护者核实写权并单次指派，失败和空闲优先回原执行会话。blocked 只有显式依赖全部具备当前轮次业务验收证据、且没有 externalBlocker 时才提示恢复。历史 owner 不算运行。accepted 缺业务证据时仍为未验收。范围冲突改为建议串行核对。人工停止优先，迟到回执不恢复操作。

closure 只在完整来源、无无键记录且逐项已验收或已停止时给出 ready-for-final-summary，其余为 unfinished-or-unverified。退出码 0 只表示结果生成，必须查看 closure 和逐项 next。总管需据原工具回执与授权执行下一步。用户禁止派工时只留建议。它没有常驻监听、定时器、模型调用或真实白板接口，也不保证自动唤醒。

非4号环境、B机、市场、每日题和限时五项当前交接事实均为已补派，继续复用原键和轮次。此事实不含当前运行或业务验收证据，本工具不会据此重复派工。本轮仅只读核实项目白板和本子会话 Todo，未修改真实记录。
