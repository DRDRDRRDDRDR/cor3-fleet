# 部署演练

照着做一遍，三台东西就能连起来：网关、服务器、节点。全部命令都在仓库根目录执行。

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

## 1. 起网关

```bash
cd gateway
cp .env.example .env
# 编辑 .env：COR3_UPSTREAM_BASE、COR3_UPSTREAM_KEY、COR3_GATEWAY_MASTER_KEY
docker compose up -d
```

验证：

```bash
curl -s http://127.0.0.1:4000/v1/models \
  -H "Authorization: Bearer $COR3_GATEWAY_MASTER_KEY"
```

应当只看到 `deepseek-v4-1-flash` 与 `glm-5-3`。想换模型只改 `config.yaml` 的 `model_list`，服务器不用动。

## 2. 起服务器程序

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
export COR3_PLANNER=on
export COR3_PLANNER_INTERVAL_SECS=600
./target/release/cor3-server
```

验证：

```bash
curl -s http://127.0.0.1:8421/healthz          # 应当输出 ok
```

浏览器打开 `http://<服务器>:8421/`，填管理员令牌，就是面板。

## 3. 起节点（每台机器一次）

```bash
cp configs/node.example.json node.json
```

编辑 `node.json`：

| 字段 | 填什么 |
|---|---|
| `nodeId` | 本机名字，例如 `node-a` |
| `server` | 服务器地址，同机时用 `http://127.0.0.1:8421` |
| `registerCode` | 第 2 步生成的注册码 |
| `bitbrowserKeyFile` | 存指纹浏览器 API Key 的文件路径（文件里只放那一串 key） |
| `extensionDir` | cor3-helper 扩展目录的绝对路径 |
| `accounts` | 本机负责的账号与环境 ID，例如 `[{"alias":"seq1","envId":"..."}]` |

先自检，不碰浏览器：

```bash
./target/release/cor3-node --check node.json
```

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

注册成功后令牌写进 `tokenFile`，下次启动直接复用。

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
