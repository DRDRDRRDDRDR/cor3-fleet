# cor3-fleet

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

## 安全边界

这不是玩具，所以边界写得很死：

| 护栏 | 内容 |
|---|---|
| G1 | 终端命令只允许白名单，`restore`（清档）在服务器与节点两层都被拒 |
| G2–G3 | 危险输入与二次确认词拦截 |
| G5 | 单任务动作数上限（默认 60） |
| G9 | 连续多次失败自动 `blocked`，等人工处理 |
| G10 | **禁止页面刷新与导航**——登录态靠指纹浏览器 profile 维持，刷新会丢授权 |

模型碰不到键盘：它只能从封闭的 11 种动作里挑，且必须先过 `validate_task`。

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

- [`docs/DEPLOY.md`](docs/DEPLOY.md) —— 从零到六个号的完整部署演练
- [`docs/GATEWAY.md`](docs/GATEWAY.md) —— 网关口径与故障切换演练
- [`docs/RUNTIME.md`](docs/RUNTIME.md) —— 运行时行为：自动刷怎么跑、面板、协议、两条硬规矩
- [`docs/UI-GUIDE.md`](docs/UI-GUIDE.md) —— 游戏内界面操作手册：怎么定位组件、怎么点、怎么输入
- [`docs/RELEASE.md`](docs/RELEASE.md) —— 发布流程：构建、打包、校验、替换资产
- [`docs/VERIFY-DOWNLOAD.md`](docs/VERIFY-DOWNLOAD.md) —— 下载后怎么校验文件没被改动
- [`playbooks/README.md`](playbooks/README.md) —— 怎么加脚本、怎么核实待核实的函数
- [`CHANGELOG.md`](CHANGELOG.md) —— 每一轮的改动与踩坑记录
- [`docs/OPERATIONS.md`](docs/OPERATIONS.md) —— 推送与网络运维时的故障记录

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
