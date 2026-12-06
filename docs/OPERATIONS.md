# 推送与网络运维记录

  > 从旧版 README.md 的「未推送」一节搬出来。记录的是**当时**为什么推不上去，
  > 以及最后怎么解决的。留着是为了下次再遇到同样症状时能对上号。

## 未推送

网络不通时，提交留在本地，攒着下次一起推。每行写清本地提交号与原因。

- **2026-12-06 22:02 积压已清空**：`afe5a8c..126626b` 一次推上去，72 条全部到了 origin/main。
  **根因定位到了**：本机 `karing` 开着系统代理（`mixed_port 3067`），但 git 用的 libcurl
  **不读 Windows 系统代理设置**，于是每一次 `git push` 都是裸连——这才是「读通写不通、
  全程无 401」折腾了十几轮的真原因，不是凭据、也不是 GitHub 抽风。
  验证方式：`Invoke-WebRequest -Proxy http://127.0.0.1:3067` 访问
  `.../info/refs?service=git-receive-pack` 直接回 401（链路通、只缺认证头）；
  加一次性 `git -c http.proxy=http://127.0.0.1:3067 push origin main` 立刻成功。
  **没有改 remote、没有改任何持久配置、没有 force push**，只在这一次命令上加了 `-c`。
  后续每轮推送都带这个 `-c` 参数即可；如果哪天代理端口变了，改这一个数字就行。

- `126626b`（未达标与缺预期也按工作流合并）2026-12-06 21:55：本轮提交后即推送成功（见上一条），
  不在积压里。留这一行只是把「这轮的提交号」与「积压清空」对上号。

- `fa2178f`（告警一条一行 + `Stalled.last_task`）2026-12-05 17:40：开工时工作区 clean、
  本地领先 70 条、落后 0，直接开发（上轮定性：链路对上传不通）。提交后按规程 3 次 `git push`，
  全是 **75 秒零输出被 timeout 杀掉**（rc=124，输出文件 0 字节）；同一刻
  `git ls-remote origin main` 秒回 `afe5a8c`——**读通写不通**，与前面十几轮同一个病，
  **全程没有 401**（不是凭据问题）。按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），线性领先 71 条，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `a0ed441`（告警合并与排序搬进服务器 `overview.alerts[]`）2026-12-05 16:20：
  开工先试推积压，一次 `git push` 60 秒**零输出被 timeout 杀掉**（rc=124，输出文件 0 字节）；
  提交后又按规程重试 2 次（间隔 10 秒），同样 75/75 秒零输出（rc=124，0 字节）。
  这次连 `git ls-remote origin main` 也**不再秒回**（20 秒无输出）——**读写都不通**，
  与前面「读通写不通」不是同一种表现，但仍**全程没有 401**（不是凭据问题）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），线性领先 68 条，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `6fbe779`（告警带 `since` + 面板按「拖了多久」排）2026-12-05 15:06：开工先试推积压（上轮教训），
  一次 `git push` 90 秒**零输出被 timeout 杀掉**（rc=124，输出文件 0 字节）；提交后又按规程重试 3 次，
  同样 90/90/90 秒零输出（rc=124，0 字节）；同一刻 `git ls-remote origin main` 秒回 `afe5a8c`——
  **读通写不通**，与前面十几轮同一个病，**全程没有 401**（不是凭据问题）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），线性领先 67 条，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `79e50ea`（缺预期告警 `expect.missing`）2026-12-05 13:45：开工先试推积压（上轮的教训是「读通就该先推」），
  一次 `git push` 21 秒后 `Failed to connect ... after 21057 ms`；提交后又 3 次 `git push` 全是
  **零输出被 timeout 杀掉**（rc=124，90/90/90 秒，输出文件 0 字节）；同一刻 `git ls-remote origin main`
  秒回 `afe5a8c`——**读通写不通**，与前面几轮同一个病，**全程没有 401**（不是凭据问题）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），线性领先 65 条，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `c39ca8c`（采纳率分母算脚本）2026-12-05 12:35：3 次 `git push` 全是**零输出被 timeout 杀掉**
  （rc=124，90/90/90 秒，输出文件 0 字节）；开工前 `git ls-remote origin main` 还是秒回的
  `afe5a8c`（读通），第 3 次之后同一刻再读变成 `fatal: expected flush after ref listing`——
  **读也断了**，与前面几轮「整条链路不通」同一个病，**全程没有 401**（不是凭据问题）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），线性领先 63 条，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `20d234b`（采纳率双分母）2026-12-05 11:35：3 次 `git push` 全是**零输出被 timeout 杀掉**
  （rc=124，75/75/90 秒，输出文件 0 字节）；第 3 次之后同一刻 `git ls-remote origin main` 变成
  `Recv failure: Connection was reset`——**整条链路不通**（读也断），**全程没有 401**，
  所以和「凭据过期」不是同一个病。按规程未改 remote、未 force push、未动凭据文件，满 3 次即停；
  收尾记录完再试 1 次（rc=128，`Recv failure: Connection was reset`），链路仍未恢复。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），是一串线性领先的提交（60 条），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `b8a87e2`（调度器带预期）2026-12-05 10:35：3 次 `git push` 全是**零输出被 timeout 杀掉**
  （rc=124，60/60/75 秒，输出文件 0 字节）；第 3 次之后同一刻 `git ls-remote origin main` 也变成
  `Failed to connect to github.com:443 after 21011 ms`——**整条链路不通**（读也断），**全程没有 401**。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），是一串线性领先的提交（58 条），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。
  注意：上一轮定性过「401 = 凭据过期」，本轮**没有**出现 401，所以先别急着换凭据，先看链路。

- `78370c8`（未达标告警 + 采纳率 + progress 指标）2026-12-04 15:27：3 次 `git push` 全失败，
  **这次确认是 401，不是链路**——和前面十几轮的「连接被重置/零输出」不是同一个病。
  第 1 次 90 秒零输出被 `timeout` 杀掉（rc=124，输出 0 字节）；第 2 次带 `GIT_CURL_VERBOSE=1`
  看清了：TLS 握手正常、请求头发完，`GET .../info/refs?service=git-receive-pack` 直接回
  `HTTP/1.1 401 Unauthorized`（`www-authenticate: Basic realm="GitHub"`），而且**请求里根本没有
  `Authorization` 头**——`credential.helper` 确实是 `store`，但 `~/.git-credentials` 里那条仍是
  12-03 00:45 写的 `x-access-token`（已失效）；401 之后 push 不退出、静默挂到超时
  （第 2 次 45 秒、第 3 次 30 秒）。同一刻 `git ls-remote origin main` 秒回 `afe5a8c`（读是匿名读）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  **下次先换凭据**（有效 PAT 或 `gh auth login`），不换就只会再撞 401；
  换好之后 `git push origin main` 一次推上去即可——本地与远端没有分叉（远端仍停在 `afe5a8c`）。

- `686ff11`（动作细版脚本 + 待现场核实）2026-12-04 14:11：3 次 `git push` 全是**零输出被 timeout 杀掉**
  （rc=124，60/60/75 秒，输出文件 0 字节，一句提示都没有）；第 3 次之后同一刻
  `git ls-remote origin main` 也变成 `Failed to connect to github.com:443 after 21301 ms`
  ——这轮是**整条链路不通**（读也断），**全程没有 401**，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交（54 条），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `5020011`（expect 判定）2026-12-04 13:12：3 次 `git push` 全是**零输出被 timeout 杀掉**
  （rc=124，60/60/75 秒，输出文件 0 字节，一句提示都没有）；同一刻 `git ls-remote origin main`
  秒回 `afe5a8c`——读通写不通，**全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交（52 条），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `045634c`（参数快照）2026-12-04 11:44：3 次 `git push` 全是**零输出被 timeout 杀掉**
  （rc=124，每次 60 秒，输出文件 0 字节，一句提示都没有）；第 3 次之后同一刻
  `git ls-remote origin main` 也变成 `Recv failure: Connection was reset`——
  这轮是**整条链路不通**（读也断），**全程没有 401**，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `eb57f56`（连续跳过告警）2026-12-04 10:25：3 次 `git push` 全是**零输出被 timeout 杀掉**（rc=124，
  60 秒一次，输出文件 0 字节，一句提示都没有）；同一刻 `git ls-remote origin main` 秒回 `afe5a8c`
  ——读通写不通，**全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `e8f9165`（脚本跳过汇总）2026-12-04 09:02：3 次 `git push` 全失败——
  第 1、2 次都是 `Recv failure: Connection was reset`（各隔 10 秒），
  第 3 次 100 秒零输出被 `timeout` 杀掉（rc=124）；同一刻 `git ls-remote origin main` 秒回 `afe5a8c`
  ——读通写不通，**全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `820e05b`（部署演练 + 参数对照表）2026-12-04 07:52：3 次 `git push` 全失败——
  第 1、2 次都是 90 秒零输出被 `timeout` 杀掉（rc=124，一句提示都没有），
  第 3 次 `Recv failure: Connection was reset`；同一刻 `git ls-remote origin main` 也是同样的
  `Connection was reset`，所以是**整条链路不通**，不是凭据（全程没有 401）。
  按规程未改 remote、未 force push、未动凭据文件，满 3 次即停。
  本地与远端没有分叉（远端仍停在 `afe5a8c`），网络恢复后 `git push origin main` 一次推上去即可，
  不需要 merge、不需要 rebase。

- `858fe0e`（日志清单 + 日期下拉）2026-12-04 06:25：3 次 `git push` 全失败——
  第 1 次 `Recv failure: Connection was reset`；第 2 次 60 秒零输出被 `timeout` 杀掉；
  第 3 次又是 `Recv failure: Connection was reset`。这轮连**读方向也残缺**：同一刻
  `git ls-remote origin main` 报 `fatal: expected flush after ref listing`（数据只收到一半），
  所以是整条链路不稳，**全程没有 401**。按规程未改 remote、未 force push、未动凭据文件，
  重试满 3 次即停。本地与远端没有分叉（远端仍停在 `afe5a8c`），网络恢复后
  `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `36aa3d6`（面板看日志 + 文件去颜色码）2026-12-04 05:20：3 次 `git push` 全是
  `Recv failure: Connection was reset`（每两次之间等 10 秒），第 3 次之后同一刻
  `git ls-remote origin main` 也变成 `Failed to connect to github.com:443 after 21058 ms`
  ——这一轮是**整条链路不通**，不是凭据（全程没有 401）。按规程未改 remote、未 force push、
  未动凭据文件，满 3 次即停。本地与远端没有分叉（远端仍停在 `afe5a8c`），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `5b8653b`（日志落文件）2026-12-03 20:45：3 次 `git push` 全部 60 秒零输出被超时杀掉（rc=124，
  一句提示都没有），同一刻 `git ls-remote origin main` 秒回 `afe5a8c`——读通写不通，
  **全程没有 401**，和前面几轮同一个病：这条链路对上传方向不通，不是凭据。
  按规程未改 remote、未 force push、未动凭据文件，重试满 3 次即停。
  本地与远端没有分叉（远端一直停在 `afe5a8c`），是一串线性领先的提交，
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `18dc468`（状态文件损坏后可回退）2026-12-03 19:25：3 次 `git push` 全失败，两种表现——
  第 1 次 `Recv failure: Connection was reset`，第 2 次 75 秒零输出被超时杀掉（rc=124），
  第 3 次 `Failed to connect to github.com:443 after 21415 ms`。同一刻 `git ls-remote origin main`
  也是 `Connection was reset`——这轮**整条链路不通**（不是凭据：全程没有 401）。
  按规程未改 remote、未 force push、未动凭据文件，重试满 3 次即停。
  本地与远端**没有分叉**，只是一串线性领先的提交（条数每轮都变，不写死），
  网络恢复后 `git push origin main` 一次推上去即可，不需要 merge、不需要 rebase。

- `20a085f`（合并远端 `afe5a8c`）与 `b849c11`（状态文件损坏不再静默清空）2026-12-03 18:20：
  本轮 4 次 `git push` 全部失败，三种表现——第 1 次 90 秒零输出被超时杀掉；
  第 2 次 `GIT_CURL_VERBOSE=1` 显示 TLS 握手就花了 **90 秒**（`Trying 57.155.223.240:443`
  → `ALPN: server accepted http/1.1`），请求头刚发完就
  `schannel: server closed abruptly (missing close_notify)`；第 3、4 次又是零输出超时。
  同一刻 `git ls-remote origin main` 秒回 `afe5a8c`（读通写不通），所以不是凭据（全程没有 401），
  是这条链路对上传方向不通。按规程未改 remote、未 force push、未动凭据文件。
  **分叉已经合上了**：本地与远端现在没有分叉，只是一串线性领先的提交（本轮新增 3 条：
  合并、功能、本条记录），网络恢复后 `git push origin main` 一次推上去即可，不需要再 merge、不需要 rebase。

- `08504dc`（脚本名口径对齐）2026-12-03 16:52：3 次 `git push` 仍不通，但这次**没有 401**——
  第 1 次 60 秒零输出被杀，第 2 次 `GIT_CURL_VERBOSE` 显示 `Trying 20.205.243.166:443` 后
  `Failed to connect ... after 21091 ms`，第 3 次又是 60 秒零输出；同一刻 `git ls-remote origin main`
  秒回 `afe5a8c`（读通写不通）。按规程未改 remote、未 force push、未动凭据。
  **注意这次有分叉**：远端 `main` 已到 `afe5a8c`（另一条线的「修服务器反复退出」，直接建在 `5663910` 上，
  与本地 `2c992e1` 同主题但内容不等价——`store.rs` 那条带了 467 行改动，本地这条只有 22 行）。
  本地比远端多 29 条、远端多 1 条，网络恢复后不能直接 push，要先 `git fetch && git merge origin/main`
  看冲突（`store.rs`、`README.md`、`docs/INCIDENT-DEADLOCK.md` 三处会撞），合并后重跑 `cargo test` 再推。
  这条分叉是两条线并行改同一批文件造成的，和换行符无关（`.gitattributes` 已经挡住了那种）。
  **（已处理：见本表最上面 `20a085f`，2026-12-03 17:57 已合并，只剩「本地领先」不再是分叉。）**

- `ade6a77`（`--check` 校验脚本目录）2026-12-03 15:35：3 次 `git push` 全是
  `Recv failure: Connection was reset`，第三次 60 秒超时被杀；同一刻 `git ls-remote origin main`
  也是同样的 reset——这次是**整条链路不通**，不是凭据（没有出现 401）。按规程未改 remote、未 force push。
  本地比远端多 26 条，包含之前攒着的 24 条。网络恢复后 `git push origin main` 一次推上去即可，
  本地与远端没有分叉（远端从未走到本地之外的提交），不需要 rebase。
  若这次恢复后出现 **401**，那就是凭据又过期了（`~/.git-credentials` 里 github 那条仍是
  `Dec 3 00:45` 的 `x-access-token`），需要换一个有效 PAT 或 `gh auth login`。

- `6059e5c`（清零告警）2026-12-03 14:22：还是 **401**，第四次了，原因没变。
  `GIT_CURL_VERBOSE=1` 显示 `GET .../info/refs?service=git-receive-pack` 回
  `HTTP/1.1 401 Unauthorized`，随后 push 挂住（45 秒超时杀掉）；同一刻
  `git ls-remote origin main` 匿名读正常返回 `afe5a8c` —— 读通写不通，卡在凭据。
  `~/.git-credentials` 里 github 那条仍是 `Dec 3 00:45` 写的 `x-access-token`（已失效），
  本机没有 `gh`。按规程未改 remote、未 force push、未动凭据文件。本地比远端多 24 条。
  **换掉这条凭据（有效 PAT 或 `gh auth login`）之后 `git push origin main` 一次推上去即可**，
  本地与远端没有分叉、无需 rebase；在那之前重试只会再撞 401。

- `1397862`（总管连败可见）2026-12-03 13:07：还是 **401**，和 11:37 那次一模一样。
  `GIT_CURL_VERBOSE=1` 显示 `GET .../info/refs?service=git-receive-pack` 回
  `HTTP/1.1 401 Unauthorized`，随后 push 挂到超时（20 秒与 40 秒两次都在 401 之后就没了声音）。
  `~/.git-credentials` 仍是 `Dec 3 00:45` 写入的 `x-access-token`，本机没有 `gh`，
  匿名 `git ls-remote` 正常读。按规程未改 remote、未 force push、未动凭据文件。
  **凭据没换之前不用再试**：401 是确定的，每次只会白等。本地比远端多 21 条。
  换 PAT 或 `gh auth login` 之后 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。

- `2809367`（网关故障切换写清楚）2026-12-03 11:37：又是 **401 Unauthorized**，不是链路问题。
  `GIT_CURL_VERBOSE=1` 显示 `GET .../info/refs?service=git-receive-pack` 直接回
  `HTTP/1.1 401 Unauthorized`（`www-authenticate: Basic realm="GitHub"`），
  同一刻 `git ls-remote` 匿名读正常返回 `5663910`。`~/.git-credentials` 里 github 那条是
  `x-access-token`（安装令牌，`Dec 3 00:45` 写入，已失效），本机无 `gh`。
  按规程未改 remote、未 force push、未动凭据文件，3 次重试后停止。本地比远端多 19 条。
  **下次先修凭据**（换一个有效 PAT 或装 `gh` 登录），否则重试只会再撞 401。

- `f7cb0bd`（换行符统一）与 `b4090bf`（README）2026-12-03 10:35：四种表现混在一起，都不是我们这边能改的。
  第一次 `git push` 无输出，`GIT_CURL_VERBOSE` 显示握手正常后直接 `HTTP/1.1 401 Unauthorized`——
  `~/.git-credentials` 里 github 那条是 `x-access-token`（安装令牌，已过期），本机无 `gh`、环境变量里也没有可用令牌；
  隔 10 秒重试两次，又变成 `Recv failure: Connection was reset`（schannel error 56）。fetch 是匿名读，所以一直正常。
  按规程未改 remote、未 force push、未动凭据文件，重试已满 3 次即停。
  凭据更新 + 网络恢复后 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。

- `7f45392`（空转自动停发）2026-12-03 09:30：3 次 `git push` 全失败——两次
  `Recv failure: Connection was reset`，第三次 `Failed to connect to github.com:443`（21 秒超时）；
  同一刻 `git ls-remote` 也连不上，说明整条链路断了，不是凭据问题（此前一次 push 走通过，
  远端已到 `5663910`）。未改 remote、未 force push。本地比远端多 13 条（含本轮之前合并的重复副本）。
  网络恢复后 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。
- `b607fa7`（工作流统计）2026-12-03 07:44：3 次 `git push` 各 100 秒无任何输出，超时杀掉；
  同一刻 `git ls-remote` 秒回 `3875424`（读没问题，是上传方向不通）。提交都在本地，含上一批。
  本地比远端多 8 条：`b607fa7`、`7079a77`、`26b00b3`、`1a1f39e`，以及上次合并时保留下来的
  `1dee220`、`bc70397`、`d5b5350`、`7520deb`（与远端同内容的第二份历史）。推上去之后
  GitHub 上会看到内容重复的两条线，这是「不合、不改写历史」的代价，功能不受影响。
- `1a1f39e`（历史裁剪）与 `7520deb`（合并远端）2026-12-03 05:56：`git push` 重试 8 次全部失败。
  `github.com:443` 时通时不通——`Recv failure: Connection was reset`、`Failed to connect`（21 秒超时）；
  能连上的那几次，push 在发对象阶段卡死（输出重定向到文件后 100 秒仍是空的，被超时杀掉），
  而同一时刻 `git ls-remote` 正常返回 `3875424`。凭据没问题，是链路对上传不通。
  下次网络稳时 `git push origin main` 一次推上去即可，本地已合并好、无需 rebase。

（`bc70397` 那条 401 已翻篇：凭据后来恢复，远端 `3875424` 已含这批内容。
  该提交与本地的 `1dee220` 内容逐字节一致，只是远端按 CRLF、本地按 LF 存的，
  整文件看起来全变了。用 `--ignore-cr-at-eol` 比对为空后按 merge 合上，没有 force push、没有改写历史。
  想根治换行符问题，得加 `.gitattributes`（`* text=auto eol=lf`）再统一 renormalize，
  那是一次动所有文件的大改，留到专门一轮做。）
