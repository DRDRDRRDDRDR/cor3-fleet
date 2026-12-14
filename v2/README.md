# COR3 Fleet v2 · 本地决策核心

用本地规则判断 [ACT 3 第一环第 6 节](../docs/MAINLINE-ACT3.md) 末尾的三次回复和地图解锁。`replay` 和 `replay-ui` 做离线判断，`step` 处理单账号，`fleet` 在一个进程内处理多个账号。全部路径均无模型调用。浏览器联调目前使用[本地合成页面](browser/README.md)，覆盖后两次回复。真实页面的身份、会话和按钮定位仍待校准。

## 决策与证据

部署与浏览器选型见[运行审计](browser/acceptance.md)。仓库根目录构建旧工作区，v2 的入口是 `cargo build --locked --manifest-path v2/Cargo.toml`，生成的 `fleet-core` 通过标准输入输出收发数据。启动浏览器或切换 Git 分支都不会自动接入这个进程。

观测 → 每账号按序判断 → 保存精简证据 → 返回一次建议或等待原因。状态保存在调用者指定的独立目录，启动时显式 `init`。每个账号每个剧情步骤最多建议一次。新序号重复出现同一选项时等待变化。动作执行的回执和剧情证据各有用途，余额、脚本结束、旧任务 `done` 都不参与解锁判定。

`Observation` 是同一账号同一次采集的结果。`account` 为固定的匿名标识，`seq` 是采集时分配的正整数，在重启前后保持递增。采集端负责验证账号归属和读数新鲜度。界面缺失、遮挡或冲突时传 `null`。当前离线样例信任输入，尚未验证真实界面。

| 证据 | 判定 |
| --- | --- |
| 看不清地图锁 | `missing_map`，等待新观测 |
| 地图有锁，Aurana 当前有 Chris、链接或最后确认选项 | 首次给出对应建议，重复出现返回 `await_change` |
| 地图有锁，选项缺失 | `missing_dialogue`，保留地图证据 |
| 首次看到就已解锁 | `already_unlocked`，建立基线 |
| 同账号先有锁、后解锁 | 一次 `verified_unlock`，附前后序号。只证明状态变化，原因未知 |
| 观测过旧、重复或同一序号互相矛盾 | `stale`、`duplicate`、`conflicting_sequence`，保留已提交状态 |
| 已解锁后再次上锁或对话倒退 | `regressed`，请复核采集 |

`src/lib.rs` 负责规则，`src/disk.rs` 负责单写者和快照，`src/main.rs` 负责输入输出。先写同目录临时文件，同步后替换快照，最后输出。中断遗留的 `.pending` 留供排查。校验失败时停止，保留现场。SHA-256 用于检测意外损坏。当前保证范围是同一本地目录上的正常重启和进程中断，未做断电测试。

## 单步指令

首次用 `fleet-core init DIR` 创建新目录。随后运行 `fleet-core step DIR ACCOUNT`，每行输入一个 `fixtures/ui.jsonl` 中的 `frame` 对象，包含换行最多 65536 字节。使用本机当前时间和页面真实读数。预期账号由调用者单独指定。每行输出 `account`、`seq`、`review` 后立即刷新。进程独占目录，并发进程各用独立目录。相同账号的标准化回放、界面回放、单步执行各用独立账本。

1. 首次匹配时保存待处理动作，返回 `prepared`。只有同一账号的连续两帧匹配同一动作、地图均带锁，且收到第二帧时两帧采集时间距今均在 5000 毫秒内，才先保存 `issued` 再返回 `issue`。只有 `issue` 可以送给页面执行。序号断档、已入账的按钮隐藏或剧情回退、准备过期后，下一次匹配会重新返回 `prepared`。采集端每次采样递增序号，丢帧时保留缺口。
2. 页面同步复查原按钮、身份、序号、时间、消息、地图和可用性，一份采样只接受一次处理。`step` 自身不操作浏览器。采集端和标准输入必须可信，账本只做一致性校验。
3. 输出丢失、点击被拦截或进程中断后，同一动作保持 `await_evidence`。优先保证同一账本最多发出一次。核对当前页面，必要时由人处理未完成的动作，再采集下一阶段。保留原账本，避免重发。
4. 后续阶段出现时登记下一动作，观察到地图解锁时清除待处理记录。只有 `decision.verified_unlock` 是一次新解锁。`step=unlock_observed` 也可能只是已解锁基线。

## 多账号常驻进程

用仓库外的本地目录保存账本。下面的初始化命令仅适用于全新账号，重启时只运行最后一行。已有单号 `step` 账本应在停机后整体迁入对应目录，沿用原序号、锁文件和待确认动作。回退到 `step` 时先停止 `fleet`，继续用同一目录。

```console
mkdir local-fleet
fleet-core init local-fleet/account-a
fleet-core init local-fleet/account-b
fleet-core fleet local-fleet a b
```

每个路由名由 1 到 64 个小写 ASCII 字母、数字、`-` 或 `_` 组成，须唯一。首行输出如 `{"next":{"a":1,"b":1}}`，表示各账号下一可用序号。`null` 表示目录缺失、占用、数据损坏、归属或模式不符、序号耗尽等。全部不可用时输出首行后以非零状态退出。进程仅打开指定目录下已有的 `account-<路由名>` 账本。

采集端在启动时固定窗口和 `route` 的映射，单独从页面核对 `frame.account`。每次发送一行 `JSON.stringify({route, frame: sample.frame})` 加换行，含换行最多 65536 字节。`seq` 为正安全整数，每次采样递增，重连取本地下一序号与 `next` 中较大的值。不要复用丢弃或错投帧的序号。每行按顺序返回一条响应，成功格式与 `step` 相同，错号返回 `review.status=wrong_account`，任何错误都应丢弃对应采样。仅将匹配路由和序号的有效响应交给原页面的 `sample.apply`。

输入长度异常、格式错误、未知路由和无效序号分别返回 `bad_length`、`invalid_event`、`unknown_route` 和 `invalid_sequence`。写盘失败返回 `lane_unavailable` 并停用对应账号至进程重启。核对原账本后恢复。各账号独立持锁和提交，进程按输入顺序串行处理，慢盘会影响其他账号的等待时间。采集端应限制在途请求，页面静止时进程阻塞等待输入。

## 从任务栏提取地图状态

`src/taskbar.rs` 同时接收 JSON 对象和旧回执中的嵌套 JSON 字符串。回放文件每行用 `taskbar` 或已归一化的 `map_locked` 之一。原始输入的判断原因随 `map_reading` 输出，精简快照只保留归一化结果。图标必须唯一、可见，项目数量与声明一致。内部与附近的锁信号应一致，判定解锁还需两个禁用标记均为假。其他情况等待下一次读数。附近的锁可能属于邻居，宁可多等一次。

`legacy` 中的 `taskbars` 统计所有带任务栏字段的回执，跨任务类型。两份快照可能包含相同记录，分别统计。`unlocked` 表示当时图标无锁，单次读数无法证明发生了解锁事件。

## 复核同一帧里的对话和任务栏

`replay-ui` 用命令行指定的预期账号核对每一帧。`frame.account` 应来自界面身份核验，`captured_ms` 与 `received_ms` 使用同一时间基准。离线文件模拟这两个来源，未连接真实浏览器。错号、采集时间为零、来自未来或传输超过 5000 毫秒的帧不进入账本。5 秒是待校准的初值。新序号的采集时间必须严格递增，重启后仍会排除旧画面。对同一账号，`replay` 和 `replay-ui` 使用各自的账本，避免预填值绕过时间检查。

采集端应在同一次采样里读取前台会话、对方最后一条消息和当前回复区的全部按钮。`src/ui.rs` 要求联系人是 Aurana，且只有一个可见、启用的 `ChamferedButton`。按钮文案仅合并空白，链接回复须配对相应提问，最后确认须配对添加地图和目标服务器的消息。旧消息、整页文本和余额均不作为按钮证据。第一步缺准确英文文案，`chris_option` 仅用于可信的规则回放。未知按钮返回 `unknown_option`。快照只保留归一化证据、序号和采集时间。

## 从 v2 目录离线运行

需要 Rust 1.89 或更高和本地依赖缓存。首次下载依赖可运行 `cargo fetch --locked`。运行下面的命令时使用全新的 `local` 目录，以后复用该目录直接 `replay`。

```console
cargo test --offline --locked --all-targets
cargo run --offline --locked -- init local
cargo run --offline --locked -- replay local fixtures/act3.jsonl
cargo run --offline --locked -- replay local fixtures/act3.jsonl
cargo run --offline --locked -- replay local fixtures/taskbar.jsonl
cargo run --offline --locked -- replay-ui local demo-ui fixtures/ui.jsonl
cargo run --offline --locked --example legacy -- ../data/cor3-state.json
```

`act3.jsonl` 首次输出三条建议和一次解锁，第二次只返回过旧或重复。`ui.jsonl` 从第二句开始，混入错号、过期和时间倒退的观测，预期两条建议、一次解锁。样例均为合成数据，账号各自独立。`legacy` 只对旧文件作聚合统计，计数中的诊断指单独调用 `mainline-status` 或 `mainline-diagnose`。回执截断数量和诊断数量可能重叠。历史解锁数保留 `null`。旧快照和测试数据都留在本地。v2 有独立的 Cargo 工作区，回退可整体移走 `v2` 目录。

## 后续接入顺序

1. 先用脱敏界面样本校准观测。检查地图项唯一、可见、状态明确，以及当前对话属于 Aurana。单账号只读对照人工判断，记录漏读和误判。
2. 校准后接入单账号，核验页面收到的操作与后续剧情变化，逐步扩大并发。
3. 浏览器通过独立适配层接入。优先评估开源自建 Chromium，目标是同机从六个实例增至八个。用同样的页面和操作负载比较进程树内存、CPU、P95 操作延迟、长时间运行稳定性及账号隔离。
4. 只有证据完整而规则仍无法覆盖的新对话才考虑引入 AI。按剧情和候选项去重，只提交该步必要文本。模型仅从候选中建议，结果仍由本地规则核验。缺读、重试、调度、判定进度均在本地处理。
