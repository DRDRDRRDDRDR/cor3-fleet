# 部署演练

照着做一遍，三台东西就能连起来：网关、服务器、节点。全部命令都在仓库根目录执行。

**顺序不能换：网关 → 服务器 → 节点。** 反了也能「启动成功」，但会一直重试，日志里全是连接失败。
每一段末尾都有一条「起完必须看到」，看不到就别进入下一段——后一段的失败十有八九是前一段没通。

## 0. 准备

| 东西 | 在哪 | 说明 |
|---|---|---|
| 服务器 | 任意一台主机，Linux 或 Windows | 跑网关 + 服务器程序。可以和某个节点同机 |
| 节点 | 每台跑指纹浏览器的机器 | 只做出站连接，不需要公网 IP |
| 指纹浏览器 | 节点机器上 | 每个账号一个环境，装好 cor3-helper 扩展 |
| 模型上游 | 任意 OpenAI 兼容供应商 | 地址与密钥填进网关的 `.env` |

编译（在有 Rust 的机器上）：

```bash
cargo build --release
# 产物：target/release/cor3-server、target/release/cor3-node
```

### 0.1 参数在三段之间怎么传

三个「密钥」都是长串，用途完全不同，串了的表现是「明明填了却一直 401 / 一直注册失败」：

| 参数 | 谁生成 | 写在哪 | 谁用 | 串了的表现 |
|---|---|---|---|---|
| `COR3_UPSTREAM_BASE` / `COR3_UPSTREAM_KEY` | 模型供应商 | `gateway/.env` | 网关 | `/v1/models` 通，但一调就 401/502 |
| `COR3_GATEWAY_MASTER_KEY` | 自己定 | `gateway/.env`；**同一个值**另填服务器的 `COR3_GATEWAY_TOKEN` | 网关鉴权、总管调网关 | 面板正常，总管一直 `planner.failed` |
| `COR3_ADMIN_TOKEN` | 自己生成，≥ 8 位 | 服务器环境变量 | 面板登录、`/api/admin/*` | `/healthz` 仍 `ok`，`/api/admin/overview` 401 |
| `COR3_REGISTER_CODE` | 自己生成 | 服务器环境变量 + 节点 `registerCode` | 节点首次注册 | 节点日志「注册失败」并 5 秒重试 |
| 指纹浏览器 API Key | 指纹浏览器里复制 | 一个单行文件，路径填 `bitbrowserKeyFile` | 节点连本机浏览器 | 节点启动前就退，自检一行都不打 |

记忆法：master_key 是**网关 ↔ 服务器**之间，管理员令牌是**人 ↔ 服务器**之间，
注册码是**节点 ↔ 服务器**之间。

生成令牌（`openssl` 在纯 Windows 上没有）：

```bash
openssl rand -hex 16                                    # Linux / macOS / Git Bash
python -c "import secrets;print(secrets.token_hex(16))"  # 有 Python 即可
```

```powershell
# PowerShell：32 位十六进制
$b = New-Object byte[] 16
[Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b)
-join ($b | ForEach-Object { $_.ToString('x2') })
```

生成完立刻记在同一个地方（下一步、节点注册和面板登录都会用到），别指望回头再找。

## 1. 起网关

```bash
cd gateway
cp .env.example .env
# 编辑 .env：COR3_UPSTREAM_BASE、COR3_UPSTREAM_KEY、COR3_GATEWAY_MASTER_KEY
docker compose up -d
```

验证（两条都要过）：

```bash
curl -s http://127.0.0.1:4000/v1/models \
  -H "Authorization: Bearer $COR3_GATEWAY_MASTER_KEY"
# 只应看到 deepseek-v4-1-flash 与 glm-5-3

curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:4000/v1/models
# 应当 401：说明鉴权真的开着，上面那条通是因为 key 对，不是因为谁都能进
```

起不来先看 `docker logs cor3-gateway --tail 50`：`.env` 缺变量时它是启动即退，
不留「端口没开」以外的线索。想换模型只改 `config.yaml` 的 `model_list`，服务器不用动。

## 2. 起服务器程序

### 2.0 最快方式：`start-all.cmd`（Windows，A 机已实测）

```bat
cd C:\cor3-fleet
start-all.cmd            :: 起 server + node-a，并自检 27070
start-all.cmd stop       :: 全部停掉
```

脚本把下面那一堆环境变量固化进去了，起完直接打开 <http://127.0.0.1:27070/>。
**面板要填管理员令牌**，脚本启动时会把它打印出来（同 `COR3_ADMIN_TOKEN`）。

两个必须知道的限制：

- **`.cmd` 必须纯 ASCII。** cmd.exe 按 OEM 代码页（本机 GBK）读 `.cmd`，
  写 UTF-8 中文注释会让解析器崩掉，报一堆 `'xxx' is not recognized`。
- **等待用 `ping -n` 不用 `timeout`。** `timeout` 需要交互式控制台，
  非交互启动时报 `Input redirection is not supported` 并跳过自检。
- 从**拥有作业对象的宿主**（agent 运行时、构建任务、CI）里调用时，
  脚本自检会打印 `[OK]`，但父进程结束后整棵进程树被回收。
  无人值守请用 `Start-Process` 或 `scripts\install-service.ps1`：

  ```powershell
  Start-Process -FilePath 'C:\cor3-fleet\target\release\cor3-server.exe' -WindowStyle Hidden
  ```

### 2.1 手工起（跨平台）

```bash
export COR3_LISTEN=0.0.0.0:8421
export COR3_STATE=./data/cor3-state.json
export COR3_ADMIN_TOKEN=$(openssl rand -hex 16)      # 记下来，面板和调试要用
export COR3_REGISTER_CODE=$(openssl rand -hex 8)     # 记下来，节点注册要用
export COR3_EVIDENCE_DIR=./data/evidence
export COR3_PLAYBOOKS=./playbooks
export COR3_LOG_DIR=./logs            # 日志落文件；`off` 则只写 stdout
export COR3_GATEWAY_URL=http://127.0.0.1:4000/v1
export COR3_GATEWAY_TOKEN=$COR3_GATEWAY_MASTER_KEY   # 与网关 master_key 相同
export COR3_MODEL=deepseek-v4-1-flash
# 备用链不设也有（默认链在代码里）。想换一批候选才需要写：
# export COR3_MODEL_FALLBACKS=aggregate/minimax-m3-1-flash,aggregate/minimax-m4
# 想彻底关掉降级（主模型挂了就让总管失败，不悄悄换模型）：
# export COR3_MODEL_FALLBACKS=off
export COR3_SCHEDULER=off             # 演练期间必关，见下
export COR3_PLANNER=on
export COR3_PLANNER_INTERVAL_SECS=600
export COR3_AGENT=on                  # 执行 agent：把失败变成下一步动作
export COR3_AGENT_INTERVAL_SECS=60
export COR3_AGENT_WINDOW_SECS=900
./target/release/cor3-server
```

**第一次上线一定先关调度器。** 它不看「演练」两个字：节点一注册、账号一出现，
调度器下一轮（默认 30 秒）就按表派活——最先派的是 6 小时一次的卖值钱物品与 2 小时一次的收远征。
演练期间只想要一条手动只读任务，所以用 `COR3_SCHEDULER=off` 起；
核对清单全过之后再改成 `on`（或去掉这一行）重启。

全部变量（`COR3_` 开头的都是这台程序的，节点只认 `COR3_LOG_DIR`；「默认」一列是代码里的缺省值）：

| 变量 | 默认 | 说明 |
|---|---|---|
| `COR3_LISTEN` | `127.0.0.1:8421` | 监听地址。要让别的机器上的节点连进来，必须改 `0.0.0.0:8421` |
| `COR3_STATE` | `./cor3-state.json` | 状态文件。同目录会自动出现 `.prev.json`（退路）与 `.bad-*`（坏文件证据） |
| `COR3_ADMIN_TOKEN` | 空 | 管理接口与面板的令牌。**短于 8 位只 warn 不拦启动**，所以别用能否启动判断它对不对 |
| `COR3_REGISTER_CODE` | 空 | 节点注册码。为空时任何节点都注册不上 |
| `COR3_MODEL` | `deepseek-v4-1-flash` | 总管用的模型名，必须是网关 `model_list` 里的名字 |
| `COR3_MODEL_FALLBACKS` | 三个实测可用的便宜模型 | 主模型上游不可用（502/429/限流）时依次尝试的备用链，逗号分隔。**默认链写在代码里**：不设也有降级；设成 `off`/`none`/空串才关掉。详见 `docs/AI-UPSTREAM.md` |
| `COR3_GATEWAY_URL` | `http://127.0.0.1:4000/v1` | 网关地址，以 `/v1` 结尾 |
| `COR3_GATEWAY_TOKEN` | 空 | 网关 master_key。为空则不带鉴权头发请求，网关会 401 |
| `COR3_PLAYBOOKS` | `./playbooks` | 脚本库。只用来把名字列给总管看，节点跑的是本机那份 |
| `COR3_EVIDENCE_DIR` | `./evidence` | 截图落盘目录，面板点开看大图走 `/api/evidence` |
| `COR3_LOG_DIR` | `./logs` | 日志目录；`off`/`none`/`0`/`false` 关掉落文件（只写 stdout），空串当没设 |
| `COR3_PLANNER` | `on` | `off` 关掉总管（调度器照常跑，只是不再有模型派的新任务） |
| `COR3_PLANNER_INTERVAL_SECS` | `600` | 总管多久跑一轮 |
| `COR3_PLANNER_DAILY_LIMIT` | `48` | 每天最多调几次模型。**这是真正管钱的闸**，网关的 `max_budget` 需要 PostgreSQL 才生效。总管每轮给每个号一条决策，六号一轮六次；要更快推剧情就调高（`start-all.cmd` 里设成 400）。**设 0 会回退到默认 48** |
| `COR3_SCHEDULER` | `on` | `off` 关掉固定工作流的调度器 |
| `COR3_SCHEDULER_INTERVAL_SECS` | `30` | 调度器扫描间隔。改它不会改各工作流的触发间隔（那在 `scheduler.rs` 的 `default_jobs()`） |
| `COR3_SCHEDULER_INCLUDE_SIDE` | 空（关） | 置 `on` 把支线工作流（卖货/收远征/刷市场/接单）加回调度器。**默认关**：2026-12-09 用户要求「不要在任何支线任务上浪费时间」，支线会占住账号让主线抢不到空档 |
| `COR3_SCHEDULER_INCLUDE_MAINLINE` | 空（关） | 置 `on` 每 30 分钟跑一次 `mainline-status`（纯只读诊断）。**默认关**：主线推进动作会改剧情状态（买东西扣钱、装软件占算力、hack 失败扣押金），不适合无人值守批量跑。打开后只跑只读诊断，推进动作仍由人看着面板决定 |
| `COR3_AGENT` | `on` | `off` 关掉执行 agent。它扫最近失败的任务，把「界面定位失败」的账号自动解封并触发重规划；账号级故障只记事件不解封 |
| `COR3_AGENT_INTERVAL_SECS` | `60` | 执行 agent 多久扫一轮 |
| `COR3_AGENT_WINDOW_SECS` | `900` | 只看最近这么宽窗口内结束的任务。窗口太大会在启机瞬间把历史失败全捞出来，连「有人手动停掉的号」也放跑 |
| `COR3_KEEP_DAYS` | `14` | 任务与账本保留天数（今日账本一条不删） |
| `COR3_KEEP_TASKS` | `3000` | 已结束任务最多留多少条，超了从最旧的补删 |

验证：

```bash
curl -s http://127.0.0.1:8421/healthz        # 输出 ok（这条不验令牌）
curl -s -o /dev/null -w '%{http_code}\n' \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" \
  http://127.0.0.1:8421/api/admin/overview   # 200；去掉令牌应当 401
```

浏览器打开 `http://<服务器>:8421/`，填管理员令牌，就是面板。

再确认一眼网关这条腿：面板头部「总管」标签显示正常（不是连续失败），
或 `curl -X POST .../api/planner/run` 之后 `events` 里出现 `planner.run` 且 `rejected` 为空。

## 3. 起节点（每台机器一次）

```bash
cp configs/node.example.json node.json
```

编辑 `node.json`：

| 字段 | 填什么 |
|---|---|
| `nodeId` | 本机名字，例如 `node-a` |
| `server` | 服务器地址，同机时用 `http://127.0.0.1:8421` |
| `registerCode` | 第 2 段生成的注册码 |
| `bitbrowserKeyFile` | 存**比特浏览器设置里的 Local API Token** 的文件路径（文件里只放那一串，单行） |
| `extensionDir` | cor3-helper 扩展目录的绝对路径 |
| `accounts` | 本机负责的账号与环境 ID，例如 `[{"alias":"seq1","envId":"..."}]` |

**这三项可以用环境变量临时覆盖**，不必改文件、也不必为了改一行地址重启：

| 环境变量 | 覆盖字段 |
|---|---|
| `COR3_SERVER` | `server` |
| `COR3_REGISTER_CODE` | `registerCode` |
| `COR3_BITBROWSER_URL` | `bitbrowserUrl` |

规则：环境变量优先；设成空值等于没设（防 `export COR3_SERVER=` 把地址清空）。
`nodeId` 与 `accounts` 故意不支持——换了等于换台节点，应该改文件。
`--check` 会显示覆盖后的值并注明来源。

**先把 key 文件放好再自检**：节点启动时读配置之后、进自检之前就去读 `bitbrowserKeyFile`，
文件不在会直接 `读不到指纹浏览器密钥 <路径>` 退出，`[fail]` 一行都打不出来——
看着像配置错，其实只是缺文件。

```bash
echo '<那一串 key>' > ./bitbrowser.key     # 单行、不带引号、不带空格
```

先自检，不碰浏览器：

```bash
./target/release/cor3-node --check node.json
```

起完必须看到（这是真实输出，未注册的新机器令牌那行是 `[info]`，不算失败）：

```
[ok]   配置文件                         3 个账号
[ok]   节点编号                         node-a
[ok]   服务器地址                       http://127.0.0.1:8421
[ok]   指纹浏览器密钥                   ./bitbrowser.key
[ok]   回执目录可写                     ./spool
[ok]   待补发回执                       0 条（>0 且不下降说明服务器没回 ack）
[ok]   证据目录可写                     ./evidence
[ok]   日志目录可写                     ./logs（每天一个文件，留 7 天）
[ok]   脚本目录                         6 个脚本通过
[ok]   服务器端口可达                   http://127.0.0.1:8421
[info] 节点令牌                         ./node-token.txt（首次启动时换取）

自检通过。
```

「待补发回执」一项永远是 `[ok]`，它是计数器不是检查项：数字一直涨说明回执传不上去，
断线补发卡住了；数字慢慢降到 0 才算正常。

自检除了配置、密钥、目录、端口、令牌，还会把 `playbookDir` 里的脚本按动作表逐个过一遍。
少拷了 `playbooks/`、脚本名对不上、脚本里混进 `restore`，都会在这里就标 `[fail]`：

```
[ok]   脚本目录                         6 个脚本通过
[fail] 脚本 danger.json                第 0 步：终端命令被禁止：restore
```

脚本库要跟着节点一起拷：服务器那份 `playbooks/` 只用来把名字列给总管看，节点跑的是本机的。
两边数量对不上，总管就会派一个本机没有的脚本，表现在回执里是「跳过 N 步」，看着像参数没给对。
拷完在服务器与本机各数一次，两个数字必须相同、也等于 `--check` 报的那个数：

```bash
ls playbooks/*.json | wc -l          # Linux / macOS
(ls playbooks\*.json).Count          # Windows PowerShell
```

只放 `.json`：`.yaml` 两边都不会用到，自检会单独打一行 `[warn]` 提示，但不影响通过。

全部 `[ok]` 后正式启动：

```bash
./target/release/cor3-node node.json
```

起完必须看到日志里这两行（`logs/node-YYYYMMDD.log` 与 stdout 同一份）：

```
注册成功，令牌已保存
已连接服务器 node=node-a server=http://127.0.0.1:8421
```

注册成功后令牌写进 `tokenFile`，下次启动直接复用。换注册码不会踢掉已注册的节点，
但新节点会注册不上——「一台能连、新加一台连不上」时先对这两个码。

**连上之后的两种 WARN 不是失败**，但都要处理，否则任务发下去也跑不了：

```
WARN 环境不可用 account=seq1 env=e1 error=环境 e1 当前没有打开。程序不会自行打开…
WARN 扩展开关维持失败 account=seq1 error=指纹浏览器返回 403 Forbidden：header.x-api-key 验证失败…
```

- 第一条 = 那个环境在指纹浏览器里**没打开**。程序故意不代开（重开会重载页面、可能丢授权），
  人先在指纹浏览器里把它启动起来，保留游戏页，下一轮心跳自己就恢复；
- 第二条 = `bitbrowserKeyFile` 里那串不是比特浏览器的 **Local API Token**（或者软件里没开启 Local API），
  跟「环境没开」是两回事，key 不对时即使环境开着也照样 403。

这两条都是每分钟重复一次的心跳日志，不是崩溃；节点进程会一直挂着等环境就绪。

装成 Windows 服务（管理员 PowerShell）：

```powershell
.\scripts\install-service.ps1 -ExePath C:\cor3\cor3-node.exe -ConfigPath C:\cor3\node.json
```

## 4. 验证一遍完整链路

1. 节点启动后，面板「节点」里出现 `node-a`，状态在线；「账号」里自动出现它上报的账号（`automation`）。
2. 手动下发一个只读任务：

```bash
curl -X POST http://<服务器>:8421/api/admin/tasks \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"id":"t-manual-1","requestKey":"seq1/manual/1","account":"seq1","kind":"observe",
       "actions":[{"do":"observe_status"},{"do":"observe_shot","tag":"first"}]}'
```

3. 等 5 到 20 秒，面板「任务」里它变成 `done`；「账号」的余额有数、今日收益有值；服务器 `data/evidence/<日期>/` 下出现截图。
4. 故意试一次护栏：

```bash
curl -X POST http://<服务器>:8421/api/admin/tasks \
  -H "Authorization: Bearer $COR3_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"id":"t-bad","requestKey":"seq1/bad/1","account":"seq1","kind":"observe",
       "actions":[{"do":"terminal_cmd","cmd":"restore"}]}'
```

应当返回 `终端命令被禁止：restore`，任务不会入队。这条在 API 层就被拒，节点根本收不到。

## 5. 日常

| 想做什么 | 怎么做 |
|---|---|
| 看状态 | 面板 |
| 让总管立刻规划一轮 | `curl -X POST .../api/planner/run -H "Authorization: Bearer $COR3_ADMIN_TOKEN"` |
| 暂停一切 | `POST /api/admin/control {"op":"pause","reason":"..."}` |
| 恢复 | `{"op":"resume","reason":"..."}`，理由会进事件表 |
| 冻结某个号 | `POST /api/admin/accounts` 带 `"frozen":true` |
| 改护栏阈值 | `PUT /api/admin/policies`，提交完整策略，版本号自动加一 |

### 日志在哪

两台程序都写两处：stdout 一份，文件一份。

| 程序 | 文件 | 谁决定目录 |
|---|---|---|
| 服务器 | `logs/server-YYYYMMDD.log` | 环境变量 `COR3_LOG_DIR`，默认 `./logs` |
| 节点 | `logs/node-YYYYMMDD.log` | `node.json` 的 `logDir`，默认 `./logs`；`COR3_LOG_DIR` 可临时改道 |

- 每天一个文件，本地日期跨天自动换（`server-20261203.log` 后面是 `server-20261204.log`）；
- 换文件时顺手删过期的，**留最近 7 天**（`server-*` 以外的东西一个都不碰）；
- `COR3_LOG_DIR=off`（`none`/`0`/`false` 同理）关掉落文件，只写 stdout；
- 文件写不进去不拦启动：stdout 还有一份，进程不会因为磁盘满跟着挂掉。

找「昨晚为什么断了」：

```bash
ls -t logs/ | head            # 最近几天
grep -n "总管运行失败\|状态文件读不出来" logs/server-*.log | tail
grep -n "连接失败\|注册失败" logs/node-*.log | tail      # 节点机器上
```

节点开机先跑一次自检，日志目录写不进去会当场标 `[fail]`：

```bash
./cor3-node --check node.json     # 其中一行「日志目录可写」
```

## 6. 状态文件坏了怎么回退

服务器每次**读得动**状态文件时，都会在同一目录留一份 `<原名>.prev.json`（内容是上一次读得动的那份，逐字复制）。
所以目录里会有三类文件：

| 文件 | 是什么 | 能不能用 |
|---|---|---|
| `cor3-state.json` | 当前状态 | 正常时唯一要留的 |
| `cor3-state.prev.json` | 上一次读得动的那份 | **能直接退回去** |
| `cor3-state.json.bad-<时间>` | 读不出来的坏文件原件 | 证据，解析不了 |

坏掉之后 `logs/server-YYYYMMDD.log` 里会有一行 error，直接点名退路：

```
状态文件读不出来，本次以空状态启动
可回退的上一次好状态：/data/cor3-state.prev.json（2026-12-03 19:16:43，119 字节）——把它复制回 /data/cor3-state.json 再启动即可
```

面板事件表里那条 `state.recovered` 的 `details.rollback` 也有同样的内容（`file` / `at` / `atLocal` / `bytes` / `howTo`）。

回退三步（先停服务器，别让后台线程把空状态落盘覆盖）：

```bash
# 1. 停服务器（Ctrl+C 或 systemctl stop cor3-server）
# 2. 退回上一份好状态（坏的 .bad-* 留着，别删）
cp /data/cor3-state.prev.json /data/cor3-state.json
# 3. 重启服务器
./target/release/cor3-server
```

回来后核对：面板「账号」里六个号都在、`events` 里没有新的 `state.recovered`。
**回退丢的是「上次启动到现在」这段**（账本与事件少了这一截），账号与节点令牌都在。

没有 `.prev.json`（首次启动就没读过状态、或状态文件一直不存在）时日志会写「没有 .prev.json 可回退」，
那就只能空启动，节点会自己拿注册码重换令牌、账号按注册信息重建，账本从这一刻重新记。

## 7. 出问题先看哪里

| 现象 | 先看 |
|---|---|
| 节点显示离线 | 节点机器上 `logs/node-YYYYMMDD.log`；服务器端口通不通 |
| 任务一直 `queued` | 账号是不是 `blocked`/`disabled`；节点在不在这台机器上 |
| 任务 `failed` 且带 `rule` | 任务结果里的 `rule` 字段与节点日志同一行，那是护栏在拦，不是程序坏 |
| 任务 `unknown` | 执行到一半出错，**不会自动重试**，需要人看截图后手动处理 |
| 扩展开关不生效 | 节点日志里「扩展开关已维持」是否出现；`alarms` 是否为 0 |
| 总管不派任务 | `events` 里 `planner.run` 的 `rejected` 字段写了原因 |
| `/api/admin/*` 一律 401 但 `/healthz` 是 `ok` | 令牌本身错了（很可能是 master_key 填进了 `COR3_ADMIN_TOKEN`） |
| 节点日志「注册失败」每 5 秒一行 | 注册码与服务端不一致，或 `COR3_LISTEN` 还是默认的 `127.0.0.1`（别的机器连不进来） |
| 节点日志「环境不可用」 | 那个环境没在指纹浏览器里打开；程序不代开，人去开 |
| 节点日志「扩展开关维持失败 403」 | `bitbrowserKeyFile` 不是 Local API Token，或软件里没开 Local API |

## 8. 全程核对清单

从空机器到六个号上线，按这个顺序打勾；哪一项打不上勾，就是那一项还没做完，
不要跳到下一项去猜（猜出来的现象往往指向错误的方向）。

| # | 做什么 | 打勾的标准 |
|---|---|---|
| 1 | `cargo build --release` | `target/release/` 下有 `cor3-server` 与 `cor3-node` |
| 2 | 网关 `.env` 三件套填好 | `COR3_UPSTREAM_BASE` / `COR3_UPSTREAM_KEY` / `COR3_GATEWAY_MASTER_KEY` 都不是示例值 |
| 3 | `docker compose up -d` | `docker ps` 里 `cor3-gateway` 是 `Up` |
| 4 | `/v1/models` 带 key | 只回 `deepseek-v4-1-flash` 与 `glm-5-3` |
| 5 | `/v1/models` 不带 key | 401 |
| 6 | 生成管理员令牌与注册码 | 两个串都记下来了（≥ 8 位） |
| 7 | 服务器变量填好（含 `COR3_SCHEDULER=off`）并启动 | 进程不退出 |
| 8 | `/healthz` | `ok` |
| 9 | `/api/admin/overview` 带令牌 | 200；去掉令牌 401 |
| 10 | 面板能登录 | 三张表都在（账号/工作流/任务与事件） |
| 11 | 手动 `POST /api/planner/run` | `events` 有 `planner.run`，`rejected` 为空 |
| 12 | 节点 key 文件就位 | `--check` 的「指纹浏览器密钥」是 `[ok]` |
| 13 | `playbooks/` 拷到节点 | 两边 `ls playbooks/*.json \| wc -l` 相同，且等于自检报的数 |
| 14 | `cor3-node --check` | 全 `[ok]`，末行「自检通过。」 |
| 15 | 启动节点 | 日志出现「注册成功，令牌已保存」「已连接服务器」 |
| 16 | 面板「节点」 | 本机在线 |
| 17 | 面板「账号」 | 上报的账号自动出现，模式 `automation` |
| 18 | 发一个只读任务（第 4 节） | 任务变 `done`，账号余额有数，`data/evidence/<日期>/` 出现截图 |
| 19 | 护栏反证（第 4 节） | 带 `restore` 的任务在 API 层被拒，节点收不到 |
| 20 | 六个号都上报 | 账号表六行都在线，没有 `blocked`/`disabled` |
| 21 | 打开调度器（去掉 `COR3_SCHEDULER=off` 重启） | 下一轮出现 `valuable-seller` / `collect-all` 等任务；同一账号同时只有一个在跑 |

第 18、19 两项就是「链路真的通了」的证据：一个证明**动作能落到浏览器上并带回结果**，
一个证明**红线在服务器这一层就拦住了**。两者都过，才谈得上交给调度器自己跑。

第 20、21 项之前调度器一直是关的——这是有意的：六行账号一出现，调度器 30 秒内就会派活，
先派的是卖货与收远征。演练阶段手上只有只读任务，才不会出现「我只是想验一下链路，
结果它自己把东西卖了」。

