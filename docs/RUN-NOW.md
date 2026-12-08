# COR3 舰队 —— 现在能跑的东西，和它们的路径

> 最后更新 2026-12-08 08:45（本文件是「拿到手就能用」的入口，不是施工进度。
> 进度看 `PROJECT-STATUS.md`，界面细节看 `UI-GUIDE.md`。）

---

## 一、现在就开：面板

系统已经在跑，直接打开：

```
http://127.0.0.1:27070/
```

**会要你填管理员令牌**，填这个：

```
f85b0986739aa62feeb3521d5b5d59ff
```

填一次点「保存」，之后浏览器记住，刷新不用再填。

面板上能看到什么（都是实时从库和节点读的，不是写死的）：

| 区域 | 内容 |
|---|---|
| 顶部 | 运行中 / 总管状态 / 在线节点数 / 策略版本 / 最后刷新时间 |
| 待处理 | 按「拖了多久」排序的问题，最久的在最前 |
| 概览 | 账号数、在线节点、执行中、排队、卡住、未达标、expect 采纳率、**今日合计收益** |
| 节点 | 每个节点的版本、环境数、心跳（在线/离线 + 多久前） |
| 账号 | 每个号一行：节点、模式、状态、余额、**今日收益**、名望、最近任务、冻结按钮 |
| 工作流 | 每个工作流的成功/失败/撤销次数、成功率、平均耗时 |
| 脚本 | 每个脚本跑了几次、走了几步、跳过几步（跳过=参数没对上、那步没执行） |
| 任务 | 最近的队列与结果 |
| 事件与护栏 | 护栏拦截记录、严重事件 |

---

## 二、二进制

```
C:\cor3-fleet\target\release\cor3-server.exe     4.13 MB   2026-12-08 08:11
C:\cor3-fleet\target\release\cor3-node.exe       3.84 MB   2026-12-08 08:08
```

**这两个是当前版本**，包含今天全部改动：
- `ui_click` 支持 `count`（双击，`count:2`）
- `helper_call` 调用前先判函数存在
- `app_close` 真的关窗口并回读确认
- 新的只读观察字段 `taskbar`（任务栏逐项锁定状态）

> 判据：**二进制时间必须晚于源码时间**。
> 今天有一轮就是二进制停在 04:26、源码改到 07:36，跑的一直是旧版。
> 用旧二进制测出来的结论全是假的。

---

## 三、启动 / 停止

### 一键（推荐）

```
C:\cor3-fleet\start-all.cmd
```

双击即可。它做四件事：设好 9 个环境变量 → 先起 server 再起 node →
自检 27070 是否在监听 → 打印面板地址和令牌。

停止：

```
C:\cor3-fleet\start-all.cmd stop
```

### 无人值守 / 开机自启

```
C:\cor3-fleet\scripts\install-service.ps1       注册成服务
C:\cor3-fleet\scripts\install-autostart.ps1     写启动项
C:\cor3-fleet\scripts\uninstall-service.ps1     卸载服务
```

### 手工（跨平台）

环境变量清单见 `docs/DEPLOY.md` §2.1。

---

## 四、配置文件

| 文件 | 作用 |
|---|---|
| `C:\cor3-fleet\data\node-a.json` | A 机节点配置：nodeId、服务器地址、注册码、三个 envId、证据/spool/脚本目录 |
| `C:\cor3-fleet\data\cor3-state.json` | **全部运行状态**（1.3 MB）：账号、任务、账本、事件、策略。删它等于清空重来 |
| `C:\cor3-fleet\playbooks\*.json` | 11 份脚本，见下节 |

**注意**：`allowed_apps` 这类策略改代码**不生效** ——
服务器读的是 `cor3-state.json` 里已落盘的那份。
改策略要用 `PUT /api/admin/policies` 热更新（会 bump 版本号）。

---

## 五、脚本（11 份）

```
C:\cor3-fleet\playbooks\
```

| 脚本 | 干什么 |
|---|---|
| `status-snapshot.json` | 读状态、截图、落账本 |
| `daily-ops.json` | 每日任务 |
| `keep-alive.json` | 保活 |
| `market-refresh.json` / `-steps.json` | 刷市场 |
| `valuable-sell.json` / `-steps.json` | 卖贵重物品 |
| `expedition-collect.json` / `-steps.json` | 收远征 |
| `mainline-open-browser.json` | 主线：开浏览器走地址栏 |
| `mainline-updater-open.json` | 主线：开更新器读版本 |

**每份脚本都能被单元测试校验格式**（`every_repo_playbook_passes_format_check` 自动遍历目录）。
新加脚本自动纳入检查，不用改测试。

---

## 六、日志与证据

| 路径 | 内容 |
|---|---|
| `C:\cor3-fleet\logs\server-20261208.log` | 服务器日志，每天一个，留 7 天 |
| `C:\cor3-fleet\data\evidence\2026-12-08\` | 截图证据，文件名带时间戳 |
| `C:\cor3-fleet\data\spool-a\` | 节点回执补发队列 |

---

## 七、网关（LiteLLM，不在本仓）

```
4000 端口   LISTEN   ← LiteLLM 网关
```

配置在 `C:\cor3-fleet\gateway\config.yaml`。
总管要用它，所以 `COR3_GATEWAY_URL=http://127.0.0.1:4000/v1`。

---

## 八、现在系统的真实状态

```
在线节点   2 / 2      node-a v0.2.0 · node-b v0.1.0
账号       6
执行中     0
排队       0
卡住       3          seq4 / seq5 / seq6
今日合计   -487 CR
```

**六个号的明细**：

| 号 | 节点 | 状态 | 余额 | 今日 |
|---|---|---|---|---|
| seq1 | node-a | idle | 23,812 | 0 |
| seq2 | node-a | idle | 3,600 | 0 |
| seq3 | node-a | idle | 28,476 | −487 |
| seq4 | node-b | **blocked** | 6,100 | 0 |
| seq5 | node-b | **blocked** | 175,875 | 0 |
| seq6 | node-b | **blocked** | 19,856 | 0 |

**seq4/5/6 为什么卡住**：它们在 B 机，而 `node-b` 跑的是 **0.1.0 旧版**，
`dist/node-b/` 还缺 `playbooks/` 目录。要恢复得把那台机器的二进制换掉 ——
**这一步只能人工做**（双击 B 机的 `run-node.cmd`）。

---

## 九、已知限制（写在前面，省得踩）

1. **`.cmd` 必须纯 ASCII。** cmd.exe 按 OEM 代码页读，UTF-8 中文注释会让它崩掉。
2. **批处理里等待用 `ping -n`，不用 `timeout`。** `timeout` 需要交互式控制台。
3. **`ui_components` 会截断**（`truncated=true`，封顶 120）。
   看到它就不能断言「某个组件不存在」——浏览器和更新器开着时会把别的组件挤出范围。
4. **`ui_click` 按文字点会 not-found** 的地方：Messenger 侧栏（`DialogCard` 结构）、
   英文应用名（界面显示中文）。用 `[data-component-name="..."]` 选择器。
5. **任何 not-found 都记 `unknown`，连几次把账号推进 `blocked`。**
   今天 seq2 被推了三次。写脚本时先用 `observe_page` 拿真实结构。
6. **`helper_call` 写错函数名同样会推 blocked。** 现在调用前会先判存在，
   报错会告诉你去 `observe_page functions` 拉真实清单。
7. **页面上有 91 个 `__cor3*` 函数，脚本只用了 11 个。**
   主线能力（`__cor3AutoJobGetNetworkMap` / `OpenFolder` / `LoginWithAccess` 等）都在，
   只是还没写成脚本。这是步 11 剩下的活。
