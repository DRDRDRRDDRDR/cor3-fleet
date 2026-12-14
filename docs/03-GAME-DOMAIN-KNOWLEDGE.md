# 03 · 游戏侧知识：COR3 / The Pillar

> 提炼自 `assets/fleet-docs/`、`assets/skills/cor3-pillar/`、`assets/dsh-config/knowledge.json`、`assets/decision-log/`。
> 标注「⚠ 冲突」的地方是旧文档之间说法不一致，新架构师需现场核实后再写进代码。

---

## 1. 目标

六个账号全部达到 **the_pillar**。

**唯一验收口径**（旧项目自己定的）：
```
GET https://svc-corie.cor3.gg/api/launcher/ranks/current
→ type = the_pillar
```
⚠ 这个接口从浏览器侧请求一律 401（裸 token / Bearer + cor3-rkey / Bearer + cor3-tkey / refresh 后四种方式全试过）；同一 token 调 `/api/users/me` 返回 200。`localStorage`、`sessionStorage`、`cookie` 里都没有 access token。**验收通道至今没打通**，新架构要么抓到 launcher 真实请求头，要么改用游戏内 `status` 命令输出作为代理指标并明确标注。

## 2. 四项硬条件

| 项 | 要求 | 注意 |
|---|---|---|
| Quest 303 | 完成 | ⚠ 冲突：`SUPERVISOR-PROMPT.md` 写 303 = `Echoes of Planetside`；`MASTER-TASKS.md` 写 303 = `Wings of Mars`，`Echoes of Planetside` 是独立的第四项。`MASTER-TASKS` 更新（12-02），以它为准并核实 |
| Renown（名望） | 20 | 每单委托给几点；界面显示为 `10.015 [3/200]` 这种格式 |
| 累计 Credits | 1,500,000 | 算累计不是余额；记录必须记 `totalEarned` |
| Echoes of Planetside 事件 | 完整完成 | 完成事件的成就 ≠ 完成事件本身 |

Quest 编号对照（MASTER-TASKS）：300 Onboarding、301 Broken server、302 Ghost Protocol、303 Wings of Mars、402 Fragile deal。

## 3. 模式与风险

| 模式 | 起点 | 上限 | Restore |
|---|---|---|---|
| Deployment Mode | Foundation 起，可跳过早期剧情 | Pathfinder 以上 | 用 Restore 离场会**重置全部进度** |
| Hardcore Mode | 从最初开始 | 最高 Pathfinder | 同上 |

`restore` 是 Hardcore 的离场/重置命令，会清空账号。**用户的号不是 Hardcore，但 restore 一样被敲了进去。**

## 4. 六账号档案（进度为 2026-12-02 01:39–02:55 最后一次实测）

> **六个账号全部直接操作、全部可写。** 旧文档里「seq2 研究窗口只读」「seq3 监控窗口只读」的说法已作废，`assets/` 中出现的「只读」均为历史记录，不要沿用。

| 别名 | 机器 | BitBrowser envId | FREEL ID | rank | CR（余额） | 名望 | 可写 | 备注 |
|---|---|---|---|---|---|---|---|---|
| seq1 | A | `dbb8698828e34904a518296072e86218` | FREEL_019D43DE-390D | PATHFINDER | 6,504 | 10.015 | 是 | **12-02 02:54 被 restore**；登录邮箱 2043117319@qq.com |
| seq2 | A | `2b46949c5a0c418cb5f2ce80bf20a6bd` | FREEL_01A1BB70-E26A | FOUNDATION | 3,600 | 10 | 是 | 停在 os.cor3.gg，os 阶段未过 |
| seq3 | A | `7f5864c9f639456eabfc0eea5e0b5943` | FREEL_01A1BBD4-75F1 | FOUNDATION | 6,799 | 10 | 是 | 阵营声望 985/1000；os 阶段未过 |
| seq4 | B | `f7c5a07299394fc8b1257cc565366600` | FREEL_01A1A943-2601 | FOUNDATION | 3,900 | 10 | 是 | systemVersion 3.01 低于市场要求 3.02 |
| seq5 | B | `975e4ee9659f444ba49fb0a4870fffdf` | FREEL_01A1A9FE-3564 | — | 17,920 | 10.4 | 是 | 进度最好，ACT3 Step9 卡住 |
| seq6 | B | `69d7b7dd1e9f48e2a111ab1d3e6c55b5` | FREEL_01A1BE30-A281 | FOUNDATION | 5,000 | 10 | 是 | 成就 0/0，接近新号 |

- 与目标差距：每个号约差名望 10、CR 约 1,480,000。
- 唯一一笔可核对的真实收益：seq5 委托 `01a231c5-5992-72dd`，amount 964，newBalance 17620，newProgress 82，押金 126，名望 76→82（阵营声望进度）。
- 12-02 01:36–01:41 实测扩展开关生效后三号各 +300 CR，是挂机首次真实产出。

## 5. 页面内可用能力（cor3-helper 注入的 `window.__cor3*`）

完整清单用 `Object.keys(window).filter(k => k.startsWith('__cor3'))` 现场取。旧文档列出的主力：

| 类别 | 函数 |
|---|---|
| 接单闭环 | `__cor3AutoJobGetMarketOptions` `__cor3AutoJobTake` `__cor3AutoJobComplete` `__cor3AutoJobHackStart` `__cor3AutoJobDecryptFile` `__cor3AutoJobTransitAdd` `__cor3AutoJobGetNetworkMap` `__cor3AutoJobGetFiles` `__cor3AutoJobFileDownload` |
| 市场 | `__cor3RefreshAllMarketsSequential`（优先） `__cor3RequestMarket` `__cor3RequestDarkMarket` `__cor3RequestSoyuzMarket` `__cor3RequestUsolMarket` `__cor3DarkMarketPathThrough` `__cor3UnreachableMarkets` |
| 卖货 | `__cor3ValuableFileSearch` `__cor3ValuableLogSearch` `__cor3ValuableGetSellableItems` `__cor3ValuableSellItems` `__cor3SellItem` |
| 远征/佣兵 | `__cor3RequestExpeditions` `__cor3LaunchExpedition` `__cor3RequestMercenaries` `__cor3CollectAll` |
| 底层 | `__cor3WsInterceptorActive` `__cor3ConsoleLogs` `__cor3RespondDecision` `__cor3RequestLoadout` `__cor3EquipSoftware` `__cor3UnequipSoftware` `__cor3AutoJobGetLoginStatus` `__cor3AutoJobLoginWithAccess` |
| 页面状态 | `__cor3ServerTypeMap`（false 表示没进服务器列表）`__cor3HomeMarketCache`（**会滞后，不能当证据**） |
| 本地进度 | `localStorage['system-flow-progress']` → `{"sv2":{"stage":"os","completed":false}}` |

扩展自身的开关（`chrome.storage.sync`）：`autoChoose`、`autoChooseMerc`、`autoChooseUsolFirst`、`noWaitAutoChoose`、`autoFinishAllJobsEnabled`、`automationQueueStatus`、`COR3_DAILY_HACK_DISABLE_TOGGLE`、`COR3_FETCH_DAILY_OPS`。扩展启动入口：`startAutoJobs`、`startValuableSeller`、`scheduleAutoFinishAll`（需 `chrome.alarms`，弹窗不开不注册）。

游戏内终端命令（wiki）：`help` `my ID` `clear` `info` `scan` `scp` `connect` `reboot` `daily`（打开当前 Daily Ops）`status`（输出余额、名望段位）`restore`（**清档，禁用**）。`connect/scan/scp` 实测全部「无效命令」，终端横幅一直报「文件系统：正在挂载网络驱动器... 错误」。

## 6. 已验证的死路（不要重试）

| 死路 | 现象 | 结论 |
|---|---|---|
| 终端远程命令 | `connect` `scan` `scp` 全部无效 | 终端网络层未挂载 |
| 每日任务「重玩」按钮 | 进入 GameWaitingScreen，24 秒 pulseCount=0；当天入口卡死 | 绝对不点 |
| ~~桌面文件交互~~ | ~~四种点击方式都打不开~~ | **此条已推翻**：真因是没给 `count:2`。`ui_click text=Chris_Tong_Intel count=2` 能打开文件夹，同样方式能开 `Dossier C.S. Tong.png`、`Forum_Screenshot.png`。详见 `docs/MAINLINE-ACT3.md` |
| `Page.bringToFront` | 每次把 BitBrowser 窗口拉到前台抢焦点 | 禁用；截图用 `Page.captureScreenshot` |
| `restore` | 清空全部进度 | **禁用，节点层硬拦截** |
| `Extensions.loadUnpacked` | `Method not available` | 只能启动参数注入 |
| 真实鼠标点击输入控件 | 终端输入框 x≈-9583、地址栏 x≈-9470 | 用 `DOM.focus` + 逐字符 `Input.dispatchKeyEvent` |
| `ui_click` 点 CORIE 终端输入框 | 被 `ClickThroughBlocker` 拦住，正确报错 | 跳过点击，直接 `ui_type selector=div[role="textbox"]`，它自己会聚焦内层 `<input>` |
| 地址栏 `Input.insertText` / value setter | `AddressBarInput` 是 DIV | 用按键派发 |
| Loadout 直接装 Cypher+ | 「资源已满」 | 先卸 Porter-lite（占 0.45）再装再 Power On |
| DialogLost | 不是归档区 | 是离线联系人容器 |
| 用 `__cor3HomeMarketCache` 判定状态 | 结算后仍显示旧值 | 用 `status` 命令或 WS 响应 |

## 7. 攻略片段

**ACT3（seq5 走到 Step 9）**
```
Step3 网络地图 → RM7-E1L2CT → 访问权限选是 → 登录 → SAI 弹窗选「通过工具授予」→ SAI 四页签（摘要/中转访问/文件/日志）  已通 IP 855.529.1.13
Step4 下载 KRVA_BB.eb52x → 打开报错 → 把报错告诉 Aurana      半途：文件下到 Downloads\log_2678.ab52p，报错内容从未告诉 Aurana
Step5 市场买 Cypher+ v1.4 约 6440 CR
Step6 卸 Porter-lite → 装 Cypher+ → Power On                 已通
Step7 解密强度 0.0 → 15.0                                      已通
Step8 KRVA_BB.png 给出 Path=https://RM7-E1L2CT.local/storage  已通
Step9 访问 storage 站拿 14000 CR → 500 内部错误，状态栏六项「无身份」  未通
Step10 买 Porter-Lite r4 约 13225 CR（Step9 的钱正好够）
```
判断：Step 9 卡住最可能因为 Step 4 欠了「把报错告诉 Aurana」这句，Aurana 线程最后一句 `Fine, do that. I will keep in touch. Stay low for now.`。

**CORIE 数据库查询正确命令（2026-12-14 实测）**

```
PERSON Christopher Tong
```

必须是 `Christopher`，`Chris` 查不到，`Christopher Selm Tong` 也查不到。
返回的人物 ID 是 `FREEL_019D4E49-6FC8`。

> ⚠ **攻略说「查到 6 位 ID 再加联系人」是错的。**
> 这个人没有 6 位 ID，格式与玩家自己的 `FREEL_xxxx` 一样，且对所有玩家相同。
> 照着攻略找 6 位数字会一直查不到。
> 「添加联系人」面板虽然写着「输入 FREEL 代码 [6 位数字]」，实际接受全格式。

每次查询扣一次额度，面板底部显示 `请求次数` 与 `重置剩余时间`，重置周期约 4 小时。
拼错一次就白扔一次，命令先在本地确认好再发。

**Quest 303 Wings of Mars 入口**：装备 `5CRYPt0L 0J` 到 loadout → 重新 hack `attack_logs.log` → CEDRT 工作群对话 Chris → messenger 向 Aurana 更新 → 私聊 Chris → 进入 3.4 无人机节点。十五阶段：FARLINE Universal Crimper → Workshop Selection → Seed Funding → Forged Drone License → Worker Clothing → Superconductor → Shielding Element → Electronics → Optical Sensors → Hostile Infringement Protection Firmware → Assembly and Calibration → Assembly Slot → Cargo Test → System Integration → Official Recognition。第一阶段要先修 Chris 的债务。

**seq3/seq4 的 os 阶段**：`system-flow-progress` 停在 `sv2.stage=os`。NETWORK_MAP 是 3.02 产物、EXPEDITIONS 是 3.03、CODEX 是 3.01，所以不是某个功能坏了，是阶段没过。

**systemVersion 3.01 → 3.02 的触发已找到（2026-12-14，seq2 实测）：把 ACT 3 第一环的 Aurana 对话走完，服务端自己升。**

> 实测三处读数：服务端 `GET /api/users/me` 从 3.01 变 **3.02**；
> `window.__cor3SystemVersion` 仍是 3.01，`Page.reload` 之后才变 3.02；
> `observe_page fields:["versions"]` 读到的也是 3.01 → 3.02。
>
> 所以 **`window` 上的值只是扩展在 WS 连上时写的缓存**。
> 长连接被掐断过就不更新，读到 3.01 不代表服务端没升。
> 判版本一律以 `/api/users/me` 为准，或者先 reload 再读。
>
> 完整链路见 `docs/MAINLINE-ACT3.md`。

> ⚠ **2026-12-08 决定性实测（推翻我此前两次判断）**
>
> 三个版本字段是三个不同的东西，实测值：
>
> | 号 | `__cor3SystemVersion` | `__cor3PatchVersion` | `__cor3WebVersion` |
> |---|---|---|---|
> | seq1 | **3.02** | 3.104.9 | v1.25.85 |
> | seq2 | **3.01** | 3.104.9 | v1.25.85 |
> | seq3 | **3.02** | 3.104.9 | v1.25.85 |
>
> **市场要的是 `__cor3SystemVersion >= 3.02`。seq2 是 3.01，所以接不了单。**
> patch 与 web 三个号完全相同，与拦截无关。
>
> 读法：`{"do":"observe_page","fields":["versions"]}`
> （**不能用 `helper_call`** —— 这三个键都是值不是函数，会抛 TypeError）
>
> **Updater 界面显示的是 `patchVersion`（3.104.9），不是 systemVersion。**
> 我此前看界面就下结论，错了两次。

### 已排除的升级路径

| 路径 | 为什么排除 |
|---|---|
| 用 Updater 输密码执行更新 | **Updater 里没有密码框**（整页唯一 Input 是背景浏览器的 AddressBarInput），已实测 |
| 浏览器访问 `coretech.corie` 装固件 | 那是 **ACT 2 Stage 1 的 MR-7 Media Reader 固件**（拿第 5/6 个 fragment），与 systemVersion 无关 |
| `helper_call __cor3SystemVersion()` | 它不是函数，是值，调用必抛 TypeError |

### 还没试的方向

- **在 Updater 里点 `UpdaterApplicationVersionTrigger`（版本下拉）**，看列表里有没有可切换的版本
- 查 `localStorage['iceos-updater-last-read-version']` 是干什么的（实测值是 `"3.104.9"`）
- 看 Updater 的「更新历史」tab（`ChamferedTab` 有两个）里有没有版本记录

### ⚠ 2026-12-08 更关键的发现：seq2 的 ServerTypeMap 是空的

三号横向对比（读法 `{"do":"observe_page","fields":["versions"]}`）：

| 项 | seq1 | seq2 | seq3 |
|---|---|---|---|
| `__cor3SystemVersion` | 3.02 | **3.01** | 3.02 |
| `__cor3ServerTypeMap` | **6 个服务器** | **键不存在** | **6 个服务器** |
| `__cor3LastMarketId` | 有 | **无** | 有 |
| `progress` | 111/200 | **0/200** | 126/200 |

**seq2 上 `__cor3ServerTypeMap` 连这个键都不存在** ——
不是 `false`，不是空对象，是**从没成功加载过服务器列表**。
而 §5 早就记过判据：「`__cor3ServerTypeMap`（false 表示没进服务器列表）」。

**所以「接不了单」的直接原因是市场不存在，不是版本号不够。**

`systemVersion 3.01` 与 `progress 0/200` 同时出现在 seq2 上，
而 seq1/seq3 都是「progress 100+ 且 version 3.02」。
**无法区分 3.01 是原因还是结果** —— 两种解释都成立：

1. 版本不够 → 进不了服务器列表 → 市场不存在
2. 没进过服务器列表 → 模块未初始化 → 版本号停在 3.01

**建议先查第 2 条**：seq2 卡在哪个界面、为什么没进服务器列表。
只调版本号而 ServerTypeMap 仍为空，市场照样不存在。

**读值别用 helper_call**：`__cor3ServerTypeMap` 是值不是函数，
`helper_call` 必抛 `TypeError`，而**这个错会被计成 `unknown`，
连几次把账号推进 blocked**。2026-12-08 我这么干把 seq1/seq3 也推进了 blocked。

**Daily Ops**：终端 `daily`；三种轮换 daily diagnostics / waveform interceptions / forensic audits；信号解码小游戏按整除性区分 Morse 或 Binary 后提交。⚠ 冲突：wiki 写 00:00 GMT 重置，旧文档实测「本地 08:00」——两者其实是同一时刻（UTC 0 点 = 北京 08:00），不是冲突。Discipline 成就要连续 15 天。

**参考站点**：`fragmentaryorderwiki.com`（Daily Ops、Terminal Commands、ACT 攻略）。

## 8. 技术事实（BitBrowser / CDP）

| 事实 | 含义 |
|---|---|
| BitBrowser 本地 API `127.0.0.1:54345`，头 `x-api-key` | `POST /browser/ports` 列运行中环境的 CDP 端口 |
| 请求头必须同时带 `application/json` 与 `text/event-stream` | 否则 406；响应 SSE，剥 `data:` |
| CDP 端口每次重启都变 | 永远现查，不信历史 |
| MCP 返回 success ≠ 端口可连 | 要 TCP 层验证 |
| 六环境要同时运行 | 每机 3 个，内存 12 GB 够用但 DSH 在时紧张 |
| 扩展只能 `--load-extension` 注入 | 环境启动参数 |
| 每日任务解码需视觉判断时 | 先截图，不要用 DOM 文本猜 |
