# cor3-fleet

**新版开发入口 → [v2 本地决策核心](v2/README.md)**

当前开发集中在 `v2/`，使用独立的 Rust 工作区。进入该目录运行 `cargo test --locked --all-targets`。离线样例无需账号或模型服务。下文的启动脚本、部署说明与 CI 徽章对应旧版。

[![CI](https://github.com/DRDRDRRDDRDR/cor3-fleet/actions/workflows/ci.yml/badge.svg)](https://github.com/DRDRDRRDDRDR/cor3-fleet/actions/workflows/ci.yml)

六个 COR3 账号的自动化系统。**网关与总管跑在一台服务器上，指纹浏览器分散在其它机器上，由服务器统一调度。**

节点与服务器是 Rust；网关用现成的 LiteLLM。没有 Agent 宿主，没有子会话，模型不碰键盘——
它只产出「该给哪个号派哪条脚本」的 JSON，真正的动作由节点在护栏约束下执行。

```
┌──────────────┐  HTTPS/WS   ┌──────────────┐   CDP    ┌──────────────┐
│  cor3-server │◄───────────►│   cor3-node  │─────────►│ BitBrowser   │
│  队列/台账   │             │  护栏/执行器  │          │ + 游戏页面   │
└──────┬───────┘             └──────────────┘          └──────────────┘
       │ OpenAI 兼容
┌──────▼───────┐
│   LiteLLM    │  白名单 / 速率 / 上下文上限 / 同名双上游故障切换
└──────────────┘
```

## 部署演练：从零到六个号

### 0. 拿到程序

从 [Releases](../../releases) 取最新一版，解压得到两个可执行文件：

- `cor3-server.exe` —— 服务器（队列、台账、面板、总管）
- `cor3-node.exe` —— 节点（连本机指纹浏览器，执行动作）

Windows x64，免安装，无运行时依赖。

> **下载后请校验。** 每个 Release 都附 `SHA256SUMS.txt`，发布页上也写着摘要。
> Windows 一行：`Get-FileHash .\cor3-fleet-0.1.0-win-x64.zip -Algorithm SHA256`，
> 与发布页上的值对比（大小写不敏感）。对不上就别运行，重新下载。
> 详细步骤见 [docs/VERIFY-DOWNLOAD.md](docs/VERIFY-DOWNLOAD.md)。
>
> 发版方每次都要跑 `scripts/verify-release.cjs`——它到二进制里找源码新增的特征字符串，
> 找不全就拒绝发布，并核对 `SHA256SUMS.txt` 与实际包是否一致。

### 0.1 参数只在这几处传

三个密钥最容易串，这里一次说清（逐段演练见 [`docs/DEPLOY.md`](docs/DEPLOY.md)）：

| 值 | 谁生成 | 写在哪 | 谁读它 |
|---|---|---|---|
| 上游 API Key | 你的模型供应商 | `gateway/.env` 的 `COR3_UPSTREAM_KEY` | LiteLLM |
| 网关 master key | 你自己定 | `gateway/.env` 的 `COR3_GATEWAY_MASTER_KEY`，同时填进服务器的 `COR3_GATEWAY_TOKEN` | 服务器调网关时带它 |
| 管理员令牌 | 你自己生成 | 服务器的 `COR3_ADMIN_TOKEN` | 面板与 `/api/admin/*` |
| 注册码 | 你自己定 | 服务器的 `COR3_REGISTER_CODE`，同时写进 `node.json` 的 `registerCode` | 节点首次注册 |
| 指纹浏览器密钥 | BitBrowser 客户端里查 | 节点的 `bitbrowserKeyFile` 指向的文件 | 节点调 BitBrowser API |

> **演练期间务必 `COR3_SCHEDULER=off`。** 调度器默认开着，账号一注册它就按表派活——
> 先派 `valuable-seller`(卖值钱物品) 与 `collect-all`(收远征)，都是**写动作**。
> 第一次演练建议只走「能不能连上」，确认无误后再打开调度器。顺序也不能反：
> **网关 → 服务器 → 节点**，反了不是起不来，而是「起来了但一直重试」。

### 1. 网关

总管（planner）需要一个大模型来决策。不起网关也能跑——调度器那六条固定工作流照常工作，
只是没有模型参与判断。

```bash
cd gateway
cp .env.example .env      # 填上游地址与密钥，见下面「网关配置」
PYTHONUTF8=1 litellm --config config.yaml --port 4000
```

> **中文 Windows 上必须设 `PYTHONUTF8=1`**。LiteLLM 用系统默认编码读 YAML，
> 而 `config.yaml` 里是中文注释，不设会直接 `UnicodeDecodeError` 起不来。

### 2. 服务器

```bash
set COR3_ADMIN_TOKEN=<自己生成一个长随机串>
set COR3_REGISTER_CODE=<节点注册码>
set COR3_SCHEDULER=off          # 演练期间先关，见上面的说明
cor3-server.exe
```

默认监听 `127.0.0.1:8421`，状态存在 `./cor3-state.json`。浏览器打开
`http://127.0.0.1:8421/` 就是面板（只读，需要填管理员令牌）。

### 3. 节点

```bash
cor3-node.exe --check node.json    # 先自检：配置、令牌、端口、脚本目录
cor3-node.exe node.json
```

`node.json` 最少要写这些：

```json
{
  "nodeId": "node-a",
  "server": "http://127.0.0.1:8421",
  "registerCode": "和服务器同一个 COR3_REGISTER_CODE",
  "tokenFile": "./node-token.txt",
  "bitbrowserUrl": "http://127.0.0.1:54345",
  "bitbrowserKeyFile": "./bitbrowser.key",
  "playbookDir": "./playbooks",
  "spoolDir": "./spool",
  "allowOpen": false,
  "accounts": [
    { "alias": "seq1", "envId": "<BitBrowser 环境 ID>" }
  ]
}
```

`--check` 不开浏览器，只验证：配置可读、令牌可注册、服务器可达、回执目录可写、脚本目录全部合法。
它会把有问题的脚本逐条点名，例如：

```
[fail] 脚本 danger.json  第 0 步：终端命令被禁止：restore
[warn] 脚本 valuable-sell-steps  4 个函数名待现场核实：…
```

**自检还会验注册码**（2026-12-07 补的）：向服务器的 `/api/node/verify-code` 发一个只比对、不建节点的请求。
以前不验这一步，注册码写错时自检全部 `[ok]`、退出码 0，真启动却立刻
`注册被拒绝：403 Forbidden` 并每 5 秒重试——看着像网络问题，实际只是注册码多打了个字符。
现在会直接点名：

```
[fail] 注册码      服务器拒绝：注册码不对。核对服务器上的 COR3_REGISTER_CODE 与 node.json 的 registerCode
```

服务器端口不通时这一行显示 `[skip]`（无从验证，不冒充通过）。

**扩展目录也会验**（同样 2026-12-07 补）：`extensionDir` 非空时会被拼进
`--load-extension=` 启动参数，路径写错的话浏览器照样能打开、自检照样全绿，
但扩展根本没加载，页面上的 `__cor3*` 一个都没有，任务报「扩展可能没加载」——
看着像游戏改版，实际是路径少了一层。现在会检查目录里有没有 `manifest.json`：

```
[fail] 扩展目录     C:\bad\cor3-helper 里没有 manifest.json（Chrome 加载扩展必须有它）
[info] 扩展目录     未设置（不注入扩展，用 BitBrowser 环境里预装的）
```

空字符串是**正常配置**（扩展预装在 BitBrowser 环境里），不作为失败。

**指纹浏览器接口也会探一下**（第 3 个补的）：以前只验 key 文件在不在，不验能不能连上。
`bitbrowserUrl` 指向死端口时自检照样 `[ok]`，真跑才报「请求指纹浏览器本地接口失败」——
那句话看着像网络问题。现在会真的调一次 `ports`（只查有哪些环境在跑，**不开也不关环境**）：

```
[warn] 指纹浏览器接口     连不上 http://127.0.0.1:19998。BitBrowser 开了吗？端口对吗？
[warn] 指纹浏览器接口     密钥被拒（403 …）。核对 bitbrowserKeyFile 里的值…
[ok]   指纹浏览器接口     http://127.0.0.1:54345
[info] 运行中的环境       3 个环境在运行（自检不打开也不关闭它们）
```

连不上记 `[warn]` 而不是 `[fail]`：`allowOpen=false` 时节点复用已开的环境，本来就不需要这个接口；
CI 与无浏览器的机器上跑自检也不该红。

**几个值可以用环境变量临时覆盖**，不必改那台机器上的配置文件、也不必重启：

| 环境变量 | 覆盖 `node.json` 里的 | 什么时候用 |
|---|---|---|
| `COR3_SERVER` | `server` | 服务器换地址了，或同一台机器要临时连另一台 |
| `COR3_REGISTER_CODE` | `registerCode` | 换注册码 |
| `COR3_BITBROWSER_URL` | `bitbrowserUrl` | 指纹浏览器换了端口 |

```bash
set COR3_SERVER=http://10.0.0.9:27070
cor3-node.exe --check node.json   # 会显示覆盖后的地址，并注明来自环境变量
```

规则：**环境变量 > 配置文件**；变量设成空值（`set COR3_SERVER=`）等于没设，不会把地址清空。
`nodeId` 与 `accounts` 故意不支持这样改——那两项换了等于换了台节点，应当改文件。

## 网关配置

`gateway/config.yaml` 里两处名字要分清：

| 字段 | 例子 | 含义 |
|---|---|---|
| `model_name` | `deepseek-v4-1-flash` | 网关对**外**的名字。`COR3_MODEL` 用它，换上游不用改 |
| `litellm_params.model` | `openai/deepseek-v4-1-flash` | 发给**上游**的名字，必须与上游 `/v1/models` 逐字一致 |

**同名两条上游 = 换上游不换模型。** 同一个 `model_name` 写两条 `model_list`，
分别指向 `COR3_UPSTREAM_BASE` 与 `COR3_UPSTREAM_BASE_FALLBACK`，
LiteLLM 的 router 会当成同一模型的两个 deployment：平时分流，超时/5xx/429 时换一条重试，
连续失败进冷却（`cooldown_time`）再放回来试探。

**预算口径不因为多一条上游而变**：预算闸在服务器侧（`COR3_PLANNER_DAILY_LIMIT`，
按「一次总管运行」计数），网关层只留每条上游的 `rpm`。白名单与上下文上限也仍按
`model_name` 生效——换句话说，多配一条备上游不会绕开任何限制，`/v1/models` 也只返回一个名字。

演练（把主上游指到死端口看是否切换）见 [`docs/GATEWAY.md`](docs/GATEWAY.md)。

## 它是怎么干活的两条路

**调度器**（`COR3_SCHEDULER=on`，默认开）：按固定节奏派六条工作流——
卖值钱物品（6h）、收远征与佣兵（2h）、刷市场（2h）、自动接单解任务（按间隔）、防挂机保活、周期观察。
不花钱、不用模型，确定性行为。

**总管**（`COR3_PLANNER=on`，默认关）：每 30 分钟把六个号的余额、名望、进度、最近结果喂给模型，
让它判断「谁该跑什么」，产出任务 JSON，经校验后入队。模型只能引用 `playbooks/` 里已审核的脚本。

两条路互相独立。第一次接通时建议**先只开调度器**，观察几轮再开总管。

## 护栏

这不是玩具，所以边界写得很死。命中 G1–G4 会全局暂停，只能人工恢复：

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
| G9 | 同一账号连续 2 个任务没有进展 → `blocked` |
| G10 | **禁止页面刷新与导航** —— 登录态靠指纹浏览器 profile 维持，刷新会丢授权 |

**G1–G4 命中是严重事件**：节点立即断开所有浏览器、停止领任务；
服务器进入全局暂停，面板出现红色横幅，只能由人填理由后恢复。

模型碰不到键盘：它只能从封闭的动作表里挑，且必须先过 `validate_task`。

## 还没做

> 这一节在 2026-12-07 的 README 重构里被误删，现在从 git 历史恢复。
> 它是**待办的唯一记录处**——主线卡在哪、哪几份脚本等核实、哪两条预期等真号回答。
> 删掉它等于把这些欠账藏起来，所以下面保留原文，只在需要时追加进展。


- 脚本库目前是 JSON（`playbooks/*.json`），不是 YAML。
- 游戏主线的具体脚本：需要按攻略逐个实测补齐。
- **细粒度脚本：函数名已核对完，执行效果还没验。** `market-refresh-steps` / `valuable-sell-steps` /
  `expedition-collect-steps` 三份里的 11 个 `__cor3*` 名字，2026-12-06 已在 seq1 真号页面上
  逐个核对过——**名字全对，但参数形状错了 8 个**（接单只传了单号、卖货全按无参调用、
  `__cor3CollectAll` 其实要远征 ID 而不是「收全部」）。三个 bug 都修了，并加了硬拦截
  （`HELPER_MIN_ARGS` + `check_helper_args`），少传参数现在会在 `--check` 和任务执行两处被拒，
  不再发出畸形 WS 帧后静默成功。
  它们仍标着 `pending`、总管不派——拦路的东西变了：从「名字没核」变成「**执行效果没验**」。
  这三份都有接单/卖货/收取这类写操作，而硬约束是不对真实账号执行写操作。
  解禁条件：在真号上手工下发一次，确认账本真的动了，再把名字从 `pending` 删掉。
  现在在跑的仍然是 6 个 `ext_trigger` 脚本那一套（刷新市场、接单、解任务、收远征全在扩展里跑）。
- **两条预期等着真号上的一句话。** ①`valuable-seller` 卖完 30 秒后读到的余额是不是**当场**涨了
  （不是的话，这条预期得改成「下一次 `auto-jobs` 之后再比」）；②`collect-all` 收远征与佣兵到底
  给不给余额（给才配得一条 `credits > before`，不给就永远不写）。两件都只能上真号看，
  所以现在都没写死：卖的那条已经写了（它本来就该涨），收的那条空着。
  **2026-12-07 进展**：②的技术障碍已拆掉——调度器的 `collect-all` 补了 `ObserveStatus`，
  回执从此带 `credits`、账本会记 delta。**下一步只需让它跑几轮，然后看账本里
  `collect-all` 那些行的 `delta` 是不是恒为 0**：恒为 0 就是「不给余额」，
  有正数就是「给」。这个问题不再需要人盯着，数据自己会说话。

### 主线卡在哪（2026-12-06 实测）

三个 A 机环境都开着，CDP 直连读到的真实状态：

| 号 | 系统版本 | 余额 | 名望 | 主线阶段 |
|---|---|---|---|---|
| seq1 | **3.02** | 21,173 | 10.45 [90/200] | `sv2.stage=os` 未过（11-10 起没动） |
| seq2 | **3.01** | 3,600 | 10 [0/200] | `sv2.stage=os` 未过（11-09 起没动） |
| seq3 | **3.02** | 23,986 | 10.525 [105/200] | `sv2.stage=os` 未过（11-09 起没动） |

- **seq2 的 3.01 是真缺口**：市场要求 3.02，它连单都接不了。升法见
  `docs/03-GAME-DOMAIN-KNOWLEDGE.md`「B 机 seq4/seq6 systemVersion 3.01 → 3.02」——
  游戏内 CORIE Browser 访问 `coretech.corie`，装 CST-HR23 Rev.B 的 v.1.16.05 固件。
- 三个号余额都在涨（扩展在接单），但 `system-flow-progress` 从 11-09/11-10 起就没更新过，
  说明**扩展只赚钱、不推主线**。主线推进目前在系统里没有任何自动化路径。
- 唯一验收口径（`svc-corie.cor3.gg/api/launcher/ranks/current` → `type = the_pillar`）仍然 401：
  页面里确实有 `cor3_access_token`（1819 字符 JWT），但直接拿它调接口回 `Invalid access token`，
  `/api/users/me` 回 400。说明那个 token 不是这个接口要的，验收通道仍未打通。

### 三个 blocked 账号的真正原因（2026-12-06 总管自己诊断出来的）

接通网关后跑第一轮总管，它拒给 seq1/seq2/seq3 排任务，理由是：

> 三者最近一次监视任务都是 `observe_shot` 在第 1 步报「调试命令 Page.captureScreenshot 超时（20 秒）」，
> 页面状态未知，需要先恢复可视化观察通道再排任务。

这是**观察通道坏了**，不是游戏坏了。三个号都在 A 机，而 `node-a` 当时 `online=false`
（`lastSeen` 停在 12-06 20:06）；`node-b` 是在线的。

**2026-12-07 已修掉根因，两层**（细节见 `CHANGELOG.md` 里 12-07 那几条）：

1. **不再判死任务**：截图失败记 `screenshot-failed` 后继续，不再让 `no_progress` +1。
   原来失败一次就 `failed`，连三次 `blocked`（G9）——这就是三个号卡死的链条。
2. **不再挂起**：真因是页面 `visibilityState = hidden`（BitBrowser 放后台），
   Chromium 不为隐藏页面合成新帧，而 `captureScreenshot` 默认要等「下一帧」，
   于是随机挂到超时。改成 **`Page.startScreencast` 等一帧**（浏览器主动推流，不等索取），
   实测 273/222/220ms，连发 6 次全过、最慢 6.1 秒。
   超时也从统一 20 秒拆成「普通命令 20 / 截图 45」，只放宽截图那一档。

**仍需人工做的部分**：

- 把 **A 机的 cor3-node 进程拉起来**（`lastSeen` 要能刷新到当前时间）；
- 起来后手工发一条 `observe_shot` 任务，确认能出图（下面这条命令就是）。

```bash
curl -X POST http://127.0.0.1:27070/api/admin/tasks \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" -H "Content-Type: application/json" \
  -d '{"id":"shot-1","requestKey":"seq1/manual/shot-1","account":"seq1","kind":"observe",
       "actions":[{"do":"observe_status"},{"do":"observe_shot","tag":"smoke"}]}'
```

- 确认出图后，账号还在 `blocked` 的话用 `/api/admin/control` 的 `revoke` 清掉，或者等它自然恢复
  （`TaskState::Done` 会把 `no_progress` 清零，状态也会回 `idle`）。

**还没解释的**：为什么窗口会在后台变成 `hidden`。screencast 让截图不再依赖可见性，
所以这一条不影响功能，但如果哪天需要做「真实点击某处」这类依赖可视坐标的操作，
隐藏窗口的坐标可能对不上——那时再查 BitBrowser 的窗口摆放策略。

### 接网关之后要盯的三件事

1. **预算闸**：`COR3_PLANNER_DAILY_LIMIT` 默认 48 次/天，按「一次总管运行」计数。
   网关层的 `max_budget` 需要 PostgreSQL 才生效（见 `docs/GATEWAY.md` 的说明），
   所以真正管钱的是这个闸。
2. **调度器与总管并存**：`COR3_SCHEDULER` 与 `COR3_PLANNER` 是两条独立的路，
   同时开会各派各的。第一次试点时先 `pause` 调度器，只看总管产出，确认口径再放开。
3. **节点在线与否决定风险**：`node-b` 在线时，调度器派的 `collect-all` / `refresh-markets`
   会**真的写账号**。没盯着的时候宁可先 `paused=true`。

### expect 的 `than: "before"` 现在有明确口径

判定基准是**本任务开始那一刻**的余额（`TaskRow.before_credits`，在 `claim_for_node`
转 `running` 时快照），不是账号上一次任务的读数。

这两者差得很远：`valuable-seller` 每 6 小时跑一次，中间的 `auto-jobs` 可能已经赚了几千 CR。
拿旧读数当基准，卖货会因为「余额比几小时前高」被判达标，而涨的钱其实与卖货无关。
**看账本时别只看 `met`**：一条 `met: true` 只说明「余额比本任务开始时多了」，
不说明「是这件事赚的」。真要归因，得对着 `delta` 与同期别的任务一起看。

老任务（`e595768` 之前入队的）没有这个字段，判定会退回旧口径——退回去至少不比以前差，
但那些任务的 `met` 可信度低，别用它们下结论。

## 常见问题

**节点连不上服务器** —— 先看 `--check` 的「服务器端口可达」，再看两边的 `COR3_REGISTER_CODE` 是否一致。

**截图超时** —— 已修。真因是 BitBrowser 把窗口放后台后 `visibilityState=hidden`，
Chromium 不为隐藏页面合成新帧，而 `Page.captureScreenshot` 要等下一帧。
现在改用 `Page.startScreencast` 等一帧（浏览器主动推流），实测 3 次 273/222/220ms。

**`expect` 判成 `null`** —— 说明回执里没有对应指标。`credits`/`progress`/`renown` 都要靠
`observe_status` 读出来，动作里没有它就永远判不出来。

**看 `met: true` 不等于「这件事赚的」** —— 它只说明余额比本任务开始时多了。
要归因得对着账本的 `delta` 与同期其它任务一起看。

## 仓库结构

```
crates/
  common/    数据结构与护栏规则（纯逻辑，可单测）
  logs/      日志落文件：每天一个、自动轮转与过期清理
  server/    服务器：状态库、任务队列、总管、只读面板
  node/      节点：连接服务器，操作本机指纹浏览器，护栏 + 执行器
gateway/     LiteLLM 的 config.yaml 与 compose 文件
schemas/     任务、动作、总管输出的 JSON Schema
playbooks/   已审核的脚本（动作序列）
docs/        部署、网关、复盘、游戏知识
```

## 文档

- [`docs/RUN-NOW.md`](docs/RUN-NOW.md) —— **现在就跑**：面板地址、令牌、二进制路径、启动停止、日志位置（先读这个）
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) —— **架构裁决**：Rust 是唯一编排层，以及为什么（先读这个）
- [`docs/DEPLOY.md`](docs/DEPLOY.md) —— 从零到六个号的完整部署演练
- [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md) —— 施工进度：十二步逐条对照、还缺什么
- [`docs/FEATURES.md`](docs/FEATURES.md) —— 功能清单与测试覆盖：它到底做到了什么程度
- [`docs/GATEWAY.md`](docs/GATEWAY.md) —— 网关口径与故障切换演练
- [`docs/RUNTIME.md`](docs/RUNTIME.md) —— 运行时行为：自动刷怎么跑、面板、协议、两条硬规矩
- [`docs/UI-GUIDE.md`](docs/UI-GUIDE.md) —— 游戏内界面操作手册：怎么定位组件、怎么点、怎么输入
- [`docs/RELEASE.md`](docs/RELEASE.md) —— 发布流程：构建、打包、校验、替换资产
- [`docs/VERIFY-DOWNLOAD.md`](docs/VERIFY-DOWNLOAD.md) —— 下载后怎么校验文件没被改动
- [`docs/MAINLINE-ACT3.md`](docs/MAINLINE-ACT3.md) —— **主线 ACT 3 第一环实测全链**：桌面文件、CORIE 查人、cito16、2000 CR 与 NETWORK MAP 解锁
- [`playbooks/README.md`](playbooks/README.md) —— 怎么加脚本、怎么核实待核实的函数
- [`CHANGELOG.md`](CHANGELOG.md) —— 每一轮的改动与踩坑记录
- [`docs/OPERATIONS.md`](docs/OPERATIONS.md) —— 推送与网络运维时的故障记录

## 立即启动

```bat
C:\cor3-fleet\start-all.cmd
```

然后打开 <http://127.0.0.1:27070/>，填面板打印出来的管理员令牌。
停止用 `start-all.cmd stop`。细节见 [`docs/RUN-NOW.md`](docs/RUN-NOW.md)。

## 构建

需要 Rust 1.80+。Windows 上是 `x86_64-pc-windows-gnu` 工具链；
若报 `dlltool could not create import library`，把 mingw binutils 的 `as.exe`、`ld.exe` 放进 PATH。

```bash
cargo build --release
cargo test --all
# 产物：target/release/cor3-server.exe 与 cor3-node.exe
```

## 许可

私有项目，未授权请勿使用。
