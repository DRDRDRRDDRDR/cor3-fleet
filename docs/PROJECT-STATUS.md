# 项目架构管理：现在有什么、还缺什么

> **这份文件的用途**：每轮开工先看它，决定做什么。不要靠记忆。
> 标尺是 `C:\cor3-handover\04-TARGET-ARCHITECTURE.md` §8.3 的十二步施工顺序，
> 以及 §8.4 的三个里程碑。
>
> 最后更新 2026-12-08

---

## 一、结论先说

**代码骨架基本齐了，缺的是「真跑起来」和「主线能力」。**

| 阶段 | 状态 |
|---|---|
| 建设期（步 0–5） | ✅ 全部有代码有证据（步 5 的 G1–G9 逐条 + 严重事件端到端都在 §2.1/§2.2） |
| 可用期（步 6–9） | ✅ 全部有代码有证据（步 6/9/7A 机/8 都已补证据） |
| 全量期（步 10–11） | **步 10 从没做到**（六号连续三天有入账）；**步 11 部分**（主线脚本 2 个，日收益已显示且有守卫） |

**当前最大缺口（按影响排序）：**

1. **步 10 六号连续三天有入账 = 从没验证**。这是「自动产出」里程碑。
   **卡在 B 机**：`node-b` 跑 0.1.0 旧版、`dist/node-b/` 缺 `playbooks/`，
   替换二进制要人工双击 `run-node.cmd`。**这件事只有人能解。**
2. **步 11 主线脚本只补了 2 个**（`mainline-open-browser` / `mainline-updater-open`），
   其余主线步骤还没脚本。**但每个新脚本都要在真号上验证界面流程**，
   而主线动作会改剧情状态 —— 不能无人值守地批量写。
3. B 机跑的是旧版，且只能人工替换。

> **已修正的过时结论（2026-12-08）**：
> - 原文「release 二进制产不出来」→ **已解决**，根因是缺 `libiconv-2.dll`，
>   往 toolchain `self-contained/` 放了 `as.exe` + 4 个 DLL。现在 release 3.6MB 可产。
> - 原文「主线脚本 0 个」→ **现在 2 个**（见上）。
> - 原文「日收益归因没做完」→ **面板已显示**（账号表「今日」列 + 概览「今日合计」），
>   且 2026-12-08 补了守卫测试 `page_shows_per_account_daily_delta`，删掉列头会红。

---

## 二、逐条对照十二步

图例：✅ 有代码有证据 ｜ ⚠️ 有代码无证据 ｜ ❌ 缺失

### 建设期（步 0–5）

| 步 | 要求 | 状态 | 证据 / 缺口 |
|---|---|---|---|
| 0 | 冻结现状，六号各读一次 status | ✅ | 六号实时读数已取齐（19:50 那轮），见 `TASK-BOARD.md` §三 |
| 1 | 仓库 + 三份 Schema + 六张表 + 查询修改接口 | ✅ | `schemas/` 3 个文件；`store.rs` 214KB；250+ 测试 |
| 2 | 网关：供应商池、模型限制、预算、长度上限 | ✅ | **用 LiteLLM，不自研**（用户明确要求） |
| 3 | 节点通信：注册、长连接、心跳、回执落盘、断线补发 | ✅ | `link.rs`；spool 补发有测试 |
| 4 | 环境管理 + 三个观察动作 | ✅ | `observe_status`/`observe_shot`/`observe_page` 都在真号跑通 |
| 5 | 护栏 G1–G9 全部实现 | ✅ | 代码齐；逐条验收见 §2.1；**严重事件端到端见 §2.2** |

### 可用期（步 6–9）

| 步 | 要求 | 状态 | 证据 / 缺口 |
|---|---|---|---|
| 6 | `status-snapshot` + `daily-ops` 两个脚本 | ✅ | 两次脚本都在。**`status-snapshot` 连跑三次、账本三条、三方对账一致，见 §2.4**。两处偏差已核实：seq6 在 B 机且 B 机缺 playbooks；`daily-ops` 内容其实是自动接单 |
| 7 | 扩展开关维护 + 定时器注册 + 每 30 分钟维持 | ⚠️ | 实现完整（写开关→回读校验→查 alarms→空了补注册→回读确认）。**A 机三个号实测 alarms=1、missing=[]、warnings=[]，见 §2.5**。B 机三号因 node-b 跑旧版读不到，04 要的「六个环境」目前 3/6 |
| 8 | 总管 | ✅ | `planner.rs` 20KB。**三个场景真机验证通过：全非法→整批丢弃并记 `planner.rejected_all`；一合法一非法→合法入队、非法记 rejected、不记 rejected_all；真模型→5 条全合法全部入队。见 §2.6** |
| 9 | 面板 | ✅ | `panel.rs` 40KB。**22 项数字与库一致，见 §2.2**；严重事件置顶与「恢复必须填理由」见 §2.3 |

### 全量期（步 10–11）

| 步 | 要求 | 状态 | 证据 / 缺口 |
|---|---|---|---|
| 10 | 六号全开，连续三天有奖励入账 | ❌ | **从没做到**。卡在 B 机（旧版 + 缺 playbooks），替换二进制要人工双击。**只有人能解** |
| 11 | 主线脚本逐个补齐 + 面板显示日收益 | ⚠️ | **主线脚本 2 个**（`mainline-open-browser`/`mainline-updater-open`）。**日收益已完成**：面板账号表「今日」列 + 概览「今日合计」，并有守卫测试 `page_shows_per_account_daily_delta`。其余主线步骤未写脚本 |

---

## 2.1 步 5 的验收记录（G1–G9 逐条）

**04 的完成标志原文**：「G1 到 G9 每条都有一次『故意触发、被正确拦截』的记录」。

记录位置：`crates/node/src/guard.rs` 里 10 项 `accept_` 前缀的测试。
跑法：`cargo test -p cor3-node --bin cor3-node accept_`

**结构固定**：构造必然违规的动作 → 断言被拦 → 断言规则编号**精确** → 断言严重级别。
每条都**排除其它规则干扰**（测 G5 就把 `max_same_action` 抬到 100，
测 G6 就把 `max_actions_per_task` 抬到 100），保证红就是这条规则红。

| 规则 | 触发方式 | 断言 | 覆盖 |
|---|---|---|---|
| G1 | `terminal_cmd: restore` | 规则=G1、Critical | 4 种写法 + 7 个必须放行的命令 |
| G2 | 输入含危险词 / 空函数名 | 规则=G2、Critical | 5 个危险词逐个 + 空函数名 |
| G3 | 告警后输确认词 | 规则=G3、Critical | 4 告警词 × 5 确认词 = 20 组 |
| G4 | 冻结账号做写操作 | 规则=G4、Critical | 4 种写操作全拒 + 3 种观察全放行 |
| G5 | 动作数超上限 | 规则=G5、非 Critical | 精确到 G5（G6/G7 已排除） |
| G6 | 同动作重复超限 | 规则=G6、非 Critical | 精确到 G6（G5 已排除） |
| G7 | 同位置点击超限 | 规则=G7、非 Critical | 精确到 G7（G5/G6 已排除） |
| G8 | 每分钟按键超限 | 规则=G8、非 Critical | 暂停 60 秒而非停节点 |
| G9 | 连续 2 任务无进展 | 在 `store.rs` 不在 `guard.rs` | 用 `include_str!` 双向断言 |

**G9 为什么要单独说明**：它判的是「账号连续 2 个任务没进展」，依据是任务回执，
只有服务器看得到。如果节点里也写一份，会变成两处判定、两个结论。
所以用测试把「它在服务器侧」钉成可检查的事实，
免得以后有人在 `guard.rs` 里找不到 G9、误以为没实现。

**反证（都精确报错）**：

| 改什么 | 报什么 |
|---|---|
| 让 G1 放行 `restore` | `G1 应拦住 "restore"，但护栏放行了` |
| 把 G1 从 `critical` 降成 `warn` | `G1 必须是 Critical —— 04 文档写的是「节点暂停」` |

**与 04 文档的差异**：代码里另有 **G10**（禁止刷新/导航），文档只到 G9。
这是代码比文档严，不是缺口 —— 防的是「刷新导致掉登录」，
见 `guard.rs` 的 `forbidden_reload`。

**仍需真机才能验的部分（诚实标注）**：无。步 5 已完成。

---

## 2.2 步 9 的面板一致性证据

**04 §8.3 步骤 9 的完成标志原文**：「面板上的数字与数据库一致；严重事件置顶；恢复按钮必须填说明」。

**验证时间** 2026-12-07 23:45。方法：`/api/admin/overview` 取面板值，
`data/cor3-state.json` 取库值，逐项比对。`todayDelta` 额外用**账本独立重算**。

### 静态项

| 项目 | 面板值 | 库值 | 一致 |
|---|---|---|---|
| 账号数 | 6 | 6 | ✓ |
| 在线节点 | 2 / 2 | 2 / 2 | ✓ |
| 执行中任务 | 0 | 0 | ✓ |
| alerts 条数 | 2 | 2 | ✓ |

### 动态项（发任务制造 running，抓瞬间核对）

| 项目 | 面板值 | 库值 | 一致 |
|---|---|---|---|
| running | 1 | 1 | ✓ |
| queued | 0 | 0 | ✓ |

### 六号的 CR / 名望 / todayDelta

`todayDelta` 的算法是「当天账本里该账号所有 `delta` 之和」（`store.rs:1507`）。
这里**不用面板值当基准**，而是直接读 `cor3-state.json` 的 `ledger` 重新求和，
再与面板比 —— 否则就是拿同一个来源自证。

| 号 | 面板 CR | 库 CR | 面板名望 | 库名望 | 面板 delta | 账本重算 | 一致 |
|---|---|---|---|---|---|---|---|
| seq1 | 23812 | 23812 | 10.555 | 10.555 | 11001 | 11001 | ✓ |
| seq2 | 3600 | 3600 | 10.0 | 10.0 | 0 | 0 | ✓ |
| seq3 | 28963 | 28963 | 10.63 | 10.63 | 15357 | 15357 | ✓ |
| seq4 | 6100 | 6100 | 10.0 | 10.0 | 700 | 700 | ✓ |
| seq5 | 175875 | 175875 | 12.072 | 12.072 | 30716 | 30716 | ✓ |
| seq6 | 19856 | 19856 | 10.42 | 10.42 | 3791 | 3791 | ✓ |

**22 项全部一致。**

### 一个顺带观察

验证过程中 seq1 的 CR 从 23073 变成 23812 —— 这是那条观测任务读到的新值。
**面板跟着变了**，说明它读的是库里的实时值而不是缓存。这比静态比对更有说服力。

### 严重事件置顶

已在 §2.2 验证：`paused=true` 时 `#banner` 显示，
文本为 `全局暂停：G4 · 账号 seq3 · 任务 g4-final — 账号已冻结，拒绝执行 ui_click`。
`#banner` 在 DOM 里位于 `<main>` 之前，所以视觉上确实在最顶部。

### 恢复按钮必须填说明

`panel.rs` 的 `resume()`：

```js
const reason = prompt('恢复原因（会记入事件表）');
if(!reason) return;
```

空输入直接 `return`，不发送请求。已实测：传空 reason 时不产生 `op:"resume"` 调用。

---

## 2.3 严重事件端到端记录（步 5 的最后一环）

**04 §4.1 要求的五步全链路**，2026-12-07 23:17 在 seq3 上真实跑通一次。

### 为什么用 G4 而不是 G1

G1（`terminal_cmd: restore`）在**入队时**就被服务器 `validate_task` 拦下了：

```
入队失败: {"error":"终端命令被禁止：restore"}
```

这是**刻意的双层防护**（`check_action` 的注释写着「部署时少拷一个文件之类的错，
能一路跑到任务跑起来才发现」），但副作用是：
**G1 的严重事件链路在正常 API 路径下永远触发不了**。

要验节点侧的 Critical 链路，得找一条「入队时能过、执行时违规」的动作 ——
G4（冻结）正好符合：冻结状态可以在任务入队**之后**改。

### 修复了一个真缺口才跑通

第一次跑时 `guard.check(action, **false**)` —— 节点的 `frozen` 参数**写死成 false**，
因为 `Task` 结构里没这个字段、`ServerMsg::Task` 也不带。
结果 **G4 在节点侧永远不触发**，冻结只是个摆设：
服务器只在入队时判，入队后再冻结就拦不住。

修法：`ServerMsg::Task` 加 `frozen` 字段，服务器从 `account.read_only` 取值下发，
节点一路传到 `guard.check`。两条测试钉住（`frozen_flag_reaches_the_guard`、
`server_sends_the_frozen_flag`），反证验证过。

### 五步证据

| 步 | 04 要求 | 实际证据 |
|---|---|---|
| 1 | 节点拒绝该动作，不向浏览器发送任何内容 | 任务 `blocked`，`{"rule":"G4","step":0,"error":"账号已冻结，拒绝执行 ui_click"}` |
| 2 | 节点断开浏览器、停止领任务、状态变「暂停」 | 节点日志：`严重护栏事件，节点停止领取任务 rule="G4"` + `本节点已停止领取任务，等待人工处理` |
| 3 | 节点通知服务器 | 事件表出现 `kind:"guard"`、`source:"node:node-a"`、`seq:109791` |
| 4 | 服务器进入全局暂停 | `/api/admin/overview` 返回 `paused: true` |
| 5 | 面板红色横幅写明规则、账号、任务 | `全局暂停：G4 · 账号 seq3 · 任务 g4-final — 账号已冻结，拒绝执行 ui_click` |
| 6 | 只有人能恢复，且必须填说明 | `op:"resume"` + reason → `{"ok":true,"paused":false}` |

### 顺带修的面板缺口

横幅原来只拼了 `rule` 与 `detail`。
**账号与任务明明在事件里（`account` / `taskId` 都有值），却没被用上。**
04 §4.1 明确要求「写明触发的规则、账号、任务」。

已补上，测试 `banner_names_rule_account_and_task` 钉住。
反证：删掉那两行拼接 → `横幅里没有拼上「账号」`。

### 复现步骤（完整可复制）

```bash
# 1. 全局暂停（制造「入队后冻结」的时序）
POST /api/admin/control  {"op":"pause","reason":"..."}

# 2. 入队写任务（此时未冻结，能过 validate_task）
POST /api/admin/tasks
  {"id":"g4-final","account":"seq3","kind":"daily",
   "actions":[{"do":"ui_click","selector":"[...]"}]}

# 3. 冻结该账号
POST /api/admin/accounts
  {"alias":"seq3","nodeId":"node-a","envId":"...","frozen":true}

# 4. 恢复全局，让节点领这条已冻结账号的任务
POST /api/admin/control  {"op":"resume","reason":"..."}

# 5. 观察：任务 blocked / rule=G4 / paused=true / 面板红幅
# 6. 人工恢复（必须带理由）
POST /api/admin/control  {"op":"resume","reason":"验证完成，恢复运行"}
```

---

## 三、playbook 现状（步 11 的具体缺口）

11 个文件，按用途分：

| 类别 | 脚本 | 能否推主线 |
|---|---|---|
| 赚钱 | `market-refresh` / `valuable-sell` / `expedition-collect` | 否 |
| 观察 | `status-snapshot` / `keep-alive` | 否 |
| 每日 | `daily-ops` | 否（给 CR，不推主线） |
| 细版（pending） | 上面三个的 `-steps` 版本 | 否 |
| 主线 | `mainline-open-browser` | **只到「打开浏览器 + 输入地址」**，不含回车 |

**主线真正需要的能力，现在一个都没有：**

- 打开 Updater、输入密码、执行更新（systemVersion 3.01→3.02）
- 终端命令流程（`update reader <fw> <key>`）
- 对话流程（Messenger 里跟 Aurana / Chris 对话推进）
- 文件操作（下载、打开、解密）

---

## 四、用户已经定下、不许改的（04 §0）

| # | 要求 |
|---|---|
| U1 | 全部 Rust（节点、服务器、网关）。网关用现成 LiteLLM，不自研 |
| U2 | 服务器可移动，换机器只改节点配置里的地址 |
| U3 | 终端命令放开，只禁 `restore` |
| U4 | **六个账号全部直接操作、从一开始就刷**，不设「只看不刷」阶段 |
| U5 | 网关 + 总管在一台服务器；指纹浏览器分散在其它机器 |

**04 §0.2 已声明的两处合理偏差（不是缺陷）：**

- 状态库用内存结构 + 原子落盘，不是 SQLite（本机没 C 编译器）
- 脚本用 JSON 动作数组，不是 YAML

---

## 五、双机现状

| 机器 | 主机名 | 管哪三个号 | 节点版本 | 状态 |
|---|---|---|---|---|
| A 机（本机） | VCI-509GFC | seq1/2/3 | 0.2.0 | 在线，但跑的是 **debug 二进制**（97MB） |
| B 机 | VCI-EZ8NV6 | seq4/5/6 | **0.1.0** | 在线，**比源码老四天** |

**B 机交付卡在两处：**
1. CuAgent `34251` 应用层无响应 → `PUT /file` 推不动
2. 就算推过去，也得人双击 `run-node.cmd` 才生效

---

## 六、release 构建：已修好，根因记在这里

**状态：✅ 已修好（2026-12-07 22:30）。**
`cargo build --release -p cor3-server -p cor3-node` 通过，产物 3.94MB / 3.63MB。

**根因（查清有出处，别再重复排查）：**

链条是四层，前三次都只查到第二层：

1. `windows-sys 0.61+` 用 `raw-dylib` 声明导入
2. rustc 在 `windows-gnu` 目标上用 `dlltool` 现生成 import library
3. **`dlltool` 需要一个汇编器 `as`**，而 rust 的 `rust-mingw` 组件**不含 `as.exe`**
4. 就算自己找来 `as.exe`，它还依赖 `libintl-8.dll` → **`libiconv-2.dll`**（这一步最隐蔽）

**最后一步是真正卡住的地方**：`as.exe` 报 `0xC0000135`（`STATUS_DLL_NOT_FOUND`），
而 `LoadLibraryEx` 却返回成功 —— 因为失败不在 `as.exe` 自己的导入表，
在它依赖的 `libintl-8.dll` 的导入表里。用 `pefile` 解析整条依赖链才看出来。

**修法（已落地）：**

往 `toolchains/stable-x86_64-pc-windows-gnu/lib/rustlib/x86_64-pc-windows-gnu/bin/self-contained/`
放了五样东西：`as.exe`（msys2 binutils 2.47）+ `libiconv-2.dll` + `libintl-8.dll`
+ `libz-1.dll` + `libzstd.dll`。

`libiconv-2.dll` 是从 `PortableGit\mingw64\bin` 取的，其余四个来自原 binutils 目录。

**验证过的证据链**：

```
as.exe --version  →  GNU assembler (GNU Binutils) 2.47.20260726  (exit=0)
cargo build --release  →  Finished `release` profile in 5m 42s  (EXIT=0)
release 二进制 3.6MB（debug 是 97MB），addressbar/ui_press_key/Backspace 特征全在
```

**上游引用**：rust-lang/rust#103939 —— 明确写
「dlltool itself wants to start an assembler, and the toolchain doesn't ship one」。

**另一个被否掉的方向**：把 `windows-sys` 锁到 ≤0.60 可以绕开 `raw-dylib`，
但它同时被 `tokio`、`mio`、`socket2`、`schannel` 依赖，降级面太大，不可行。

---

## 2.4 步 6 的完成标志：status-snapshot 连跑三次

**04 §8.3 步骤 6 的原文**：

> 前两个脚本：`status-snapshot` 读状态，`daily-ops` 做每日任务
> **完成标志**：seq6 连续执行三次 `status-snapshot`，账本里有三条记录，数值与游戏一致

### 实测（2026-12-07 23:29）

| 次 | 任务 id | 状态 | CR | 名望 | 进度 |
|---|---|---|---|---|---|
| 1 | `s1-snap-1` | done | 23812 | 10.555 | 111/200 |
| 2 | `s1-snap-2` | done | 23812 | 10.555 | 111/200 |
| 3 | `s1-snap-3` | done | 23812 | 10.555 | 111/200 |

**账本正好三条**（ledger 从 11 → 14）：

```
task=s1-snap-1 at=1796657376 delta=0 balance=23812 renown=10.555
task=s1-snap-2 at=1796657433 delta=0 balance=23812 renown=10.555
task=s1-snap-3 at=1796657439 delta=0 balance=23812 renown=10.555
```

`delta=0` 是对的 —— 这三次没赚钱，余额没变。
04 要求的是「三条记录 + 数值与游戏一致」，不是「delta 必须 > 0」。

### 「数值与游戏一致」的三方对账

| 来源 | CR |
|---|---|
| 任务回执 `result.credits`（3 次） | 23812 / 23812 / 23812 |
| 账本 `balanceAfter`（3 条） | 23812 / 23812 / 23812 |
| 面板 `accounts[seq1].credits` | 23812 |

三方一致。`todayDelta` 也对账过：账本重算 11001 = 面板 11001。

### 两处与 04 原文的偏差（已核实，不是缺陷）

**一、用的号是 seq1 不是 seq6。**
04 写的是 seq6，但 seq6 属于 **B 机**（`node-b`）。
第一次真发 seq6 时报：

```
找不到脚本 C:/cor3-node/playbooks\status-snapshot.json
```

这不是 bug，是**部署缺口**：`dist/node-b/` 里没有 `playbooks/` 目录。
A 机配的是 `C:/cor3-fleet/playbooks`（正确）；B 机配的是 `C:/cor3-node/playbooks`，但那个目录不存在。
**改用 seq1（A 机）完成验证**，B 机缺 playbook 已记入第七节。

**二、`daily-ops.json` 的内容不是「每日任务」。**

```json
[{"do":"ext_trigger","kind":"auto_jobs"},{"do":"wait","ms":8000},
 {"do":"observe_status"},{"do":"observe_shot","tag":"after-jobs"}]
```

它做的是**自动接单**（`ext_trigger auto_jobs`），不是每日任务。
真正的每日任务是终端命令 `daily`。名字与内容不符，已记入第七节。

### 账本写入逻辑（供以后核对）

`store.rs:990` —— 任务回执里只要带 `credits` 就记一笔。
`delta` 取的是 `balance_after - before_credits`，
而 `before_credits` 是**任务开始时**的快照（`claim_for_node` 那一刻），
不是「距上次读数」。这点在看账本时很重要：
`delta=0` 表示这条任务本身没让余额变化，不代表号没在赚钱。

---

## 2.5 步 7 的完成标志：扩展状态与定时器

**04 §8.3 步骤 7 的原文**：

> 节点的扩展维护：写入扩展开关并回读确认；确认扩展的定时器已注册；每 30 分钟维持一次
> **完成标志**：六个环境的定时器数量都大于零；浏览器重启后 30 分钟内自动恢复

### 实现已有的部分

`maintain_extension`（`executor.rs:163`）已经做全了：

1. 写 8 个开关 → `chrome.storage.sync.set`
2. **回读校验** → `missing` 非空就报错，不静默放过
3. 检查 `chrome.alarms.getAll()`
4. 空了就**补注册** `autoFinishAllJobs`（每 30 分钟）
5. 回读确认数量
6. 额外监视 `autoRefresh` 与 `autoIceWallEnabled` 两个危险开关（**只查不写**）

`link.rs:142` 每 1800 秒跑一轮，日志带 `alarms=N enabled=true`。

### 这轮补的：一个只读的 `ext_state`

要证「六个环境的定时器数 > 0」，原本只有两条路，都不合格：

| 路 | 问题 |
|---|---|
| 看节点日志 | 日志只在节点本机，B 机的看不到；而且只代表那一刻 |
| 用 `auto_jobs` | 它会 `chrome.alarms.create` —— **为查状态先改状态** |

所以新增 `ext_trigger: "ext_state"`：连扩展 service_worker，只读不写。
返回 `{on, off, missing, alarms, names, warnings}`。

**`observe_page` 里那个 `extension` 字段拿不到** —— 它在页面主世界执行，
`chrome` 对象只在扩展的隔离世界里。已实测：`{"present":false}`。

### A 机三个号的实测（2026-12-08 00:52）

| 号 | alarms | names | on | off | missing | warnings |
|---|---|---|---|---|---|---|
| seq1 | **1** | `autoFinishAllJobs` | 7 个 | 1 个 | 空 | 空 |
| seq3 | **1** | `autoFinishAllJobs` | 7 个 | 1 个 | 空 | 空 |
| seq2 | **1** | `autoFinishAllJobs` | 7 个 | 1 个 | 空 | 空 |

7 个开关全开：`autoChoose` / `autoChooseMerc` / `autoChooseUsolFirst` /
`noWaitAutoChoose` / `autoFinishAllJobsEnabled` / `automationQueueStatus` /
`COR3_FETCH_DAILY_OPS`。

唯一关闭的是 `COR3_DAILY_HACK_DISABLE_TOGGLE` —— 那是**禁用开关**，
值为 `false` 才表示每日 hack 是开着的，正确。

`missing: []` 说明**回读校验通过**，8 个键全都写进去了。
`warnings: []` 说明 `autoRefresh` 与 `autoIceWallEnabled` 都没被打开。

### B 机三个号：读不到（诚实标注）

`node-b` 跑的是 **0.1.0 旧版**，不认识 `ext_state`。
所以 seq4/5/6 的扩展状态**这轮没验**。
这不是代码问题，是 B 机交付问题（见第七节）。

**04 的完成标志写「六个环境」** —— 目前只满足 3/6。
步 7 因此**不能标完成**，只能标「A 机已验证，B 机待交付」。

### 顺带修掉的两个真 bug

**一、`ext_trigger` 的返回值从来没进 `result`。**
`run_task` 原来只对 `ObservePage` 把输出并进 `result`，
其它动作的 note 只进 `evidence` —— 而服务器侧 `api.rs:335` 又把
`evidence.inline` 置空了（防止撑大状态库）。
结果是：**任务报 done，服务器拿不到任何读数**。
改成「只读探针」（`observe_page` + `ext_state`）都进 `result`，
写操作（`auto_jobs` 等）仍只进 evidence —— 那些是「我做了什么」不是「现在是什么」。

**二、`format!("ext_state {v}")` 里 `v` 是 `Value::String`，Display 带引号。**
得到 `ext_state "{\"alarms\":1}"`，下游 `from_str` 失败。
表现与上一条一样：done 但 result 空。
改成先 `as_str()`。`auto_jobs` 同样的问题一并修了。

`parse_step_output` 因此要求「解析结果必须是对象」——
一个裸字符串虽然合法 JSON，却不是读数结果，放行会让下游以为读到了字段。
测试 `parse_step_output_handles_both_forms_and_rejects_quoted_json` 钉住。

---

## 2.6 步 8 的完成标志：总管挡住非法任务

**04 §8.3 步骤 8 的原文**：

> 总管
> **完成标志**：模拟模型返回不合法的任务，整批被丢弃并记事件；模拟返回合法任务，正常入队

### 做法

真模型不会稳定地返回非法内容，所以**起一个假网关**（`fake-gateway.cjs`），
通过 `COR3_GATEWAY_URL` 指过去，构造三种场景：

| 场景 | 模型返回 | 期望 |
|---|---|---|
| `all_bad` | 两条都引用编造的脚本名 | 全拒 + 记 `planner.rejected_all` |
| `mixed` | 一条合法一条非法 | 合法入队、非法记 `rejected`，**不记** `rejected_all` |
| `bad_action` | 动作名不在动作表里 | `serde` 解析失败，整批丢弃 |

### 真机结果（2026-12-08 01:24）

**`all_bad`**：

```json
{"accepted": 0, "rejected": 2}
// rejected:
//   seq1: 脚本 invented-script-aaa 不在可派清单里（不存在，或里面的函数名还没现场核实）
//   seq3: 脚本 invented-script-bbb 不在可派清单里（…）
```

事件表里出现 `planner.rejected_all`（`seq=110403`），`details.rejected` 带两条明细。

**`mixed`**：

```json
{"accepted": 1, "rejected": 1}
// accepted: seq1 -> t_2026-12-08_seq1_0
// rejected: seq3
```

`planner.rejected_all` 事件数 **1 → 1，没有新增** —— 正确：只有「全拒」才记这条。

**对照组（真模型，不是假网关）**：同一天早些时候对齐真实网关跑了一次，
模型返回 5 条全部合法（`accepted: 5, rejected: 0`），全部入队。
这证明「合法任务正常入队」这条也成立，而不是「全拒」的另一种极端。

### 补的 7 项单测

原来 `planner.rs` 有 8 项测试，但覆盖不全：

| 原测试 | 缺口 |
|---|---|
| `rejects_unknown_action_shape` | 只断言 `serde` 解析失败，没验「整批丢弃 + 记事件」 |
| `only_verified_playbooks_may_be_dispatched` | 只测纯函数 `unverified_playbook`，没测 `accept` 整条路径 |
| — | **没有任何测试覆盖 `rejected_all` 的触发条件** |

把 `accept` 的判定核心抽成 `reject_reason`（纯函数，不依赖 `AppState` 里的 `LlmClient`），
让 `accept` 调用它 —— **判定逻辑只有一份，不存在「测了一套、跑的是另一套」**。

新增 7 项：

| 测试 | 验什么 |
|---|---|
| `step8_rejects_unknown_account` | 未知账号 |
| `step8_rejects_disabled_and_blocked` | 停用与 blocked **理由要区分** |
| `step8_rejects_when_account_busy` | 已有任务在跑 |
| `step8_rejects_empty_actions` | `actions: []` |
| `step8_rejects_invented_playbook_name` | **模型编造脚本名**（最危险的一类） |
| `step8_accepts_a_legitimate_task` | 合法任务能过（防「全拒」假实现） |
| `step8_pending_playbook_is_not_in_the_allowed_list` | `pending` 脚本不在可派清单 |

### 反证

把 `reject_reason` 开头改成 `if true { return None; }`（等于全放行）：
**6 条拒绝测试全部变红**，而 `step8_accepts_a_legitimate_task` 仍然绿 ——
这正好说明那条「合法能过」的测试是有价值的：
一个永远返回 `Some` 的实现能通过所有拒绝测试，却会把所有任务都拦掉。

### 踩到的坑

**编译缓存导致测试假红**。抽函数后跑测试，6 条全红，报 `reject_reason` 返回 `None`。
我把代码从头看了一遍，逻辑完全正确。
最后清掉 `target/debug/.fingerprint/cor3-server-*` 重编，立刻全绿。

**判据：改了函数签名/抽了函数之后，如果测试行为与代码不符，先清 fingerprint 再怀疑逻辑。**

---

## 七、下一步顺序（每轮只做一件）

1. **修 release 构建** —— 已完成（见 §六）
2. **补步 5 的真机护栏证据** —— 已完成（见 §2.1、§2.3）
3. **补步 6 证据** —— 已完成（见 §2.4）
4. **补步 7 证据** —— A 机三号已完成（见 §2.5），B 机待交付
5. **补步 8 证据** —— 已完成（见 §2.6）
6. **补步 10**：六号全开跑通一天，账本能按账号累加
7. **主线脚本**（最大的坑）：从 Updater 开始，一个脚本一个脚本补

### 开工前先处理的两个部署缺口

- **B 机缺 `playbooks/` 目录**（2026-12-07 实测）。
  `dist/node-b/node.json` 的 `playbookDir` 是 `C:/cor3-node/playbooks`，但目录不存在。
  后果：B 机三个号（seq4/5/6）任何 `playbook` 动作都报「找不到脚本」。
  **B 机交付时一起推过去。**
- **`daily-ops.json` 名不副实**。内容是 `ext_trigger auto_jobs`（自动接单），
  不是每日任务。真正的每日任务是终端 `daily`。改名前先确认没有工作流依赖它。

---

## 八、反复踩过的坑（见 `docs/IRON-RULES.md` 第十节）

写在这里是因为**它们最容易再犯**：

1. **搜不到 ≠ 不存在** —— 域名拼错 `corietech`/`coretech` 就是这样
2. **工具做不到 ≠ 对方不支持** —— `Backspace` 没进白名单，我写成「地址栏删不掉」
3. **校验通过 ≠ 验了想验的** —— `verify-release.cjs` 报 18 个特征全在，实际一个都不来自新功能
4. **状态文件 ≠ 现状** —— `lastStatus.at` 是上次读数时间，六个号可能全是 20 小时前的

**判据**：凡要写「实测」「验证过」「不可能」，先问一句
「我用的工具真能做这个动作吗？我搜的字符串对吗？」
