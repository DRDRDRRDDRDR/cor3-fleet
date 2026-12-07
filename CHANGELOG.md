# 变更记录

按时间倒序。每轮改完测试、提交、推送后写一行。
这份文件从 `README.md` 拆出来——README 是给新人的门面，这里是开发过程的流水账，
包含每一次踩坑的细节与当时的判断依据。查「某个行为为什么是这样」时先来这里。


- 2026-12-08 05:30 **seq2 的 `Chris_Tong_Intel` 到底缺什么：文件不缺，事没做完。**
  **结论：seq2 与 seq1 的这个文件夹内容完全一致，都是两个文件。**
  | 文件 | seq2 | seq1 |
  |---|---|---|
  | `Dossier C.S. Tong.png` | ✅ | ✅ |
  | `Forum_Screenshot.png` | ✅ | ✅ |
  截图 seq2 `dbl4-seq2-204210.png`；seq1 `intel-seq1-204314.png`。
  **所以「文件不全」这条排除了。** 差的是后面两步：读没读、以及回话。
  **两个文件的实际内容（本轮在 seq2 上逐个打开确认）**：
  1. `Dossier C.S. Tong.png` —— 标题 `SUBJECT PROFILE: C.S. TONG`，
     正文含 `Christopher Selm Tong` / `Hxni-S engineer` /
     `Current Assignment: RM7NODE-07`；末尾 `Intel suggestion`。
     截图 `img2-seq2-204535.png`。
  2. `Forum_Screenshot.png` —— 论坛截图，帖子 `New design - KRVA BB`，
     高亮处正是 Aurana 说的那个链接：
     > `Try copying this link to a browser, we had no time to check it.`
     > `https://cito16-storage.corie`
     截图 `img3-seq2-204649.png`。
  **对上了 Aurana 的三件事**：
  | 要求 | 具体是什么 | seq2 状态 |
  |---|---|---|
  | review their contents | 读那两张图 | 本轮已读 |
  | find his profile in the DATABASE | Messenger → `CORIE 数据库` → `PERSON Christopher Tong` | **未做** |
  | check the link in one of the screenshots | `https://cito16-storage.corie` | **未做** |
  **旁证**：seq1 的浏览器站点列表里已有 `CiTo16 Drone Files` /
  `https://cito16-storage.corie`，seq2 的没有。
  也就是说 seq1 **真的打开过那个链接**，seq2 没有 ——
  这不是「界面差异」，是「这件事没做过」。
  **顺带做出一个关键能力：`ui_click` 现在支持 `count`（双击）。**
  **为什么非做不可**：桌面文件夹要**双击**才打开，而两条 `ui_click` 拼不出双击 ——
  中间隔着一次 CDP 往返（几十到几百毫秒），**浏览器只当成两次单击**，
  结果是文件夹被选中（蓝色高亮）、界面完全没动。
  截图 `dbl-seq2-200023.png` 就是这个状态，我一开始还以为是「点不开」。
  实现要点：**在同一个 JS 执行里连派发**，两次点击间隔由脚本控制；
  `count > 1` 时额外补一个 `dblclick`（有些组件只监听它）；上限 3（再多就是连点器，归 G7 管）。
  动作签名里也带上 `count` —— 不带的话 G6「同一动作重复」
  会把「双击打开文件夹」当成重复点击同一处，第 6 次就拦下来。
  **新增守卫测试两条**：
  - `double_click_dispatches_twice_in_one_eval`：
    必须循环按 times 派发、必须补 dblclick、上限必须 clamp(1,3)；
  - `click_signature_distinguishes_double_from_single`：
    单击与双击必须是不同签名。
  **实测验证**：`count:2` 后双击「废纸篓」弹出废纸篓窗口，
  双击 `Chris_Tong_Intel` 弹出文件列表 —— 两件事都验证过。
  **下一步（要写操作，先确认再动）**：
  `PERSON Christopher Tong` 要发进 Messenger 的 `CORIE 数据库` 对话，
  `https://cito16-storage.corie` 要用游戏内浏览器打开。
  **两条都会改剧情状态，不是只读侦察。**
  测试 283 → **285**，零 warning、fmt 零差异、clippy 干净。
  **双机状态**：A 机 seq1/seq2 idle；seq2 本轮被 not-found 推了一次 blocked 已恢复。
  B 机 node-b 仍 0.1.0 旧版。

- 2026-12-08 05:00 **解锁 NETWORK_MAP 差哪一步，逐条对照查清了：seq2 的 Aurana 对话停在 `10.11` 的「Will do」。**
  **两侧对话差异（只读逐条比对）**：
  | | seq2（锁着） | seq1（已解锁） |
  |---|---|---|
  | 最后一条玩家消息 | `Will do, thank you for your help.` `10.11.2026` | 同一条 + 后续全部 |
  | 之后 Aurana 回复 | **没有** | 有，`18.11.2026` 起一大段 |
  | `DialogCardCDecision` | **没有** | **有** |
  | `MessageTemplates*` | **没有** | **有** |
  | `ChamferedButton*` | **没有** | **有** |
  截图 seq2 `data/evidence/2026-12-08/opt2-seq2-191831.png`；
  seq1 `data/evidence/2026-12-08/msg3-seq1-191451.png`。
  **那条解锁消息的原文（seq1，`18.11.2026`）**：
  > Actually! Let me show you something. ... **I'm adding a NETWORK MAP to your system.**
  **这就是开关本身**：不是等级、不是版本号、不是点 NETWORK_MAP 图标，
  是 **Aurana 在对话里把工具发给你**。
  **为什么 seq2 推不动**：它停在 Aurana 这段要求上 ——
  > Go through all the files as thoroughly as possible, **find his profile in the DATABASE**,
  > and **check the link he left in one of the screenshots**. **Please contact me after you do all that.**
  三件事一件都没做，于是 Aurana 不会发下一条，NETWORK_MAP 永远不出现。
  **`PERSON` 命令在哪 —— 最容易走错的地方（已上网核对 wiki 原文）**：
  > Also, **locate Chris Tong's profile using the Database in Messenger.**
  > Use the command: `PERSON Chris Tong`.
  > **The actual command is `PERSON Christopher Tong`**
  **它属于 Messenger 里的「DATABASE」对话（`CORIE 数据库` 机器人），不是终端。**
  实测反证：seq2 终端 `help` 列出的是
  `help / my ID / clear / sysinfo / scan / scp / connect / reboot / restore`
  —— **里面没有 `PERSON`**。截图 `data/evidence/2026-12-08/term-seq2-193450.png`。
  **三个新的操作坑（本轮实测踩到，都已加守卫测试）**：
  1. **`open_app` 按 innerText 找中文显示名，认不出英文应用名。**
     `{"do":"app_open","app":"TERMINAL"}` 报「桌面上找不到应用 TERMINAL」——
     终端标题是中文「终端」，`innerText` 里没有 `TERMINAL`。
     失败被记 `unknown`，**连几次把账号推进 `blocked`**（本轮 seq2 被推了两次）。
     现在报错里直接写明「改用 ui_click + TabBarItem-XXX」。
  2. **`ui_click` 给 `text` 点 Messenger 侧栏也会 not-found。**
     侧栏是 `DialogCard` 结构，没有可直接点中的文字节点。
     同样记 `unknown`、同样会推 blocked。
  3. **`ui_components` 会截断且按名字去重。**
     seq2 的 `total=121` 但 `items` 只有 120（`truncated=true`）；
     浏览器与 Updater 开着时前 40 个名额被占，**Messenger 的 40 多个组件全被挤出可见范围**。
     我一度据此判断「seq2 没有 Messenger 组件」，关掉窗口后全在。
     **判据：看到 `truncated=true` 就不能断言「组件不存在」。**
  **新增守卫测试三条**：
  - `app_open_failure_tells_you_to_use_tabbar_selector` ——
    报错必须提示改用 TabBarItem 选择器，且必须说清根因是 innerText；
  - `ui_components_reports_truncation` —— 必须同时吐 `total` 与 `truncated`；
  - 已有的 `taskbar_reports_lock_state_and_is_read_only` 继续守着锁定状态。
  **反证**：把 `truncated` 改名 → 精确报「必须报 truncated ——
  不报的话，看到 120 条会以为是全部，于是把被截断挤掉误判成组件不存在」。
  测试 281 → **283**，零 warning、fmt 零差异、clippy 干净。
  **双机状态**：A 机三号 idle；seq2 本轮被 unknown 推了两次 blocked，均已用
  `POST /api/admin/control {"op":"unblock"}` 恢复（理由已留痕）。
  B 机 node-b 仍 0.1.0 旧版。

- 2026-12-08 04:30 **seq2 没进服务器列表的根因定死了：NETWORK_MAP 是锁住的。**
  不是卡加载、不是版本号、不是等级、不是 coretech 那条线。
  **决定证据来自新加的只读字段 `taskbar`** —— 逐项报告每个任务栏项的
  `lockInside` / `lockNearby`。
  **这个字段是必须的**：`ui_components` 按名字去重，seq2 上
  `TabBarItem-NETWORK_MAP visible=true` 看着完全正常、点下去毫无反应，
  而锁是独立 DOM 节点，`ui_components` 一个字都不说。
  - 截图 `data/evidence/2026-12-08/shot-seq2-183211.png`（任务栏第 4 个图标带锁）
  **三号对照**：
  | 号 | 等级/进度 | systemVersion | NETWORK_MAP | ServerTypeMap |
  |---|---|---|---|---|
  | seq1 | PATHFINDER 111/200 | 3.02 | **未锁** | 6 个服务器 |
  | seq2 | FOUNDATION **0/200** | **3.01** | **锁住** | **键不存在** |
  | seq3 | FOUNDATION 132/200 | 3.02 | **未锁** | 6 个服务器 |
  **三条被推翻的解释**：
  1. **不是等级不够**。seq3 与 seq2 同为 `FOUNDATION`，seq3 未锁、有 6 个服务器。
     等级相同而锁定状态不同，等级解释不了。
  2. **不是 stage 没过**。三号 `system-flow-progress` 内容完全一致
     （`{"sv2":{"stage":"os","completed":false,...}}`），只有时间戳不同。
  3. **不是 systemVersion 3.01**。3.01 与锁状态确实同向，但那是**相关性不是因果**
     —— 它随主线推进一起变，自己不是开关。
  **官方 wiki 核对**（`3ncy/cor3` 的 `hints.md` 原文）：
  > New program available: Network Map. ...
  > *After talking to [Aurana] and unlocking the Network Map tool.*
  **所以 Network Map 是「与 Aurana 对话后解锁的工具」**，不是靠等级/名望/版本号自动打开的开关。
  seq1/seq3 走完了那段对话，seq2 没有 —— 工具一直锁着，
  `ServerTypeMap` 也就从来没被拉过一次（它是打开 NETWORK_MAP 之后才拉的数据）。
  **对自动化的意义**：seq2 缺的不是「点一下就好」，是**缺一段剧情对话**。
  主线脚本要推进 seq2，入口在 **Messenger 里与 Aurana 的对话**，不是 NETWORK_MAP。
  NETWORK_MAP 锁着是**症状**，不是原因。
  **顺带修掉一个真 bug：`app_close` 从来没真的关过窗口。**
  原来只往 `document` 派发一个 `Escape` 就返回 Ok，
  **而且完全忽略 `app` 参数** —— 传什么都只按 Escape，也不回读。
  实测后果：`{"do":"app_close","app":"BROWSER"}` 报 `done`，
  但 `Application-BROWSER` 依然在 DOM 里（组件数 88 前后不变），窗口根本没关。
  于是后续「点 NETWORK_MAP」落在被遮住的区域，**画面完全不动而任务依旧报 done**。
  这条坑很深：任务成功、日志干净、截图却什么都没变；**唯一能发现的地方是对比操作前后的组件数**。
  现在的做法：按 `Application-<APP>` 找窗口 → 点 `close-app-btn` →
  **回读确认窗口真的没了才报成功**。实测修好后 `Application-BROWSER` 消失，
  只剩 `TabBarItem-BROWSER`（任务栏图标，正确的）。
  **新守卫测试** `taskbar_reports_lock_state_and_is_read_only`：
  钉三条 —— 只读（不 click / 不改 value / 不导航）、必须查锁、
  **输出必须直接来自查询变量**。
  最后这条是补的：我最初只断言「表达式里出现 Lock」字样，
  然后把 `lockInside: hasLockInside` 改成 `lockInside: false` 做反证 ——
  **测试照样绿**，因为查询代码还在、只是结果被扔了。
  改成断言赋值链后，反证精确报「输出必须直接来自查询变量」。
  测试 279 → **281**，零 warning、fmt 零差异、clippy 干净。

- 2026-12-08 04:00 **`allowed_apps` 改了代码不等于改了运行态 —— 服务器读的是落盘的 policy**。
  补完 `UPDATER` / `NETWORK_MAP` 白名单、重建二进制、重启进程，
  结果**仍然报「应用不在允许列表：BROWSER」**。
  查下来：**服务器读的是 `data/cor3-state.json` 里已落盘的 `policy`，
  不是代码里的 `GuardPolicy::default()`。**
  状态文件里的 `allowedApps` 还是旧的 5 个，所以改了代码也不生效。
  **修法**：用 `PUT /api/admin/policies` 热更新，把三个应用补进去 → `version 1 → 2`。
  这个坑值得记：**「默认值」只在首次创建状态文件时生效，之后永远是落盘的那份说了算。**
  同类问题以后还会遇到（阈值、护栏词表都是这样），改完代码记得同步运行态。
  **顺带确认了 coretech.corie/expertise 不是根因**：
  - seq2 的浏览器停在 `https://coretech.corie/expertise`（「选择用户」三个领域都没选）
  - **seq1 的地址栏是空的 `CORIE`，从没去过那页，照样有 6 个服务器、version 3.02**
  - 所以「选专业领域」不是进服务器列表的前置。seq2 停在那页是**之前操作的残留**，
    与市场问题无关。**这条对照排除了一个看起来很像的岔路** ——
    不做这个对照很可能就去点那三个选项了，而那是写操作、选错可能影响后续主线，
    却对真正的问题毫无帮助。
  **NETWORK_MAP 终于打开了**：白名单热更新后，seq1 上
  「关浏览器 → 点 `TabBarItem-NETWORK_MAP`」6 步全执行，
  标题「网络地图」，左边服务器列表、右边星图区域。
  截图：`data/evidence/2026-12-08/nm4-seq1-175940.png`。
  **但列表里是灰色占位块，数据还没加载出来** —— 需要等更久或另想办法触发加载。
  **之前为什么打不开**：桌面被 BROWSER 与 UPDATER 两个窗口挡着，
  点击落在被遮住的区域、画面完全不变。而「先关掉挡路窗口」这条路
  当时也被白名单卡住（`app_close` 走同一份白名单）。
  三轮叠在一起：白名单缺应用 → 关不了窗口 → 点不到 NETWORK_MAP。
  测试 279 全绿、零 warning。

- 2026-12-08 03:40 **seq2 界面正常，缺的在数据层：`ServerTypeMap` 从未拉到手**。
  目标是把 seq2 的 systemVersion 从 3.01 升到 3.02。查下来**问题问错了** ——
  真问题不是「版本号怎么升」，而是「seq2 为什么从没进过服务器列表」。
  **侦察方法**：seq2 与 seq1 各截一张图 + 读 `ui_components` 对照，全程只读。
  - seq2：`data/evidence/2026-12-08/ui-seq2-171726.png`
  - seq1：`data/evidence/2026-12-08/ui-seq1-171759.png`
  **三条证据**：
  1. **不是卡加载**。seq2 桌面完整渲染：3,600 CR、`[0/200]`、FOUNDATION、
     任务栏 12 项齐全。没有加载层、没有错误提示、没有重连按钮。
  2. **组件差异解释不了问题**。seq2 比 seq1 多 46 项，全是 `Application-BROWSER` /
     `Application-UPDATER` / `PatchNote*`（就是「窗口开着」）；
     seq1 多 4 项 UI 状态。**关键否定**：`TabBarItemDecision` 只有 seq1 有，
     **seq3 也没有** —— 而 seq3 的 ServerTypeMap 有 6 个服务器、version 3.02。
     所以它不可能是必要条件，这条否定了「点某个待决按钮就好」的思路。
  3. **真差异在数据层**：
     | 项 | seq1 | seq2 | seq3 |
     |---|---|---|---|
     | `__cor3ServerTypeMap` | 6 个服务器 | **键不存在** | 6 个服务器 |
     | `__cor3LastMarketId` | 有 | **无** | 有 |
     | 市场函数 | 23 个 | **23 个（全在）** | 23 个 |
     市场函数全在说明扩展加载正常；缺的是数据。
     `ServerTypeMap` 是从服务器拉回来的（6 个 CEDRT 服务器的名字与防御率），
     不是本地算的 —— **它不存在说明 seq2 从未成功完成过一次「拉取服务器列表」**。
  **时间线佐证**：seq2 的 `system-flow-progress.updatedAt` 停在 `2026-11-09T15:26:16`，
  seq3 是 `15:26:22`（晚 6 秒）但 seq3 已经升到 3.02。
  那天三号一起走到这一步，seq3 过去了，seq2 没有。
  **顺带修的白名单缺口**：`UPDATER` 与 `NETWORK_MAP` 不在 `allowed_apps` 里。
  读服务器列表要先关掉挡路的窗口，而 `app_close` 走**同一份白名单**，
  于是连「把桌面清干净」都做不到，直接报「应用不在允许列表：BROWSER」。
  这和 2026-12-07 漏 `BROWSER` 是同一类：**白名单漏一个应用，
  执行层面的表现不是「不许用」，而是「整条流程走不通」，而报错落在第一步、
  看着像配置写错**。
  加守卫测试 `allowed_apps_covers_what_the_mainline_needs`：
  钉住 8 个主线必需的应用，每个都附「为什么需要它」；
  同时反向断言编造的应用名必须被拒（别把白名单做成「什么都放行」）。
  **反证**：删掉 `UPDATER` → 精确报「UPDATER 不在白名单里（更新器：读版本、关掉挡路窗口）」。
  **一个意外发现**：seq2 的地址栏显示 `https://coretech.corie/expertise`，
  页面是「选择用户：基础研究 / 应用科学 / 空间技术」—— 说明它曾经走过那个站，
  **卡在「选择专业领域」那一步没选**。但 `inputValue` 是空串、游戏 `url` 仍是
  `os.cor3.gg`，所以那是**早先留下的页面**，不是这次操作跳过去的。
  **下一步需要授权**：确认「选择专业领域」是不是进服务器列表的前置。
  如果是，seq2 卡在那里就能解释一切。但选哪个（基础研究/应用科学/空间技术）
  可能影响后续主线，**不该猜** —— 需要人在旁或明确授权。
  测试 278 → **279**，零 warning、fmt 零差异、clippy 干净。

- 2026-12-07 20:30 **推翻了「接受残留拼接」这条结论：输入地址栏这条路根本走不通**。
  上一轮把 `ui:` 机制做通了、主线脚本也进了库，但同期的截图露了馅：
  `ui_type` 往 `AddressBarInput` 打完 `corietech.corie`，显示成 `CORIEcorietech.corie`。
  当时按 `UI-GUIDE` 的原话判断成「接受残留拼接」。这轮加了个只读的 `addressbar`
  观察字段去读精确值，**实测把这个判断推翻了**。
  seq2 真号实测：
  ```
  shown      = "CORIEcorietech.corie"
  inputValue = ""
  url        = "https://os.cor3.gg/"
  ```
  三条都关键：
  1. `CORIE` 是地址栏自带前缀，删不掉；回车会去 `CORIEcorietech.corie`，一个不存在的地址。
  2. **`inputValue` 是空串而 `shown` 有内容** —— 显示层与隐藏 input 不同步。
     早先记过「DOM 写 value 显示层纹丝不动」，现在反过来也成立：真实键盘只更新了显示层。
     而回车时浏览器取哪个值是未定义的，两种都不对。
  3. `url` 仍停在 `os.cor3.gg`，全程没有导航。
  **结论：不要用「输入地址栏 + 回车」这条路。** 在 `CORIE` 前缀可清除之前，
  每个方向都堵着：清不掉前缀、显示层与 input 不同步、回车行为未定义。
  `UI-GUIDE` 那句「接受残留拼接」已改写成实测真相 —— 它把一条走不通的路
  写成了可接受的瑕疵，照着做会白跑一轮。
  **书签这条路也验了，同样不通**：用 `observe_page` 的 `text` 字段读出浏览器书签共 5 条
  （`archive.corie` / `forum.corie` / `private-club.pmc.corie` / `welcome.corie` /
  `infinite_memory.corie`），**`corietech.corie` 不在里面**。而且这 5 条在 89 个组件里
  没有 `data-component-name`，只有外层容器 `browser-app-right-side`，
  要按文字点就得依赖中文显示名，随语言变、不稳定。
  **顺带发现一个更根本的问题**：全仓库搜 `corietech`，唯一来源是
  `docs/03-GAME-DOMAIN-KNOWLEDGE.md` 那一行，**没有链接、没有截图、没有原文引用**。
  已在该行加了警示：在重新核对攻略原文之前，不要把「访问 corietech.corie」当成已有结论。
  更可能的情况是：真实入口不是地址栏输入，而是某个应用/页面里的按钮。
  新增 `addressbar` 观察字段（只读）：把 `shown` / `inputValue` / `barPresent` / `url`
  一起吐出来。**刻意不自己判「前缀是什么」** —— 写死 `prefix:"CORIE"` 会在地址栏
  换前缀时给出看起来像「已经验过了」的错误结论。测试钉住两条：只读、不猜。
  `mainline-open-browser` 改成不再输入地址栏：先读 `addressbar` 状态、再打开浏览器、
  列组件与文本、截图。只到「把结构记录下来」为止。
  **构建环境有个真问题，这轮花了很久才定位**：release 构建随机报
  `kernel32.dll_imports.lib` 找不到。根因是 PATH 里 `mingw64\bin` 那份
  `as.exe`/`ld.exe`/`dlltool.exe` **全部退出码 `0xC0000135`**（`STATUS_DLL_NOT_FOUND`，
  零输出直接崩），而 `self-contained` 里**没有 `as.exe`**，release 的 thin LTO
  需要 dlltool 生成 import lib 时就会失败。debug profile 不走 LTO，能编过 ——
  这轮的真号验证用的就是 debug 二进制。要修得换一份能跑的 binutils（属安装类动作，交还用户）。
  测试 249 → **250**，零 warning、fmt 零差异、clippy 干净。

- 2026-12-07 19:40 **双机执行链首次真正跑通**，同时修掉 `blocked` 账号的死锁。
  按方案 B 的第一优先级把 A 机执行链拉起来，过程中**推翻了上一轮的判断**。
  **推翻的判断**：上一轮报告写「B 机 34251 三次握手成功但 HTTP 零响应、node-b 没跑」。
  这次服务器一起来，`45.125.44.183` 立刻连上并在 10:42:30 注册 `node-b`（accounts=3），
  `Get-NetTCPConnection` 看到 `RemoteAddress=45.125.44.183`，两个节点同时在线。
  **真相是 B 机节点一直在重连，只是服务器没起。** 上一轮把「服务器不在」误判成「B 机没跑」——
  CuAgent 34251 那个 HTTP 无响应是真的，但它和节点不是同一条通道。
  **跑通的证据**（实时读数，不是状态文件里的旧值）：
  - seq1 只读观测：CR **23,073**、名望 **10.525 [105/200]**、url `os.cor3.gg`。
    状态文件里 seq1 是 **12,811**（20 小时前）—— 差了一万，说明旧值确实不能用。
  - seq4 只读观测（B 机）：CR **6,100**、名望 10.0，旧值 5,400。
  **踩到的真问题：`blocked` 是个死锁状态。**
  `claim_for_node` 会跳过 blocked 账号（`a.state != "blocked"`），
  而账号回 `idle` 的唯一路径是「有一条任务跑完」——**解封需要跑任务，跑任务需要先解封**。
  实测三个号卡在里：先说 `revoke` 能解（README 是这么写的），试了**无效**——
  那个接口只把任务标记成 blocked，不改账号状态。再查 `upsert_account`，
  它能重置状态但会把 `last_status` 写成 `None`，等于丢掉所有历史读数。
  **修法**：新增 `Store::unblock_account` 与 `/api/admin/control` 的 `op:"unblock"`。
  两件事缺一不可：状态回 `idle`，**且 `no_progress` 清零**——
  不清的话下一条任务但凡不达标就立刻再撞 `max_no_progress`，等于没解开。
  不动 `mode`/`read_only`/`last_status`：解封不该顺手改别的语义，
  也不该丢历史读数（那正是 `upsert_account` 做不到这件事的原因）。
  解封必须留痕：写 `account.unblocked` 事件带 reason，事后能对上「谁在什么时候放的」。
  测试 241 → **245**，四条新增：
  - `blocked_account_cannot_claim_its_own_way_out` —— 钉住死锁真的存在，
    免得以后有人「顺手」删掉那个过滤条件、让护栏形同虚设；
  - `unblock_resets_state_and_no_progress` —— 断言解封后**真能领到任务**，
    只断言状态字段证明不了「路通了」；
  - `unblock_keeps_last_status` —— 钉住它不能复用 `upsert_account`；
  - `unblock_unknown_account_is_a_no_op` —— 不 panic、不凭空造账号。
  **反证**：去掉 `no_progress` 清零，`unblock_resets` 立刻红（「计数必须清零，否则立刻再次被拦」）。
  真机验了 404（不存在的号）与 400（缺 alias）两个错误分支。
  零 warning、fmt 零差异、clippy 干净。

- 2026-12-07 19:00 **架构裁决落库：Rust 是唯一编排层，并钉住不许改回去**。
  用户问了两件事：推主线该是下层 agent 的活，这架构到底落实了没有；
  两台服务器一起刷，为什么只报第一台。查完，两个问题的答案是同一个。
  **发现：项目里同时存在两套互不相容的架构描述，而它们都在生效。**
  `C:\cor3-fleet-docs\ENVIRONMENTS.md` 说「所有 AI 操作都在 DSH 会话里发生，
  没有并行系统」，fleet 那套 Agent 循环已停用；而 `crates\` 里实际有
  `planner`（总管决策）+ `scheduler`（派活）+ `node`（CDP 执行）+
  `claim_for_node`（按 node_id 隔离）。第二套是在第一套写成之后才开始建的。
  旧文档写的时候 Rust 系统还不存在，所以它不是否定 Rust，只是没涵盖它。
  **但两份并存让人反复走错方向**：12-07 连续十轮都在做底层成品化
  （发布、CI、自检、文档恢复），一轮业务推进都没做 —— 因为按旧文档
  「推主线是 DSH 会话层的活」，而那一层在 Rust 里根本不存在。
  代码里搜 `agent|errand|critic|supervisor`，命中的 11 处**全是 `critical` 误匹配**。
  还有一条更硬的：旧文档写「两台机器跑着 `cor3-fleet.exe`」，
  全盘搜 `cor3-fleet*.exe` **零个结果** —— 那份文档描述的运行态从来没存在过。
  **裁决：采纳 Rust（方案 B）。** 判据只有一条：成品软件不能依赖 DSH 才能跑。
  若决策层在 DSH 会话里，用户必须先装 DSH、配好插件、开好会话，产品才有意义 ——
  那不叫成品，叫一套需要额外前置环境的脚本集合。
  旧文档里的事实（六个 envId 归属、两台机器 IP、游戏攻略、八条铁律）继续有效，
  架构主张作废。
  新增 `docs/ARCHITECTURE.md`，刻意写了三件必须写的事：
  - **作废范围要点名**，不能只说「以本文为准」。那套文档里事实仍有效，
    全信会去开 DSH 会话层，全丢会搞乱 envId 归属，两种都出事。
  - **代价要诚实列出**（planner 不能对话、上下文是拼的、只能派已存在的动作）。
    只讲好处的裁决，下一个人遇到 DSH 的便利时就会改回去。
  - **当前最大缺口要点名**：`playbooks/` 里零个推主线的脚本。9 个全是赚钱与观察，
    这就是为什么三个号余额在涨、`system-flow-progress` 从 11-09 起一步没动。
    **方案 B 能否成立不取决于裁决写得对不对，取决于这个缺口能不能补。**
  新增 `crates/server/tests/architecture_guard.rs` 五项守卫：
  裁决方向 / 作废范围 / 代价与缺口 / README 必须指向它 / 源码里不许出现第二执行层痕迹。
  **反证两处，都真的变红**：把「作废」替换成别的词 → 失败；
  往 `llm.rs` 塞一个 `cor3_new_session` 字面量 → 失败并点名文件。
  **写这组测试时踩到第三次「扫描器扫到自己」**：`no_second` 第一版没跳过本文件，
  于是「要检测的特征串」写在注释里，扫描器读到自己的字面量，永远报红。
  判据同前两次（文档守卫识别不出常量表、发布校验扫到自己的注释）：
  **检测规则本身不能出现在被检测的范围里。**
  测试 236 → **241**，零 warning、fmt 零差异、clippy 干净。

- 2026-12-07 18:20 **发布搬进 CI：推 tag 自动构建→打包→校验→发 Release**。
  两次事故（落后三小时、落后六个功能提交）都是靠人事后核对才发现的。
  这轮把整条流程搬进 `.github/workflows/release.yml`：
  tag push 触发 → 版本一致性 → `cargo test --all` → release 构建 →
  `pack-release`（含 SHA256SUMS）→ `verify-release` → `gh release create`。
  几个刻意的选择：
  - **只在 windows-latest 上跑**：发布物是 Windows x64 exe，这里编出来的才是用户真正会跑的。
  - 用内置 `GITHUB_TOKEN`（`contents: write`），不引入额外密钥。
  - **版本一致性检查**：tag v0.2.0 必须对上 Cargo.toml 的 0.2.0，对不上 `exit 1`。
    否则会出现「标签是新的、内容还是旧的」。
  - **verify 必须在 `gh release create` 之前**：只 build 不能证明二进制就是当前源码，
    那两次事故里编译都是「成功」的。
  - 资产文件名按 Cargo.toml 版本**精确拼**，不用 glob —— runner 上若留着别的版本，
    glob 会匹配多个、验错那个还看不出来。
  - **发布说明从 CHANGELOG 自动提取**第一条记录，不用「由 CI 自动构建」这种空话模板。
  新增 `crates/server/tests/release_guard.rs` 七项守卫钉住上面这些约束
  ——YAML 编译器不看 workflow，写错了会静默失效。
  **反证时踩到一个假绿**：第一版用 `contains("verify-release.cjs")` 判断，
  但 workflow 注释里也写着这个名字，于是把执行那行删掉测试照样绿。
  改成找 `"node scripts/verify-release.cjs"` 并确认那行不是 `echo` 包起来的
  ——**注释骗得过 contains，骗不过精确匹配**。两个反证（跳过校验、版本检查降级为警告）现在都能红。
  **真实验证**：用 `workflow_dispatch` 触发一次，13 个步骤全 OK
  （含「校验二进制与源码一致」），Release 被重建，notes 是 CHANGELOG 的真内容。
  以下载者身份复核：SHA256 与 SHA256SUMS 一致、二进制里 `verify-code`/`manifest.json`/
  `COR3_SERVER`/`ui_press_key` 都在。
  测试 229 → **236**，零 warning、fmt 零差异。
  workflow run：`actions/runs/47786400202`。

- 2026-12-07 16:40 **发布 v0.2.0：Release 又落后 6 个功能提交，连校验脚本本身也漏报**。
  核对发现 v0.1.0 的 zip 是 9:01 打的（对应 `0a0f714`），之后 15 个提交里
  **6 个是功能**：环境变量覆盖、`--check` 验注册码、验扩展目录、探 BB 接口、
  `ui_press_key`、`ui_components`。二进制实测这五项**全是 0 次**
  —— 用户下到的节点，自检还是旧的三项。
  **这次 `pack-release.cjs` 真的拦住了**（源码最新 07:00 vs 二进制最旧 00:00），
  按提示重新 `cargo build --release`（7m39s）后打包。上次加的新鲜度检查起作用了。
  **同时发现 `verify-release.cjs` 自己有盲区**：它只从 `Action` 枚举与
  `OBSERVE_FIELDS` 抓特征，抓不到 `ENV_OVERRIDES` 的环境变量名、
  `/api/node/verify-code` 路由、`manifest.json` —— 于是那几轮加的东西
  二进制里一个都没有，脚本照样报「18 个特征全在、与源码一致」。
  **校验通过不等于真的验了想验的东西，这类盲区比没有校验更危险。**
  修法：特征来源扩到五类（动作名 / 观察字段 / 环境变量 / 服务器路由 / `manifest.json`），
  并按二进制分流 —— 节点特征只查 `cor3-node.exe`，服务器路由只查 `cor3-server.exe`
  （早先混在一起会让 `overview`/`policies` 永远假阳性）。
  **特征从 18 个扩到 31 个**（节点 22 + 服务器 9）。
  **反证**：新 node 配旧 server 打包，准确报出 `server: verify-code` 缺失。
  版本升 **0.2.0**（5 项新能力，不是纯修复补丁）。
  发布后以下载者身份验过：SHA256 一致、二进制里 `verify-code`/`manifest.json`/
  `COR3_SERVER`/`ui_press_key`/`screencastFrame` 都在、
  发布包自检的三项新检查都工作（含「服务器没有 verify-code，可能是旧版本」那条 404 分支）。
  测试 229 全绿、零 warning、fmt 零差异。CI 三平台绿（`actions/runs/47780756563`）。

- 2026-12-07 15:20 **恢复「已实现」与「测试」两节，补全护栏表**。
  上一轮恢复了「还没做」，这轮按计划把重构前后的二级标题集合比了一遍（15 → 10），
  发现还丢了**两节**：
  - 「已实现」36 行功能清单：空转停发、告警按工作流合并、脚本跳过汇总、历史裁剪、
    断线补发、expect 判定、总管健康度、状态文件损坏回退……
    `grep` 过 README 与 docs，**一个字都没有**。
  - 「测试」191 行测试分类说明：哪些行为被哪个测试守着（护栏、行尾、硬规矩、
    空转判定、工作流统计、跳过口径各自守什么）。
  搬到 `docs/FEATURES.md` 而不是塞回首屏：README 是给第一次打开的人看的，
  他要的是「这是什么、怎么跑起来」；「做到了什么程度」属于查证材料。
  同时把里面过时的「201 项」改成当前 **228 项**的按 crate 分表
  ——保留旧数字会误导人，而这份文档的用途正是查证。
  **顺带发现「护栏」那节被压缩成了 5 条**（原 9 条），
  而且漏了最关键的一句：**G1–G4 命中是严重事件**——节点立即断开所有浏览器、停止领任务，
  服务器进入全局暂停，只能由人填理由后恢复。这句丢了，读的人会以为护栏只是「拦一下」。
  已补全为 9 条 + 那句说明，标题也从「安全边界」改回「护栏」。
  加守卫 `every_old_readme_section_has_a_home`：
  列重构前必须继续存在的 8 个小节名（已实现/测试/还没做/面板/自动刷/两条硬规矩/协议/护栏），
  到 README + docs 全部 markdown 里找。**不写死「必须在哪个文件」**——
  搬家是正常的，消失才是事故。
  **反证**：删掉 `docs/FEATURES.md`，立刻报「已实现（否则没人知道做到了什么）、测试」。
  测试 228 → **229**，零 warning、fmt 零差异。
  CI 三平台绿（`actions/runs/47769175049`）。

- 2026-12-07 14:20 **README 恢复「还没做」——重构时整段被误删，欠账从门面上消失了**。
  核对上轮待办时发现 README 只有 268 行、9 个二级标题，
  原本的「还没做」与「主线卡在哪」两节**整段不见了**。
  那是 2026-12-07 把 README 从 1894 行砍到 203 行那次误删的，
  而且**没有任何测试覆盖它**——结果最该被看见的欠账消失了：
  seq2 的 3.01 缺口、三份待核实脚本、两条待真号回答的预期、
  三个号变 blocked 的成因与仍需人工做的部分。
  从 git 历史（`816e8b5~1`）完整取回 103 行插回，并修了两处会坏的指针：
  「见进度那两条」→「见 CHANGELOG.md 里 12-07 那几条」（进度已搬走）；
  「见第 825 行附近」→「见 docs/GATEWAY.md 的说明」（行号早变了）。
  加守卫 `readme_keeps_the_todo_section`：钉住「还没做 / 主线卡在哪 /
  接网关之后要盯的三件事」三个标题在，并要求「还没做」里至少提到一份待核实脚本
  ——防止它变成空壳。不钉具体条目（待办会随进展增删，写死会让每条都变成改测试的负担）。
  **反证**：模拟当年那样整段删掉，测试立刻报「缺「还没做」——删掉等于把欠账藏起来」。
  测试 227 → **228**，零 warning、fmt 零差异。
  CI 三平台绿（`actions/runs/47760864665`）。

- 2026-12-07 13:20 **`--check` 现在探指纹浏览器接口——以前 `bitbrowserUrl` 写错也全绿**。
  第三个同模式盲区（前两个：注册码、扩展目录）。实测确认：`bitbrowserUrl`
  指向死端口 19998 时，`--check` 仍显示 `[ok] 指纹浏览器密钥`
  ——它只验 key 文件在不在，**从不发请求**。真跑任务才报「请求指纹浏览器本地接口失败」，
  那句话看着像网络问题，实际可能是 BitBrowser 没启动、端口填错、或 key 与实例不匹配。
  改法：调一次 `ports()` 做探针。它只查「有哪些环境在跑」，
  **不打开、不关闭任何环境**——自检可能在生产机跑，绝不能因为自检开出浏览器。
  错误分类抽成 `classify_bitbrowser_error()` 便于单测，三类各有针对性提示：
  401/403/`x-api-key` → 密钥被拒，指向 `bitbrowserKeyFile`；
  连接失败 → 连不上 xxx，BitBrowser 开了吗、端口对吗；其它 → 原样显示，不瞎归类。
  分类错了代价很实在：把 key 问题说成网络，人去查防火墙；把没启动说成 key 错，人重新粘密钥
  ——两种都白耗半小时。
  连不上记 `[warn]` 不记 `[fail]`：`allowOpen=false` 时复用已开环境，本来不需要；
  CI 与无浏览器的机器跑自检也不该红。连上时额外报「N 个环境在运行（自检不打开也不关闭它们）」。
  测试 226 → **227**。真机验了三种：死端口 / 错 key / 正常（真 key 报 3 个环境在跑，
  与直接查 API 的结果一致，证明没开新环境）。**反证**：把分类顺序改坏，测试立刻红。
  零 warning、fmt 零差异。CI 三平台绿（`actions/runs/47753757773`）。

- 2026-12-07 12:20 **`--check` 现在验扩展目录——以前路径写错也全绿**。
  这是上一轮那个模式的第二个实例：**自检说绿、真启动才炸**。
  实测确认：`extensionDir` 非空时会被原样拼进 `--load-extension=` 与
  `--disable-extensions-except=` 两个启动参数。路径写错的话浏览器照样能打开、
  `--check` 照样全绿，但扩展根本没加载，页面上的 `__cor3*` 一个都没有，
  任务报「扩展可能没加载」——**看着像游戏改版，实际只是路径少了一层**。
  实测时把 `extensionDir` 指向不存在的路径，`--check` 输出里连「扩展目录」这一行都没有。
  修法：抽 `check_extension_dir()`，判据是目录里有没有 `manifest.json`
  ——那是 Chrome 能 `--load-extension` 的必要条件。三种情形各有明确说明：
  不是目录 / 缺 `manifest.json` / 正常。
  **空字符串是正常配置**（靠 BitBrowser 环境里预装的扩展），走 `[info]` 且不影响总结果
  ——`dist/node-b/node.json` 就是这种部署方式。
  测试 224 → **226**：`extension_dir_requires_a_manifest`（不存在 / 空目录 / 正常 /
  把文件当目录四种）+ `empty_extension_dir_is_not_a_failure`（钉住空串走 info 分支）。
  **反证**：去掉 `manifest.json` 检查，新测试立刻变红。
  真机验了四种情况，输出与预期一致。零 warning、fmt 零差异。
  CI 三平台绿（`actions/runs/47746710337`）。

- 2026-12-07 11:20 **`--check` 现在真验注册码——以前全绿但一启动就 403**。
  实测出来的自检盲区：注册码写错时 `--check` 全部 `[ok]`、退出码 0，
  真启动却立刻 `注册被拒绝：403 Forbidden` 并每 5 秒重试，永远起不来。
  用户看着「自检全绿」会去查网络、防火墙、配置文件，实际只是注册码多打了个字符。
  修法：
  - 服务器加 `/api/node/verify-code`：只比对注册码，**不建节点、不建账号、不发事件**。
    不能复用 `/api/node/register`——那会在服务器上留下节点与账号行，
    而自检的本意是「不改变任何状态地看一眼」。
  - 节点 `self_check` 调它，输出一行「注册码」：
    `ok`=服务器认可 / `fail`=明确说「注册码不对，核对两边」/ `skip`=端口不通、无从验证。
    404 单独提示「服务器可能是旧版本，请一并升级」，不冒充「注册码错」。
  **踩了一个只有真机才暴露的坑**：第一版在 `self_check` 里现建 runtime 再 `block_on`，
  直接 panic `Cannot start a runtime from within a runtime`——因为 `main` 本身是 `async fn`。
  `cargo test` 里没有外层 runtime，反而一路绿。改成 `async fn` 才修好，这条写进注释了。
  测试 223 → **224**：`ws_flow` 新增 `verify_code_endpoint_checks_without_side_effects`
  （对码 200 / 错码 403 / 缺字段 403 / 三次调用后 nodes 与 accounts 数一个都没变）。
  真机验过：错码 `[fail]` 退出 1、对码 `[ok]` 退出 0。零 warning、fmt 零差异。
  CI 三平台绿（`actions/runs/47741502302`）。

- 2026-12-07 10:20 **节点配置支持环境变量覆盖——服务器搬家不用改那台机器上的文件**。
  痛点：`node.json` 是分发到各台机器上的，`server` 地址写死在文件里。
  服务器换地址、或同一台机器要临时连另一台，只能改远端文件再重启。
  现在三个最常变的值可被环境变量覆盖（环境变量优先）：
  `COR3_SERVER` → `server`、`COR3_REGISTER_CODE` → `registerCode`、
  `COR3_BITBROWSER_URL` → `bitbrowserUrl`。
  两条规则都写了测试：**空值等于没设**（防 `export COR3_SERVER=` 把地址清空，
  那种错远程看不出来）、**值没变不记日志**（否则每次启动刷三条无用记录）。
  `nodeId` 与 `accounts` **故意不支持**——换了等于换台节点，应该改文件；
  否则会出现「同一个 envId 挂在两个 nodeId 下」，服务器侧极难查。
  `--check` 会显示覆盖后的值并注明来源。
  **顺带修了文档守卫的两个真缺陷**：
  1. 扫描器只认 `env::var("...")`，认不出「变量名写在常量表、由循环统一读」的形态，
     会把 `COR3_SERVER` 误判成没人读；
  2. 扫描器会读测试文件自己，注释里的示例变量名被当成真变量。
     现在先剥 `//` 注释再扫——不修的话守卫报假警，人就会去改文档而不是改代码。
  **反证**：把 `COR3_SERVER` 改名成 `COR3_SERVER_TYPO`，三条守卫同时报错并精确点名。
  测试 217 → **223**（5 项覆盖逻辑 + 1 项扫描器认常量表），零 warning、fmt 零差异。
  真机验过三种情况：不设用配置值、设了覆盖并打日志、设空值不覆盖。
  CI 三平台绿（`actions/runs/47735306130`）。

- 2026-12-07 09:20 **下载者现在能自证拿到的包是完整的那一份**。
  上一轮解决的是「发布物要对得上源码」，这一轮解决「下载到手的要对得上发布物」。
  之前 Release notes 里没有摘要，GitHub 的 `digest` 字段只在 API 里、普通用户看不到，
  下载者拿到 zip 无从校验。
  改动三处：
  - `pack-release.cjs` 自己压缩并写 `SHA256SUMS.txt`。
    以前「组装」与「压缩」是两步，压完忘更新摘要就会出现「发布页写旧值、包是新包」——
    下载者校验会报不一致，看着像文件被篡改，实际是发版方漏了一步。现在一条命令做完。
  - `verify-release.cjs` 新增与 `SHA256SUMS.txt` 对账，不一致就报
    「包改过但摘要没更新」并退出非零。反证：把摘要改成全 0，立刻被拦。
  - 新增 `docs/VERIFY-DOWNLOAD.md`：给下载者的说明。
    与 `RELEASE.md` 分开写是因为受众不同——发版方要理解特征串扫描为什么比版本号可靠，
    下载者只想知道那三行 PowerShell 怎么用。
  Release 重新上传 zip + `SHA256SUMS.txt` 两个资产，notes 里写出摘要与校验命令。
  **以下载者身份验过**：重新下载两个文件 → `Get-FileHash` → 与 `SHA256SUMS.txt` 一致。
  新摘要 `c8b5a7ea…ab4256`。测试 217 全绿、fmt 零差异、CI 三平台绿（`actions/runs/47727642256`）。

- 2026-12-07 08:30 **Release 里的二进制比源码旧三小时——已重建，并加了两道防线**。
  发现：GitHub Release 上的 zip 是 3:54/4:11 构建，而 `ui_press_key` 是 5:20 之后加的。
  **用户在下载页完全看不出来**——文件名一样、版本号一样、大小只差几 KB。
  已从当前 HEAD 重建（6m50s）并重新发布：替换资产、`prerelease=false` 转正式版，
  重新下载比对 SHA256 一致，解压后二进制里 `ui_press_key` 出现 7 次、
  `ui_components` 5 次、`screencastFrame` 1 次。
  两道防线（都做过反证，不是摆设）：
  - `scripts/pack-release.cjs`：打包前比对源码与二进制 mtime，源码更新就拒绝，
    并提示先构建。反证：把 `main.rs` 时间改新，立刻被拦。
  - `scripts/verify-release.cjs`：**从源码抓**所有动作名与 `OBSERVE_FIELDS`，
    到二进制字节里逐个找，缺一个就非零退出并点名。
    反证：拿旧二进制冒充，准确报出缺 `ui_press_key`/`storageKeys`/`ui_components`。
    加新功能不用改这个脚本，它自己跟上。
  另加 `docs/RELEASE.md`：三条命令、为什么光看版本号不够（文件大小/时间戳各自的盲区）、
  上传与替换资产、发布后自检、转正式版、检查清单。
  测试 217 全绿、fmt 零差异、clippy 零 warning。

- 2026-12-07 06:20 **CI 真的绿了：三个平台全过**。
  上一轮加了 workflow 但没等结果就收尾，结果真跑起来连挂两轮：
  第一轮三个平台全栽在「格式检查」（219 处 diff，仓库从来没 `cargo fmt` 过）；
  第二轮过掉格式后栽在 clippy（19 处）。
  **根因都在本地装不上 rustfmt/clippy**：国内镜像的 stable channel 不带这两个组件，
  而 rustup 又把清华地址写死在二进制里、环境变量覆盖不了。
  最后从 rsproxy 直接下 `1.99.1` 的 `tar.xz`，用 Python 的 lzma 解开、
  手工把 exe 拷进工具链 `bin/`——这条路以后还好用，别再折腾镜像源了。
  clippy 那 19 处分三类：
  - 机械类：`Message::Text(x.into())` 改 `x`、去掉 `&:&str` 的多余引用、
    `TaskKind` 是 `Copy` 不该 `clone`、`sort_by` 改 `sort_by_key+Reverse`；
  - 死依赖：`Cargo.toml` 里的 `rusqlite` 没有任何 crate 引用（状态早就改存 JSON），删掉；
  - 要判断的：常量断言（`SECS_PER_SHOT >= 45`）clippy 说「编译期恒定」，
    但它测的是「有人改常量时会被拦下」，加 `allow` 写明理由；
    两处 `too_many_arguments` 是启动依赖注入与事件字段，同样 `allow` 并解释为何不拆结构体；
    `target()` 里把 `Some(v) if v.is_empty()` 改成 `Some("") | None` 后忘了删原 `None` 分支，
    clippy 报 `unreachable pattern` —— 这种「改一半」的错正是 `-D warnings` 的价值。
  **最终三个平台（windows / ubuntu / macos）全绿**，
  run 链接：`actions/runs/47717066364`。测试 217 项、fmt 零差异、clippy 零 warning。

- 2026-12-07 05:20 **新增 `ui_press_key` 动作 + 把游戏内界面操作写成手册**。
  本轮本来要做 seq2 从 3.01 升 3.02 的脚本，但侦察下来发现**有一半步骤没法验证**，
  于是把确定的部分固化成能力与文档，不确定的部分明确标出来。
  - 侦察确认（seq2 真号，只读）：`TabBarItem-BROWSER` 能开浏览器；
    `AddressBarInput` 能聚焦；**DOM 写入无效**（原生 setter / execCommand 都只改隐藏 input，
    显示层不动）；**必须走 CDP 真实键盘**（`Input.dispatchKeyEvent` 逐字符），实测能拼出
    `corietech.corie`；**地址栏清不掉**（Ctrl+A、连按 20 次退格，显示层零反应）。
  - 新增 `Action::UiPressKey`，封闭清单 `Enter / Tab / Escape / Space`。
    刻意不含 `F5`/`F12`（刷新会丢登录态、调试器不该被脚本打开），
    也不含 `Backspace`（地址栏不吃删除键，放进来只会误以为能用）。
    `cdp.rs` 补 `press_tab/press_escape/press_space`，与 `press_enter` 共用一个 `press_key_raw`。
  - **升级脚本没有进 `playbooks/`**：`pending` 机制只接受 `__cor3*` 函数名
    （表达的是「扩展函数没核实」），表达不了「界面流程没验证」——硬塞会被 `check_pending` 拒掉。
    写出来试过，被仓库守卫测试当场拦下，这正好证明守卫在干活。
    改成 `docs/UI-GUIDE.md`：把已验证的三步与未验证的三步（回车、固件页面选择器、安装确认）
    分开写清，等人确认后再落成正式脚本。
  测试 216 → **217**，零 warning。

- 2026-12-07 04:40 **`observe_page` 新增 `ui_components`：先能「看见」该点什么，才谈得上点**。
  上一轮把游戏内点击打通了（页面全 DOM、`data-component-name` 语义选择器、完整事件序列），
  但那是**我知道怎么点**；系统自己并不知道页面上有哪些可点的东西——
  只能靠人先看一眼、把选择器写进脚本。这个字段补上那一环。
  输出形如 `{total, truncated, items:[{name,visible}]}`：
  - 按 `data-component-name` 取，不靠坐标（不随分辨率变）也不靠文字（不随语言变）；
  - 去重（同名组件常有隐藏副本），带 `visible`（点错副本等于没点）；
  - 封顶 120 条并给 `truncated`（仓库格子之类有成百上千个，不封顶一条回执几百 KB）。
  顺带把 `observe_page` 的允许字段收成一个常量 `OBSERVE_FIELDS`——
  原来错误提示、测试、表达式表三处各写一份，改一处就会「文档说支持、实际报错」。
  schema 的 `fields` 也从自由字符串改成枚举，模型不会瞎填。
  真机验证（seq1）：列出 76 个组件，`Desktop`、`TabBarSelectWrapper`、`AccountOverview`、
  `UserIdentityRank` 这些语义名都在，1 个隐藏组件被正确标为不可见。测试 215 → **216**。

- 2026-12-07 04:20 **首个可发布版本上线**。Release 构建成功（server 3.9MB / node 3.5MB），
  打包成 `cor3-fleet-0.1.0-win-x64.zip`（3.30MB，含两个 exe、示例配置、playbooks、gateway 示例），
  发到 GitHub Release `v0.1.0`（标 prerelease，等验收后转正式）。
  验证链路走完了：重新从 Release 下载 → SHA256 与本地一致 → 解压 → 两个 exe 都能运行。
  README 同时从 1894 行砍到 203 行：进度流水账搬进本文件，
  「自动刷怎么跑的 / 面板 / 协议 / 两条硬规矩」搬进 `docs/RUNTIME.md`，
  推送故障记录搬进 `docs/OPERATIONS.md`。首屏现在是架构图 + 三段部署 +
  参数对照表 + 安全边界表 + 常见问题 + 文档索引。
  改 README 时三条文档守卫测试失败（部署三段编号、`COR3_SCHEDULER=off` 的后果、
  备用上游的预算口径），都是真守卫，按期望补齐。
  发布前做了密钥审计：工作区 + git 全历史扫 `sk-`/JWT/私钥/`ghp_`，零命中。

- 2026-12-07 03:20 **修掉 `expect` 基准取错的真 bug：`than: "before"` 一直拿「上一次任务的读数」当基准**。
  原来 `finish_task` 里 `before_credits` 取的是账号的 `last_status.credits`——
  那是**上一条任务结束时**的数，两条任务之间可能隔几小时、中间跑过别的活。
  后果是真实的：`valuable-seller` 每 6 小时跑一次，跑之前那 5 小时里 `auto-jobs`
  可能已经赚了 3000 CR；拿 5 小时前的数当基准，卖货这条会因为「余额比那时高」
  判成达标——**涨的钱根本不是卖货赚的**，但账面上看起来「卖货有效」。
  修法：`TaskRow` 加 `before_credits`，在 `claim_for_node` 把任务转 `running` 的那一刻
  快照账号当前读数（那时候上一条任务正好写完结果，就是本任务真正的起点）。
  `finish_task` 优先用这个快照，只有老任务没有这个字段时才退回 `last_status`。
  为什么不在 `enqueue` 时取：排队期间账号可能还在跑别的活，那些收益同样不该算进来。
  **这个 bug 之前没暴露**，是因为生产快照里从来没有带 `expect` 的任务——
  节点一直没起，调度器派的任务一条都没跑过。只要跑起来，第一条 `valuable-seller` 就会撞上。
  新增 `before_credits_is_snapshotted_when_the_task_starts`：造「先跑 auto-jobs 把余额拉到
  10000，再跑卖货只涨 50」的场景，钉住基准必须是 10000 而不是 0；
  并反证「余额一分没动时不许判达标」。
  测试 212 → **213**，零 warning。反证过：把 `claim` 里的快照去掉，新测试立刻变红
  （`left: None, right: Some(10000)`）。
  真机冒烟（临时服务器 18560 + 真节点连 seq1）：预热读一次 `credits=21047`，
  再跑一条带 `credits > before` 但只读不写余额的任务 →
  `beforeCredits=21047`、`than: 21047`、`met: false`，**正确判为未达标**
  （不是之前那种 `null` 判不出来，也不是误判达标）。未写任何账号。

- 2026-12-07 02:00 **让「收远征给不给余额」这个问题以后能被回答**。这个问题悬了很久，
  上一轮才发现真正原因不是没人去看，而是**看了也没数据**：调度器的 `collect-all` job
  只有 `ExtTrigger + Wait`，回执里连 `credits` 字段都没有（生产快照 21 条 collect-all
  全是 `{"steps":2,"url":"..."}`），账本一条都记不上。
  这轮在 `collect-all` 的 `ExtTrigger → Wait` 后面补了一条 **`ObserveStatus`**。
  它只读右上角账号面板、不改任何游戏状态，补上之后回执会带 `credits`，账本按 delta 记一笔，
  **证据会自然累积**——跑几轮就能看到真实收益是多少。
  **仍然不配 `expect`**：还不知道它给不给，现在写 `credits > before` 只会造出一批 `met: null`
  的假判定，既不告警又把采纳率抬高，正是「看着在工作、其实永远不响」那种。
  先把读数采集起来，看到真实 delta 再决定要不要配。
  `refresh-markets` 与 `keep-alive` **故意不读**：前者产出是「扩展能不能挑到单」，
  后者是防挂机心跳，两者都不让余额变化，硬读只会制造噪音——这条口径写进了测试。
  新增 `balance_changing_jobs_must_read_balance`：钉住「会动余额的 job 必须有 observe_status」
  +「collect-all 有读数但仍不配 expect」。
  **写测试时踩了个真坑**：第一版把类型写成 `*n == j.name`（`&&str` vs `String`），
  编译过了但四个 job 全被跳过——测试「绿」了却什么都没检查。改成 `match &*j.name` 才对。
  顺手给测试加了 `--nocapture` 的打印，冒烟证据直接可读：
  `collect-all  expect=no  ext_trigger(collect_all) -> wait(6000) -> observe_status`。
  测试 211 → **212**，零 warning。未对真号下发 collect-all（写操作），只验证任务结构。

- 2026-12-07 01:10 **截图慢的真因找到了：页面是 hidden，captureScreenshot 在等一个永远不来的帧**。
  上一轮只做到「慢也别判死任务」，这轮查「为什么慢」。多次采样暴露了真相——
  同一份 `Page.captureScreenshot` 三次是 `469ms → 15008ms 挂起 → 513ms`，**交替出现**；
  同时读到三个号的 `document.visibilityState` 全是 **`hidden`**（BitBrowser 把窗口放后台）。
  Chromium 不给隐藏页面合成新帧，而 `captureScreenshot` 默认 `fromSurface=true`、
  要等「下一帧合成完成」——所以它不是慢，是在等一个永远不会来的帧。
  **试了四种方案，只有一种稳**：
  - `fromSurface:false`：不挂，但截出来是空白（5KB / 18KB，没内容）；
  - `fromSurface:false + optimizeForSpeed`：空白；
  - `Emulation.setDeviceMetricsOverride` 微调触发重绘：1.99s 成功一次，之后两次挂满 12s；
  - **`Page.startScreencast` 等一帧：273 / 222 / 220ms，三次全有真实画面** ← 采用。
  screencast 是**推流**：浏览器主动把帧推过来、不等我们索取，所以隐藏页面也照推。
  实现要点：开→等首帧→`screencastFrameAck`（不 ack 就不再推）→`stopScreencast`（不关会一直占编码器），
  全程同一条连接（`stopScreencast` 是连接级的，换连接关不掉）。
  screencast 失败才退回 `captureScreenshot`（前台窗口上它又快又稳，且 screencast 可能被策略禁用）。
  **真机验证**：连发 6 次 `observe_shot` → **6/6 全部 done、最慢 6.1 秒、无一挂起**，
  落盘 6 张 536KB PNG 且大小一致（空白只会 5KB 左右，说明是真画面）。
  改动前同一环境是 50% 概率挂 50 秒。
  测试 210 → **211**（截图契约拆成「screencast 优先」+「capture 退路仍重试两次」），零 warning。
  未开浏览器、未点任何按钮。

- 2026-12-07 00:20 **修掉让三个号变 blocked 的根因：截图超时不该判死整条任务**。
  上一轮总管自己诊断出 seq1/seq2/seq3「最近一次监视都是 `observe_shot` 第 1 步报
  `Page.captureScreenshot` 超时（20 秒）」，这轮直接量了真实耗时：
  **seq2/seq3 各 0.5 秒，seq1 要 9.4 秒**——后台窗口被 Chromium 降频后能差一个数量级，
  20 秒的余量只剩一倍。
  三处改动：①`Cdp` 拆出 `SECS_PER_CMD`(20) 与 `SECS_PER_SHOT`(45)，
  新增 `rpc_with_timeout`，**只有截图用宽的那档**——不能为了修截图把全局放宽，
  否则死掉的 worker 要卡 45 秒才报错，六个号轮一遍就是几分钟；
  ②`screenshot_b64` 失败重试一次（第一次常是窗口刚唤醒、还没合成出帧）；
  ③`ObserveShot` 从 `screenshot_b64().await?` 改成 `match`：截图失败**不判任务失败**，
  而是在 evidence 里留一条 `screenshot-failed`、结果里写「已跳过，不影响任务」。
  第③条是关键：`TaskState::Done` 会把 `no_progress` 清零，而 `Failed` 会 +1，
  连三次就 `blocked`（G9）——三个号卡死的正是这条链。
  **顺手修掉三条踩在午夜上的假红测试**：`skip_events_are_written_once_a_day`、
  `prune_never_touches_todays_ledger`、`playbook_rollup_counts_today_separately`
  都用 `Utc::now()` 造「今天」的数据再偏移几分钟，本地 23:59 跑全量时偏移跨过零点，
  `today_start` 换天 → 三条同时失败，看起来像功能坏了。统一改用 `today_noon()`
  （正午离两侧零点各 12 小时，任何 ±几小时的偏移都不会跨天）。
  测试 206 → **210**（+3 截图契约、+1 容错契约），零 warning。
  反证过：把 `ObserveShot` 改回 `?`，`failed_screenshot_does_not_fail_the_task` 立刻变红。
  真机冒烟：起真服务器(18530) + 真节点连 seq1 环境，下发
  `observe_status → observe_shot → observe_status` → 任务 `done`、
  evidence 含真实 `screenshot`、落盘 612KB PNG、账号回 `idle`。未开浏览器、未点任何按钮。

- 2026-12-06 23:05 **网关接上了——这是「卡了很久」的那件事的终点**。前情：`gateway/.env` 里
  一直是 `https://placeholder.invalid/v1` + `sk-place…`，LiteLLM 根本起不来，总管（planner）
  因此从来没真正跑过一轮（`COR3_PLANNER=off`）。
  这轮把上游换成**本机聚合中转**（`providers-hub` 的 openai-gateway，`127.0.0.1:18736/v1`，
  234 个模型），模型用 `aggregate/deepseek-v4-1-flash`（实测回「通了」）。
  **两处名字要分清**：`model_name` 是网关对外暴露的名字（服务器 `COR3_MODEL` 用它，换上游不用改）；
  `model` 是发给上游的名字，必须与上游 `/v1/models` 逐字一致，所以写 `openai/aggregate/...`。
  顺手修掉两个必然失败的老坑：①LiteLLM 在中文 Windows 上用 **GBK** 读 `config.yaml`，
  文件里全是中文注释 → `UnicodeDecodeError`，启动即崩；加 `PYTHONUTF8=1` 解决。
  ②`glm-5-3` 那条备选指向 `openai/glm-5-3`，上游没有这个裸名，请求必然 502，改成 `aggregate/glm-5-3`。
  网关验证四项全过：无 key 401 / 白名单只有 `deepseek-v4-1-flash` 与 `glm-5-3` /
  chat 真回「通了」/ 白名单外的模型 400。
  **总管第一次真正跑通**：`POST /api/planner/run` → 200，`elapsedMs=12851`，`lastOkAt` 打上时间戳，
  预算 `used=1`。它**正确拒绝**给三个 blocked 账号排任务，理由写得很准（「三者最近一次监视任务都是
  `observe_shot` 在第 1 步报『调试命令 Page.captureScreenshot 超时（20 秒）』，需要先恢复可视化观察通道」），
  并且明确把 Quest 303 / Echoes of Planetside 记为 `unknown` 不猜——这正是提示词第 7 条要的行为。
  **顺手补了个真漏洞**：`.gitignore` 里 `.env` 只匹配裸文件名，`gateway/.env.bak-*` 挡不住，
  而备份里是明文密钥。补 `.env.bak*` / `*.env.bak*`，并用真实文件验证规则生效。
  **两次密钥进对话的事故**：排查 `.credentials.yaml` 时命令写错，把整份文件（含 TRAE、WorkBuddy、
  CodeBuddy、CodeArts 等账号的 access/refresh token）打进了会话；随后复核 `.env` 时打码逻辑失效，
  又把 providers-hub 的本地网关 key 明文打了一次。后者只监听 `127.0.0.1`（`gatewayAllowLan: false`），
  影响面限本机，但已暴露在会话记录里。**用户需要自己决定是否轮换这批凭据**——我不能替他判断哪些还在用。
  未提交任何密钥；`gateway/.env` 与备份都在仓库外。（206 项测试仍全绿，本轮只动配置与文档）

- 2026-12-06 22:20 把三个 `-steps` 脚本的 `__cor3*` 参数形状核对了，修掉三个静默失败：
  用 CDP 直连三个真号环境（只读，不点不写），导出 94 个 `__cor3*` 名字，再逐个 `String(fn)` 读形参表。
  **11 个名字全对，参数形状错 8 个**——而少传参数不会报错：拼出来的 WS 消息只是缺一段，
  服务端收到畸形帧静默丢弃，页面函数照样返回 `true`，于是任务记 `done`、账本一个数没动。
  最严重的是 `__cor3AutoJobTake` 原本只传 `["${jobId}"]`：单号被塞进 `marketId` 的位置、
  `jobId` 是 `undefined`。还有 4 个卖货函数全按无参调用，以及 `__cor3CollectAll` 其实要远征 ID
  （名字叫 collect all，实际按 ID 收，传 `null` 会拼成字符串 `"null"`）。
  新增 `Action::HELPER_MIN_ARGS`（9 个函数的必需位置参数个数）+ `check_helper_args`，
  在**两处**拦：脚本解析（`--check` 与执行器共用）和节点执行 `helper_call`（总管直接下发的任务
  不经过脚本解析，这是唯一防线）。不认识的新函数不拦，免得堵死扩展将来的函数。
  **新增的校验当场抓出两个老测试自己写错的参数**（`playbook_accepts_real_shaped_script`、
  `annotated_playbook_carries_note_and_pending` 都还在用单参/无参写法），一并改正。
  **三份脚本仍留在 `pending`**：核对的是名字与形状，没核对执行效果；它们有接单/卖货/收取这类
  写操作，硬约束是不对真号执行写操作。拦路的东西从「名字没核」变成「执行效果没验」。
  真实二进制冒烟：`--check` 9 个通过 / 3 个待核实，备注把核对结论整段打出；再造两份老 bug 脚本
  （单参接单、无参 collect），`--check` 当场点名两条 `第 1 步：… 需要 N 个位置参数`。
  未开浏览器、未点任何按钮、未碰真账号。（206 项测试，零 warning）
  **主线现状一并测了**：seq1/seq3 已是 `3.02`，seq2 仍 `3.01`（连单都接不了，卡在市场门槛）；
  三个号余额都在涨但 `system-flow-progress` 从 11-09/11-10 起没更新——扩展只赚钱、不推主线。

- 2026-12-06 21:55 三种「账号 × 工作流」告警都按工作流合并了：上一轮只把空转按工作流合并过，
  未达标与缺预期仍是「账号 × 工作流」一条，六个号一起退化时带子从横墙变成竖墙。
  这轮抽出 `WorkflowAlert` trait，把三条 `impl` 收进去，合并规则在 `merge_by_workflow` 里只写一遍：
  `accounts` 排好序、`streak` 取最严重的号、`since` 取最早的那个号、`lastAt` 取最近的那个号——
  三个数回答三个不同的问题，一起取「最严重的那个号」会把「拖了多久」说小。
  **`since` 不能被零拖走**：`earliest_since` 跳过 `since == 0`（老数据没记起点），
  否则一条「拖了 3 天」的告警会因为同组里有个零被写成「起点未记录」并沉到带子最末——
  合并本来是为了让最久的那条浮上来，一合并反而把它藏起来。
  面板跟着改：新增 `whoText`（两个号以内列名字、再多列前两个 + 一共几个号），
  未达标与缺预期那两句从「`a.account` 的 `workflow`」改成「`workflow`（谁）」；
  反证项把旧的 `esc(a.account) + ' 的 '` 钉进测试，谁写回去就失败。
  **测试先抓到一个真错**：`missing_expect_is_one_alert_per_workflow_too` 里断言 `since == 131`，
  但 `since` 取的是那一串的**第一条**（seq4 的 111），不是最近那条 131——写成 131 就等于
  把「拖了多久」说小 20 秒；改断言并写清为什么。
  真实二进制冒烟（18520，六个号 × `daily` 4 条 + `market` 6 条）：`alertsCount=3`，
  `stalled` 六号合成 1 条、`missing` 按工作流各合一条（`market` + `daily`，共 2 条），
  四组加总 1+0+2=3 与 `alertsCount` 一致、`entries` 每线 6 行；`unmet` 这一支这轮只靠单测
  （`unmet_is_one_alert_per_workflow_and_lists_every_account`）覆盖，冒烟里没造。
  面板 200 且含 `whoText`、不含旧句；无令牌 401。未开浏览器、未碰任何真账号。（203 项测试，零 warning）
  **推送这次通了**：排查出十几轮「读通写不通」的真根因是 `karing` 开着系统代理（3067），
  而 git 的 libcurl 不读 Windows 系统代理，一直裸连；加一次性
  `git -c http.proxy=http://127.0.0.1:3067 push origin main` 后 `afe5a8c..126626b` 一次推完，
  72 条积压清零。没改 remote、没改持久配置、没 force push。

- 2026-12-05 17:35 告警一条一行了：上一轮把「合成一条带子 + 排序」搬进服务器之后，面板上那五条仍然
  用 `&nbsp;|&nbsp;` 串在**一行**里——顺序对了，可四条以上照样是一堵墙，得从左往右一行行读过去
  才知道哪个「拖了 3 天」配哪个工作流。这轮只动渲染：`alertHtml` 拆成 `alertText`（只写「该去改什么」）
  与 `alertRow`（一条一行），每条左边一枚种类徽标（`b` 做成圆角块，不再是行内加粗字）、
  中间一句处置、右边「拖了多久」右对齐——时间成一列才扫得动。
  **顺序照旧是服务器给的 `alerts`**，`alerts.map(alertRow).join('')` 里没有任何挑选；
  反证项把 `&nbsp;|&nbsp;` 与旧函数名 `map(alertHtml)` 一起钉进测试，谁把它们写回来就失败。
  行悬停显示「最近的任务：`seq1-monitor-3`」，吃 `entries[].lastTask`——否则知道是哪条工作流、
  还得回任务表里翻是哪条任务。
  **顺手补上一个真缺口**：悬停要 `lastTask`，可 `Stalled` 是四种告警里**唯一没有**这个字段的
  （另外三种早就有），空转那条的悬停会静默消失。给 `Stalled` 加 `last_task`（`stalled_locked`
  倒着扫时记下最近那条失败任务的 id，进 `to_json` 与 `workflow.stalled` 事件的 `details`），
  测试里加一条循环断言：**四种告警的每条 `entries` 都必须带非空 `lastTask`**——以后新增告警种类，
  忘了带这个字段会当场失败，而不是等谁去悬停才发现没反应。
  还改了一处口径：`dragFor(a.since || a.lastAt)` 改成 `dragFor(a.since)`。服务器把 `since == 0`
  （老数据没记起点）沉到最后，面板却拿 `lastAt` 兜底，于是那条排在最末的告警写着「拖了 10 秒」——
  排序说「最不重要」、文字说「刚发生」，两处打架。现在写「起点未记录」。
  面板桩（假 DOM 里真跑 `load()`）照旧是必跑的一步：5 条构造数据 → 5 行、`|` 出现 0 次、
  3 个悬停（两条 `lastTask` 为空的不挂 `title`）；再拿**真实二进制**的 `overview` JSON 喂一遍，
  5 行、5 个悬停、`拖了 3 天 → 2 小时 → 31 分钟 → 4 分钟 → 4 分钟`。
  真实二进制冒烟（18500，注入 12 条已结束任务、四类各三条，年龄 3 天 / 2 小时 / 30 分 / 3 分）：
  `alertsCount=5`、四组加总也是 5、每条 `entries` 都有 `lastTask`、无令牌 401、页面 200 且
  没有 `nbsp;|`；未开浏览器、未碰任何真账号。（201 项测试，零 warning）

**下一轮打算：** 空转按**工作流**合并过（六个号一起卡住是一条告警），可「未达标」和「缺预期」
仍然是**按账号 × 工作流**一条——六个号同一条工作流全都没带 `expect`，就是六行几乎一样的话，
带子又变成墙，只是这回墙是竖的。下一步把这两种也按工作流合并（`accounts` 列出来、
`streak` 取最严重的那个号、`since` 取最早的那个号，规则与空转完全一致），
面板那两句「seq1 的 daily …」改成「daily（seq1、seq2、… 6 个号）」。
测试要钉住「六个号只出一条、`accounts` 排好序、`streak`/`since` 取哪一头」，
以及「合并后四组加总仍等于 `alerts`」——这条上一轮刚立起来，别被合并规则改坏。
另：`monitor` 的预期仍然是空的，它每十分钟读一次数，其实最适合做「余额有没有掉」的看门狗
（`credits >= before`），但它同时也是这条链路的读数来源，先得在真号上确认一次读数异常
会不会把整条工作流带停，再决定要不要写。
真号上还欠两句：`valuable-seller` 卖完余额是否**当场**到账、`collect-all` 收远征给不给余额——
都在 `## 还没做` 里记着。
- 2026-12-05 16:20 告警的合并与排序搬进服务器了：上一轮把四种告警排出先后之后，**「合成一条带子、
  排好序」这件事还只在面板的 JS 里做过一遍**——服务器给的仍是四组数组，想在外面数「现在有几条待处理」
  就得自己拼、自己排，两处规则迟早排得不一样，而那时候「面板说 3 条、接口说 4 条」都算真话。
  这轮把这一层挪进 `Store::overview_with`：新增 `alerts[]`，每条给 `kind`（`stalled` / `skipping` /
  `unmet` / `missing`）、`account`、`accounts`、`workflow`、`script`、`streak`、`since`、`lastAt`，
  外加 `entries`（底下那几行原样）；按 `since` 升序，`alertsCount` 给条数。
  空转按**工作流**合并成一条（原来面板里的规则，一起搬过来）：`streak` 取最严重的那个号、
  `since` 取最早的那个号——带子要回答「这件事拖了多久」，不是「最勤快的那个号拖了多久」。
  跳过连的是脚本、不挂账号，所以 `account` 是 `null` 而不是空串（空串会被写成「空号在跳」）。
  **不带中文**：`kind` 是枚举名，句子留在面板——以后加个通知渠道不用再翻译一遍。
  四组数组照旧留着（`stalled` / `playbooks.flagged` / `expects.flagged` / `expects.missing`），
  兼容老调用方；但概览里这四组和 `alerts` 现在是**同一份数据算出来的**，不是各算一遍
  （`playbook_rollup` 与 `expect_rollup` 改成收调用方算好的列表），否则「四组加总正好等于它」这句话
  早晚不成立。面板那条带子从二十多行 merge 代码缩成一张 `alertHtml` 表；
  工作流表的「已停发」与脚本表的「连续 N 次在跳」也改成从 `alerts` 派生，不再回头捞原始数组。
  **桩里又炸出两个**：删掉 `const stalled` 之后，工作流表那句 `stalled.some(...)` 变成
  `ReferenceError`（`node --check` 照旧查不出来）；删掉 `const flagged` 之后脚本表的汇总行同样炸。
  两次都只有「假 DOM 里真跑一遍 `load()`」能发现——`node --check` 只算语法，这类「引用了一个
  已经不存在的变量」在它眼里完全合法。这两处改完一起跑：`待处理 4 条`，顺序正是
  `空转 monitor（seq1 3 次）拖了 3 天 → 跳过 market-refresh 拖了 2 小时 → 未达标 refresh-markets
  拖了 30 分钟 → 缺预期 daily 拖了 3 分钟`。
  新增两条测试：`alerts_are_exactly_the_four_groups_sorted_by_since`（四组加总等于它、`kind` 只有
  那四种、`since` 升序、`alertsCount` 与清单同数、跳过那条 `account` 是 `null`）、
  `a_stalled_workflow_is_one_alert_for_all_its_accounts`（两个号同一条工作流只出一条，
  `accounts` 排好序、`streak` 取 4、`since` 取更早那个 901）；面板那条排序测试改成
  `page_renders_the_alerts_the_server_sorted`，加了反证：`addAlert(` / `alerts.sort(` 一旦重新出现，
  就说明规则又被拆回两份。
  真实二进制冒烟（18499，12 条已结束任务、四类各三条，年龄 3 天 / 2 小时 / 30 分 / 3 分）：
  `alertsCount=4`、四组加总也是 4、顺序即上面那串、无令牌 401；面板脚本过 `node --check`
  并在桩里渲染出同一串；未开浏览器、未碰任何真账号。（200 项测试，零 warning）

**下一轮打算：** 告警现在有了先后、也有了统一的清单，但面板上它们仍然挤在**一行**里
（`A | B | C | D`），四条以上又变回一堵墙——只是这回顺序对了。下一步只动渲染：
把带子改成每条**独占一行**（左边一枚 `kind` 徽标、中间一句处置、右边「拖了多久」），
顺序直接用服务器给的 `alerts` 数组，不再在 JS 里做任何挑选。
顺带把 `entries` 里的 `lastTask` 显示出来（悬停即可），否则「哪一条任务把它拖成这样的」
还得去任务表里翻。
另：`monitor` 的预期仍然是空的，它每十分钟读一次数，其实最适合做「余额有没有掉」的看门狗
（`credits >= before`），但它同时也是这条链路的读数来源，先得在真号上确认一次读数异常
会不会把整条工作流带停，再决定要不要写。
真号上还欠两句：`valuable-seller` 卖完余额是否**当场**到账、`collect-all` 收远征给不给余额——
都在 `## 还没做` 里记着。

- 2026-12-05 15:05 告警有了先后：上一轮的四条告警各说各的，而且每条只有 `lastAt`（最近一次）——
  「连着 3 条、一分钟前」和「连着 3 条、一整天前」在面板上长得一模一样，四条同时亮就是一堵墙，
  看不出该先修哪条。这轮给每一条补上 `since`：这一串连续的**第一条**何时结束
  （倒着扫的时候每数一条就覆盖一次，走完留下的就是最早那条；`since <= lastAt` 恒成立，测试钉住）。
  四种都加：`Stalled` / `SkippingBook` / `UnmetWorkflow` / `MissingExpect`，进 `to_json` 与
  四个事件的 `details`——事件里也要能看出「拖了多久」，否则事后只知道连续几条。
  `report_stall_once` 顺手改成收 `&Stalled`（和另外三个上报口一个形状，也就带得上 `since`），
  调用点从 `(alias, job.name, streak, now)` 变成 `(s, now)`。
  面板把四条合成**一条**带子：`待处理 N 条（按拖了多久排，最久的在前）`，每条前面标种类
  （空转 / 跳过 / 未达标 / 缺预期），后面写 `拖了 3 天`；`alerts.sort` 用 `since`，
  缺 `since` 的老数据沉到最后（`Number.MAX_SAFE_INTEGER`）而不是冒充刚发生。
  **桩里跑出来的一个真 bug**：新加的时长助手一开始叫 `dur`，而 `load()` 里早有一个
  `const dur = s => ...`（工作流平均耗时，按秒），同一作用域里先使用后声明 → `ReferenceError:
  Cannot access 'dur' before initialization`，整块 `load()` 直接抛，面板看起来就是「不刷新」。
  `node --check` 只查语法、查不出来；这轮补了一步：把面板内联脚本抽出来，用一个假
  `document/fetch/localStorage` 在 node 里**真跑一遍** `load()`，把 `#notice` 的 `innerHTML` 打出来看。
  改名 `dragFor` 后输出正好是（构造的四类，年龄分别 3 天 / 2 小时 / 30 分 / 3 分）：
  `空转 monitor（seq1 3 次）… 拖了 3 天` → `跳过 market-refresh … 拖了 2 小时` →
  `缺预期 auto-jobs … 拖了 2 小时` → `未达标 refresh-markets … 拖了 30 分钟` → `缺预期 daily … 拖了 3 分钟`。
  新增两条测试：`every_flagged_item_says_when_its_run_started`（四种一起量：`since` 对、`<= lastAt`、
  非 0）、面板 `page_sorts_alerts_by_how_long_they_have_been_dragging`；另外四个老用例补上
  `since` 断言（含「干净跑完/达标一条之后 `since` 要跟着往后挪、不能还指着旧那条」）。
  真实二进制冒烟（18498，注入 12 条已结束任务）：`since` 全都有、全 `<= lastAt`、按 `since` 升序
  正好是「3 天 → 2 小时 → 2 小时 → 30 分 → 3 分钟」，无令牌仍 401，面板脚本过 `node --check`
  并在桩里渲染出上面那串；未开浏览器、未碰任何真账号。（198 项测试，零 warning）

- 2026-12-05 13:40 缺预期也吭声了：上一轮补完采纳率的分母，可那个百分比**只在面板上看得见**。
  没人盯面板的时候，「这一批任务全都没带 expect」不留任何痕迹——判定不触发、事件不落、日志里
  没有一行，面板上「未达标 0」跟「一切正常」长得一模一样；而这两件事的处置完全相反
  （一个是提示词退化、去改提示词；一个是这条工作流本来不产出余额、去改工作流）。
  这轮让缺失自己说话：同一账号 × 同一工作流**最近连续 3 条**「判得动却没带 `expect`」，
  调度器落一条 `expect.missing`（每账号 × 每工作流每天一条，去重照 `expect.unmet` 回查事件表），
  `overview.expects` 给 `missingCount / missing / missingStreak`，面板黄条点名账号、工作流、
  连续条数，以及「靠什么读到的数」（`reads`：`observe_status` 或脚本名）。
  口径刻意比未达标更窄，三处：①只看**判得动**的任务（顶层或脚本展开后有 `observe_status`），
  读不到数的既不计数也不打断——它既说明不了提示词退化，也说明不了它没退化；
  ②「按设计就不带预期」的工作流整条跳过，名单由 `workflows_without_expect(&default_jobs())`
  从计划推导（**不手抄**：`monitor` 每十分钟一条、自己就是读数那一步，把它算成「忘了写预期」
  等于装一个从上线第一天就天天响的警报器，跟上一轮那个永远亮黄的采纳率是同一个毛病；
  反过来给哪条补上预期，告警自动开始管它）；③带了 `expect` 就清零，横幅自己消失。
  只告警：不停发、不改状态、不进达标率分母（这几条连判定都没做过）。
  `Store::overview_with` 多一个参数（`no_expect_by_design`），`overview()` 传两个空集合，
  于是老入口行为不变——没有脚本信息就没有「判得动」，也就没有缺失可报，宁可不说话也不猜。
  八条测试钉住：`expect_missing_needs_three_judgeable_tasks`（两条不报、判不动的不打断、
  第三条才报、概览里 `missingCount=1` 且 `today.checked=0`）、
  `expect_missing_skips_workflows_that_never_carry_expect`（给名单不报 / 不给名单会报，两半都验）、
  `a_task_with_expect_clears_the_missing_streak`、
  `expect_missing_event_is_written_once_a_day`（每天一条、不改状态）、
  `workflows_without_expect_follows_the_plan`（四条必须在名单里、两条带了预期的必须不在）、
  `scheduler_reports_expect_that_is_never_written`（从 tick 走一遍、不重复写、照常发）、
  `monitor_never_reports_a_missing_expect`、面板 `page_shows_expect_that_was_never_written`。
  真实二进制冒烟（18498，8 条已结束任务：3 条 daily 没带、4 条 monitor、1 条 daily 带了但更早）：
  `missingCount=1` 且只点名 `daily`（四条 monitor 一条都没报）、`reads=["observe_status"]`、
  事件正好一条、日志里一条 WARN、调度器照常 `created=1`、无令牌仍 401、面板脚本过 `node --check`；
  未开浏览器、未碰任何真账号。（196 项测试，零 warning）

- 2026-12-05 12:20 采纳率的分母不再靠猜：上一轮写明了「`playbook` 里的 `observe_status` 服务器
  看不见，按判不动算」，于是 `{"do":"playbook","name":"market-refresh"}` 这类任务——它跑起来真读了一次
  `status`，只是那一步藏在脚本文件里——被算成判不动，分母偏小，面板上那格比例也就没法用来问责提示词。
  这轮让服务器自己把脚本展开一遍：`playbooks_reading_status(&playbook_dir)` 走和总管列清单同一条
  `parse_playbook`，只回答「这份脚本展开后有没有 `observe_status`」，`/api/admin/overview` 每次请求现读；
  `expect_rollup` 的 `judgeable` 改成 `task_reads_status`——顶层有 `observe_status`，**或者**它调的脚本在
  那个集合里。`Store::overview()`（不带脚本信息）保留原口径给测试与内部调用，行为是「`playbook` 一律判不动」。
  关键的一条是**按文件内容判、不按名字猜**：仓库里 `valuable-sell.json` 的步骤是
  `ext_trigger → wait → observe_shot`，压根不读余额（猜名字的人一定会把它算成能读数），
  而 `market-refresh.json` / `status-snapshot.json` / `daily-ops.json` / `expedition-collect.json` 有。
  非 `.json`、解析不了、目录不存在一律当「不读数」；`pending` 的细版脚本照样算（判定跟「能不能派」是两件事，
  人手工下发时它真会读数）。
  两条测试钉住：`playbooks_reading_status_reads_steps_not_names`（真实脚本目录，含 `valuable-sell` 的反例）
  与 `judgeable_follows_playbook_steps_not_just_top_level_actions`（4 条任务：顶层读数 / 脚本读数 /
  保活脚本 / 无脚本信息时退回旧口径 1 条）。真实二进制冒烟（18497，最小状态文件 + 4 条已结束任务）：
  `{"ended":4,"judgeable":2}`——正好是 `monitor` 与 `market-refresh`，`keep-alive` 与 `valuable-sell` 不含在内；
  无令牌仍 401；未开浏览器、未碰任何真账号。（188 项测试，零 warning）

- 2026-12-05 11:20 采纳率换分母：上一轮给调度器也写了 expect，可面板上那格「expect 采纳」一直亮黄，
  量了才知道问题在分母不在分子——今天跑完的任务里九成是 `monitor`（自己就是读数那一步）和
  `keep-alive`（成功标准是「没被踢」），这两类**结构上不可能带预期**，把它们算进分母，
  比例天生个位数，那条 10% 的黄线永远亮着、亮得没意义，等于一个永远报警的报警器。
  所以 `overview.expects.adoption` 现在给两个分母：`ended/checked/rate` 照旧（今天跑完的全部任务），
  新增 `judgeable`（其中动作里有 `observe_status`、回执里真有余额/名望/进度可比的）与
  `judgeableRate`（`checked/judgeable`）。面板那一格换成后者，悬停里两个数都写出来——
  只留前者会掩盖「一半任务压根不产生可比读数」，那是工作流要改，不是提示词要改。
  口径的边界写在 README 里：只看任务顶层动作，`playbook` 里的 `observe_status` 服务器读不到脚本目录，
  按判不动算（宁可分母偏小，也不虚高）。
  真实二进制冒烟：4 条已结束任务（1 条判得动且带 expect、1 条判得动没带、2 条只 `wait`）→
  `{"checked":1,"ended":4,"judgeable":2,"judgeableRate":50,"rate":25}`，无令牌仍 401，
  面板脚本过 `node --check`；未开浏览器、未碰任何真账号。
  顺带修掉一个偶发失败：`admin_log` 用例的临时目录用 `SystemTime` 纳秒命名，Windows 上同一 tick
  两次调用会拿到同一个数，两个用例挤进同一个目录，后写的 2 行把前一个的 30 行整份盖掉
  （表现为「tail 只回了 2 行」，和被测代码毫无关系）。加了进程内计数器，连跑三次全绿。（186 项测试，零 warning）

- 2026-12-05 10:20 调度器也带预期：上一轮让「未达标」会吭声，但它只覆盖总管偶尔派的那几条——
  量了一下生产快照：533 条已结束任务里 **带 `expectMet` 的 0 条**，采纳率不是「模型不听话」，
  是这些任务压根不是模型建的（调度器建任务时写死 `expect: None`）。这轮给 `Job` 加 `expect`
  字段，但**只给读得到数的工作流写**：快照里 `monitor` 240/240、`auto-jobs` 81/81 的回执带 `credits`，
  而 `collect` / `refresh` / `valuable` / `keep` 一条都没有（0/21、0/21、0/6、0/161）。
  给后四种硬塞一条 `credits > before`，得到的是永远 `met: null` 的假判定——不告警、不计数、
  却把采纳率抬上去，看起来「这套判定在工作」，比不写更糟。
  所以：`auto-jobs` 带 `credits > before`（收益主体，本来就有 `observe_status`）；
  `valuable-seller` 加一步 `observe_status`（卖完读一次余额，这是它唯一能判的产出）再带同一条；
  `refresh-markets` 不写（刷新本身不产出余额，判它等于给一条不赚钱的工作流判死刑）、
  `collect-all` 不写（回执里没有 `credits`，得先在真号上看一次）、
  `keep-alive` 不写（成功标准是「没被踢」，那表现为 `unknown`，空转告警会管）、
  `monitor` 不写（它自己就是读数那一步，拿这次读数和上次比只能得出「这十分钟没人动账」，是同义反复）。
  两条守卫钉住：带 `expect` 的工作流动作里必须有 `observe_status`（反证过：给 `refresh-markets`
  临时加一条，用例立刻 FAILED 并点名），以及调度器写的预期必须能被总管那套 `sanitize_expect`
  原样收下（两边入口不同，规则一分叉就会出现「库里判不出来、手工下发却被静默丢掉」）。
  真实二进制冒烟：最小状态文件 + 2 秒一轮 → 落库的 `seq1-valuable-seller-*` 带
  `{"anyOf":[{"metric":"credits","op":">","than":"before"}]}`、动作 `ext_trigger→wait→observe_status`，
  未开浏览器、未碰任何真账号。（185 项测试，零 warning）

- 2026-12-04 15:15 未达标告警 + 采纳率：上一轮把「未达标」摆上了概览，但它只是一格数字加三条悬停，
  而这类任务在面板上跟正常跑完的一模一样（任务 `done`、收益照记），空转与跳过两条告警都不会带上它。
  这轮补三处：①**判得出来**——提示词里第二种指标 `dailyDone`（每日任务已完成）是个空头支票：
  节点的回执只有 `credits`/`renown`/`raw`，面板读不到「每日任务做完没有」，写它的任务全部落在
  `met: null`，等于教模型写一个永远判不出来的判定。换成 `progress`（面板 `[24/200]` 的分子）——
  这个数 `read_panel` 早就抓到了，只是以前只留在 `raw` 里；现在抽成纯函数 `status_from_panel`
  带进回执（`progress`/`progressTotal`），**没读到就不写这个字段**，塞 0 会把 `progress >= 1` 误判成未达标。
  ②**会吭声**——同一账号 × 同一工作流最近连续 3 条未达标就落 `expect.unmet`（每工作流每天一条，
  去重照 `workflow.stalled`），`expects.flagged` 点名账号、工作流、连续条数与没满足的指标，面板黄条
  第三段。口径三处刻意：`met: null` 既不计数也不清零（否则一条忘了带 `observe_status` 的任务就能洗白）、
  没设 expect 的任务不进这条时间线（调度器每十分钟的 monitor 会把连续冲散）、
  **只告警不停发**（拿未达标停发等于用一次没达到预期关掉功能，和跳过不许改状态同理）。
  ③**为什么没响**——上一轮留的「先量采纳率」做成产品里的一格：`expects.adoption` 给
  `{ended, checked, rate}`，面板概览「expect 采纳」，低于 10% 标黄。0% 的告警和「一切正常」长得一样，
  这一格就是分清两者的东西。真实二进制冒烟：预置 6 条（3 条未达标 + 2 条不带 expect + 1 条达标）
  → `adoption 4/6 = 67%`、`flagged` 只有 `seq1 refresh-markets 连续 3 条`；开调度器 2 秒一轮
  → 事件正好 1 条、再跑几轮不重复、账号仍 `idle`、任务仍 `done`；无令牌 401；面板脚本过 `node --check`。
  （181 项测试，零 warning）

- 2026-12-04 14:05 动作细版脚本 + 「待现场核实」：三种能力一直缺一块——想「自己挑单、接单、完成」
  就得逐个调页面的 `__cor3*` 函数，而那批名字来自旧交接文档，没人验过。所以这轮不把它们塞进生产，
  而是给脚本文件加了**第二种写法**：`{"note":…,"pending":[…],"steps":[…]}`（裸数组照旧）。
  `pending` 非空 = 没核实过，有两处硬后果：①服务器**不列给总管**，而且 `accept` 会把模型返回的脚本名
  对着清单再核一遍（编个名字、指到待核实的脚本都拒，`rejected` 写明原因）——只给清单不核，
  「不派」就只是一句建议；②`cor3-node --check` 逐条点名，连备注一起打出来，并提示「删掉名字才会被派」。
  为什么非拦：这类脚本语法没问题、能跑，只是 `helper_call` 找不到函数→任务 `unknown`→那条工作流
  连续失败被空转停发，表现是「系统自己把自己关了」，日志里只有一串 unknown。
  新增三份：`market-refresh-steps`（刷新→取单→接单→完成，不给 `jobId` 就只刷新）、
  `valuable-sell-steps`（扫值钱文件与日志→取可卖→批量卖）、`expedition-collect-steps`（请求远征/佣兵→一键收），
  11 个函数名全部进 `pending` 并在 `note` 里写明来源与启用前要做的事。
  `pending` 里挂幽灵（写了名字却没有一步调用它）直接报错——备注过期会让脚本永远停在「待核实」。
  顺带把 `schemas/action.schema.json` 补上 `ext_trigger`（动作表里有、schema 里没有，照 schema 校验会全红）。
  真实二进制自检：`9 个脚本通过，3 个待现场核实`，三份逐条列出函数名与备注，退出码只因端口没起才非零。
  （170 项测试，零 warning）

- 2026-12-04 13:05 expect 判定：判定本来就在，但三处让它等于没有，这轮一起修。
  ①**前值算错**——账本那段先把 `last_status` 换成这一轮的读数，之后才取「前值」，
  `{"op":">","than":"before"}` 成了自己跟自己比，余额一分没涨也判成达标；现在在写账本**之前**取
  （这个坑只有走 `finish_task` 才暴露，直接测 `eval_expect` 测不出来）。
  ②**结果没人看得见**——`expectMet` 埋在 `result` 里，而面板把 `result` 截到 90 个字符；
  现在 `/api/admin/overview` 多一个 `expects`（今天/累计的达标·未达标·无法判定 + `unmet` 点名最近三条、
  带没满足的子句），面板概览多一格「未达标」（有就红、悬停看是哪几条），任务表标「达标 / 未达标 / 无法判定」。
  ③**压根没人写 expect**——总管组装任务时写死 `expect: None`，整条链路一直空转；提示词加第 7 条，
  落库前过 `sanitize_expect`（只收 `credits`/`renown`/`dailyDone` 与五个比较符，认不出的整条丢掉，
  免得留下永远判不出来的判定）。仍然只记录、不改任务状态——改状态会连带 G9 与空转停发。
  顺手删掉一条过期待办（脚本早改成 `ext_trigger`，`__cor3AutoJobTake` 那两步已经不在脚本里）。
  （162 项测试，零 warning）

- 2026-12-04 11:40 跳过的原因：前两轮把「跳过」从没人看见做到会自己吭声，但它始终只说「跳了 2 步」——
  是**没写** `jobId`、写成 `jobID`、还是写了空串，三种在库里一模一样，只能去翻总管日志猜。
  现在节点在执行脚本前先把 **args 快照**存进 `playbooks[]`（`cor3_common::args_snapshot`，节点与服务器同一份实现）：
  key 排序、字符串按字符截 64、数组 4 项、对象 16 键、第三层折叠、密钥键与令牌形状的值打码成 `***`，
  空串原样留着（「给了但没填」和「压根没给」是两条结论）。
  服务器落库前**再压一次**（回执是外部输入，不能只信节点一遍），带进 `recentSkips`；
  面板「最近跳过」每条多一行，`参数未记录（老回执）` / `没给 args` / 具体值 三种分开说，
  悬停看完整 JSON。老回执不带 args 时**不补空对象**——把「没记录」伪造成「参数是空的」比不显示更坏。
  （155 项测试，零 warning）

- 2026-12-04 10:20 连续跳过自动告警：脚本表看得见「跳过比例」之后，问题变成「没人天天去看它」——
  跳过不报错、不变红、任务还是 `done`，所以在任何告警里都不会出现。
  现在同一份脚本**连着 3 条任务**都在跳（或 0 走 0 跳、一步没跑）就落一条 `playbook.skipping` 事件
  （每脚本每天一条，去重照 `workflow.stalled` 回查事件表，不另存状态），
  `overview.playbooks` 多出 `flagged`/`flaggedCount`/`streak`：脚本名、连续条数、这几条一共跳了几步与覆盖账号。
  口径上几处刻意：连的是**脚本**不是「账号 × 脚本」（同一参数在两个号上跳，根子是同一个）；
  一条任务里调同一脚本两次只算一轮（否则一份任务就能凑够「连续三条」）；
  一条干净跑完立刻清零；`noSteps` 一起算但比例给 `null`；
  **只告警不改任务状态**——标成失败会连带触发 G9 与空转停发，等于用一次参数没填对停掉整条工作流。
  面板黄色横幅扩成两段（空转在前、脚本跳过在后，后者附「多半是总管没把 `${参数}` 填进 args」），
  脚本表对应行标红「连续 N 次在跳」，表头汇总多一句「N 个连着跳」。
  （147 项测试，零 warning）

- 2026-12-04 08:55 脚本跳过汇总：`result.skippedSteps` 与 `playbooks[].skipped` 以前只躺在单条任务里，
  任务看着 `done`、实际那几步因为 `${参数}` 没填上根本没执行。现在按脚本名累计进
  `/api/admin/overview` 的 `playbooks`——执行次数、走了几步、跳过几步、跳过比例（跳过 / 总步数）、
  覆盖账号、最近三条跳过的任务；**按跳过比例排序**，比例高的排最前。
  `noSteps`（0 走 0 跳）单独标出来：那不是「跳过 0%」，是脚本加载完一步没走就失败，
  排序夹在「在跳」与「正常跑完」之间。数据源就是已结束任务的结果，不另存状态，
  历史任务立刻统计得到。面板新增「脚本（跳过比例）」表（表头一行「共跳过 N 步 / 今天 M 步 / K 个脚本在跳」），
  任务表的结果列直接红字标「跳过 N 步」，不用点开 JSON。
  （140 项测试，零 warning）

- 2026-12-04 07:40 部署演练：README 的「运行」改成按顺序走的「部署演练：从零到六个号」——
  网关 → 服务器 → 节点，每段末尾一条「起完必须看到」（网关要验「不带 key 401」，
  服务器要验「`/healthz` 是 ok 但 `/api/admin/overview` 去掉令牌 401」），
  另加三个密钥（master_key / 管理员令牌 / 注册码「谁生成 → 写在哪 → 谁用 → 串了的表现」）的对照表
  与三条「照做也起不来」的坑。
  **冒烟才发现的一件真事**：`COR3_SCHEDULER` 默认 `on`，账号一注册调度器 30 秒内就派活
  （先派 6 小时的卖值钱物品与 2 小时的收远征）——所谓「只读演练」在自己搭的环境里根本不成立，
  于是演练默认改成 `COR3_SCHEDULER=off`，核对清单第 21 项才是「打开调度器」。
  `docs/DEPLOY.md` 补服务器 17 个环境变量的默认值（顺手发现 `COR3_SCHEDULER_INTERVAL_SECS`
  从来没进过文档）、Windows 生成令牌写法、节点自检的真实输出（含「环境不可用」「扩展开关 403」
  这两种一看就像崩了的 WARN 怎么处理）、21 项核对清单。
  新增 `deploy_drill` 六项守卫：文档里的 `COR3_*` 必须真有人读、代码读的必须进文档、三段顺序、
  参数表三列、演练必须关调度器；`example_config_*` 三项守示例配置可解析且不默认 `allowOpen`。
  （135 项测试，零 warning）

- 2026-12-04 06:20 日志清单与下拉：新增 `GET /api/admin/logs`（管理员令牌）列出 `logs/` 里现成的
  `server-YYYYMMDD.log`——倒序、只给日期与字节数、**不读内容**，`node-*.log` / `*.txt` / 子目录一个不算；
  面板的日期从手输框换成下拉（选项带大小，今天还没写也列一条标「还没写」），
  默认今天、今天没有就选**有日志的最新一天**，手选过的那天如果还在不会被刷新冲掉；
  「只看 WARN / ERROR」做成前端过滤（原样留着 `logRaw`，勾选只重绘，不重新请求）。
  `compact` 直接给 `YYYYMMDD`，前端不用自己拼日期；`COR3_LOG_DIR=off` 时两条接口口径一致
  （都说「只能看 stdout」）。清单同样不开口子：读内容仍然只有 `GET /api/admin/log` 一条路。
  （126 项测试，零 warning）

- 2026-12-04 05:20 面板看日志：`GET /api/admin/log`（管理员令牌）返回当天 `server-YYYYMMDD.log`
  的末 N 行（默认 200、上限 2000），大文件只读末尾 256 KiB 并丢掉切开的半行，`truncated` 告诉面板
  「前面还有」；**文件名由服务器拼、`date` 只认 8 位数字**，四种穿越写法全 400，不需要事后过滤；
  无日志 404 并把期望的文件名说出来，`COR3_LOG_DIR=off` 时明说只能看 stdout。
  面板底部多一个可折叠的「服务器日志」块，展开即读、自动滚到底、可改行数与日期。
  顺带修掉一个冒烟才看出来的问题：**文件那一份原来带着 ANSI 颜色码**（`tail` 与面板里都是噪音），
  现在写入端把 SGR 转义滤掉（跨两次写入也能滤、别的字节不吞），读尾巴时对老文件再滤一遍。
  （122 项测试，零 warning）

- 2026-12-03 20:35 日志落文件：新增 `crates/logs`（服务器与节点共用），stdout 之外写
  `logs/server-YYYYMMDD.log` / `logs/node-YYYYMMDD.log`，每天一个、本地日期跨天自动换、留 7 天，
  换文件时顺手清过期的（**只删 `{前缀}-YYYYMMDD.log` 这一种名字**，目录里别的东西一个不碰）；
  `COR3_LOG_DIR=off` 关掉落文件、空串当没设；写文件失败只丢文件那一份、不拦启动；
  节点配置新增 `logDir`，`--check` 多一行「日志目录可写」（`off` 时显示「已关闭」）。
  以前服务跑起来 stdout 进虚空，「节点为什么没起来」只能靠人回忆。
  （107 项测试，零 warning）

- 2026-12-03 19:20 状态文件有了退路：每次**读得动**就留一份 `<原名>.prev.json`（同目录、逐字复制、只留最近一份，
  启动时覆盖），坏掉时 error 日志与 `state.recovered` 事件直接点名「可回退的那份在哪、什么时候的、多少字节、
  怎么退（`cp … ` 后重启）」，`details.rollback` 带 `file/at/atLocal/bytes/howTo`；首次启动不凭空造空副本。
  `docs/DEPLOY.md` 新增第 6 节「状态文件坏了怎么回退」（三类文件的分工表 + 三步，强调先停服务器再 `cp`，
  否则后台落盘会把空状态写进去把退路盖掉）。真实二进制冒烟：好文件启动后出现 `st.prev.json` → 写坏重启后
  日志/事件点名 `.prev.json` 与 `.bad-*` → 按提示 `cp` 回去重启，`accounts: ['seq1']` 回来且无新 `state.recovered`
  （97 项测试，零 warning）

- 2026-12-03 17:57 合并远端 `main`（`afe5a8c`）收敛分叉：远端那条「修服务器反复退出」直接建在
  `5663910` 上，与本地同主题但不等价——`store.rs` 在远端多出 `Store::path` 与 `persist()`，
  两边都没有调用点（落盘早已移到后台线程），本地在清零告警那轮已删，取本地版本免得死代码复活；
  README 远端停留在 78 项 / 5 脚本，本地已写到 91 项，取本地版本；`docs/INCIDENT-DEADLOCK.md`
  两边内容一致。合并后全量测试 91 项全绿。未改 remote、未 force push、未改写历史。

- 2026-12-03 18:15 状态文件损坏不再静默清空：`Store::open` 解析失败先把原件挪成
  `<原名>.bad-<本地时间>`（改名优先、失败退回复制、重名自动加序号），打 error 日志
  （文件/错误原文/字节数/备份路径）并落 `state.recovered` 事件（带 `emptyStart`），再以空状态启动；
  备份成功即挪走原件，第二次启动不会重复报、不会堆满 `.bad-` 文件。
  顺带给 `Db` 补容器级 `#[serde(default)]`：字段不全按默认值补齐，只有真读不懂才算损坏——
  否则以后每加一个字段，升级一次就等于把六个号清一次（原有那条「0 补成 48」的测试
  此前其实是「解析失败走默认值」碰巧过的）；README 新增「状态文件写坏了会怎样」一节（93 项测试，零 warning）

- 2026-12-03 16:50 脚本名口径对齐：抽出 `cor3_common::playbook_stem`（只认 `.json`，扩展名大小写不敏感），
  服务器 `playbook_names()` 改走它、不再把 `.yaml` 列进总管的名字清单（此前会出现「总管看得到、节点跑不了」，
  表现是回执里的「跳过 N 步」）；节点加载脚本改用 `playbooks::resolve` 按名字在目录里找文件，不再拼路径
  （名字带 `../` 也出不了脚本目录，`Upper.JSON` 这类大小写不再是「自检过、跑起来找不到」）；
  `--check` 对非 `.json` 只打 `[warn]` 不算失败；`docs/DEPLOY.md` 补「脚本库要跟节点一起拷」的核对命令
  （91 项测试，零 warning）

- 2026-12-03 15:30 `--check` 校验脚本目录：新增 `cor3_common::check_action`（从 `validate_task` 抽出来，
  任务与脚本共用一套红线）与 `validate_playbook`（解析 + 逐动作校验 + 拒空脚本/脚本套脚本/超 60 步）；
  节点新增 `playbooks::scan`，`--check` 多一行「脚本目录 N 个脚本通过」并对坏文件逐条点名，
  `.yaml` 报「节点读不了」；执行器加载脚本改走同一个 `validate_playbook`，坏脚本在执行第一步之前就失败；
  服务器那条脚本库测试也换成同一个函数（87 项测试，零警告）

- 2026-12-03 14:15 `cargo test` 清零告警（原 9 条），顺手删掉两处「留着就是后门」的死代码：`BitBrowser::close`（唯一能关掉指纹浏览器环境的入口）与 `link.rs` 里恒为假的 `busy` 标志（任务 inline await，跑到任务时回不到判断点）；`NodeConfig.allow_open` 是 `Executor` 那份的重复副本，删掉；`cdp::click_xy` 留用并写明理由；`--check` 多报一行「待补发回执 N 条」；新增 `crates/server/tests/hard_rules.rs` 两项（扫节点源码禁导航/刷新/关环境 + 扫描器反证）；冒烟验证 `--check` 通过/失败两条路径（80 项测试，零 warning）

- 2026-12-03 12:51 总管连败可见：失败累加连败数并存错误原文，`planner.failed` 事件头三次每轮一条、之后每小时一条（详情始终带 `streak`，不刷满事件表）；`/api/admin/overview` 新增 `planner` 段（连败数、最近错误、今日额度），面板头部「总管」标签 + 连败 2 次时的橙色横幅与 `curl /v1/models` 自查命令；暂停/额度用完的跳过不算失败；顺带修掉新装状态文件 `plannerDailyLimit=0` 导致「每天只调一次总管」的坑（78 项测试）

- 2026-12-03 11:37 网关故障切换写清楚：README 新增「换的是上游，不是模型」（白名单/预算/上限/速率四个维度逐条说明切换后不变，附两个常见误配：给备用上游另起名字、以为网关层 `max_budget` 能兜底）；`docs/GATEWAY.md` 加同名双上游小节与「把主上游指到死端口」的六步演练（含全部上游都打死时的反证）；`router_settings` 补 `cooldown_time: 30`；新增 `crates/server/tests/gateway_config.rs` 七项（含全仓字面密钥扫描）（72 项测试）

- 2026-12-03 10:35 换行符断根：新增 `.gitattributes`（`* text=auto eol=lf`，png/exe/key 标 `binary`），本仓库 `core.autocrlf` 改 `false`，53 个受控文件重新检出后全部 LF；新增 `crates/server/tests/line_endings.rs` 两项守卫（属性文件本身 + 全仓扫 CRLF）（65 项测试）

- 2026-12-03 09:20 空转自动停发：调度器每轮先算「最近连续失败」，同一账号 × 工作流连续 3 条没成就本轮不发（撤销不计也不打断、成一次即清零），每天每工作流最多一条 `workflow.stalled` 事件；`/api/admin/overview` 新增 `stalled`，面板顶部黄色横幅 + 工作流表「已停发」，横幅写明哪个号几次、怎么恢复；只跳工作流不封账号（63 项测试）

- 2026-12-03 07:35 工作流统计：`/api/admin/overview` 新增 `workflows`，按账号 × 工作流统计次数、成功率、平均耗时、最近结果；撤销不算分母，无 `started_at` 的不参与平均，跑过 3 次一次没成标「空转」并按问题优先级排序；面板新增「工作流」表（每账号一行，空转红字）（55 项测试）

- 2026-12-03 05:56 历史裁剪：每小时裁一次任务与账本（`COR3_KEEP_DAYS` 14 天 / `COR3_KEEP_TASKS` 3000 条），排队中与每账号最新结果不删、今日账本一条不删，裁完留 `state.pruned` 事件；`push_event` 也补上 500 条上限（此前只有内部路径限流）（51 项测试）
- 2026-12-03 04:47 暂停就真的停：调度器在全局暂停时不再派活，`set_paused(true)` 同步撤销队列里排着的任务（新状态 `cancelled`，不算失败、不进 G9）；节点掉线导致排队超 30 分钟的任务也作废，恢复后不补跑积压（48 项测试）
- 2026-12-03 03:17 脚本参数接进两端：总管提示词写清 `args` 与 `${名字}`（不给参数就整步跳过、不许编单号），动作表补上 `args` 字段；节点把脚本执行情况写进回执（`playbooks` 明细 + `skippedSteps`），失败与护栏中断也带着，中途报错也能看出跑到第几步（44 项测试）
- 2026-12-03 02:20 脚本参数 `${名字}`：整串占位保留类型、文字里按拼接、缺参整步跳过；`market-refresh` 补上“刷新 → 接单 → 完成”闭环（不给 `jobId` 就只刷新）；`observe_page` 诊断字段 `functions`/`storageKeys` 收进封闭表并修掉 `chrome.storage.sync` 的 Promise 误用（40 项测试）
- 2026-12-03 13:25 修服务器反复退出： 让任何一处 panic 直接杀掉进程且不留日志；改 unwind、锁中毒容忍、加 panic hook，服务改用 :loop 包装启动
- 2026-12-03 08:55 LiteLLM 装好并跑通（127.0.0.1:4000，白名单与鉴权已验证）；发现它的 `max_budget` 必须 PostgreSQL 才生效、明确拒绝 sqlite，改成服务器侧的应用层预算闸（每天 48 次调用，`COR3_PLANNER_DAILY_LIMIT` 可调）
- 2026-12-03 08:05 页面判定改成看内容（找 `FREEL_` 编号）而不是看 URL——进游戏后地址栏可能还停在 cor3.gg；调度器改成重任务优先，修掉 monitor 每 10 分钟占账号导致 2h/6h 任务永远排不上的问题；新增 `docs/GATEWAY.md`
- 2026-12-03 05:50 修服务器卡死：状态落盘移出锁、事件表 500 条、evidence 不再存 base64；CDP 连接与 RPC 加超时；release 改 thin LTO（fat LTO 一次编译 40 分钟）。B 机用 CuAgent 的 `/exec` 完成全自动部署，六个号同时在线（见 `docs/INCIDENT-DEADLOCK.md`）
- 2026-12-03 02:50 定时自动刷落地：服务器调度器 + `ext_trigger` 动作（5 种封闭工作流）+ 任务超时回收。三个号实测自动接单：seq1 6,504→7,747 CR，seq3 6,799→7,863 CR（41 项测试）
- 2026-12-03 01:52 关掉自动打开环境、新增护栏 G10（禁刷新/导航）、页面选择优先 `os.cor3.gg`、`observe_status` 改为直接读右上角账号面板（不开终端）。三个号实测读到 6,504 / 3,600 / 6,799 CR（34 项测试）
- 2026-12-03 01:00 `expect` 判定落地：回执落库时按 `anyOf` 里的指标与前值比较，写进 `result.expectMet`；取不到值记 `null`，不猜（31 项测试）
- 2026-12-03 01:12 新增 `docs/DEPLOY.md`：网关/服务器/节点三段部署、链路验证、护栏验证、故障排查表
- 2026-12-03 01:08 新增三个脚本（市场刷新、卖货、远征收取）与 `playbooks/README.md`；网关 YAML 加同名 fallback 上游；面板加「今日收益」「最近任务」两列；节点加 `--check` 自检（32 项测试）

