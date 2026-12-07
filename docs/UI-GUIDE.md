# 游戏内界面操作手册

> 2026-12-07 在 seq2 真号上只读侦察得到的事实。写下来是因为这些东西光靠读代码看不出来，
> 每一条都是踩过才知道的。**操作前先读一遍，能省几小时。**

## 界面是 DOM，不是 canvas

这是最重要的一条。COR3 的游戏界面**完全没有 canvas**，全部是 DOM 元素。
所以「游戏内点击」不需要真实鼠标、不需要坐标换算、不需要图像识别。

```
canvasCount = 0
clickableCount = 22（桌面上的可点元素）
```

## 用 `data-component-name` 定位，别用坐标或文字

每个界面组件都带一个语义化的 `data-component-name`：

```
TabBarItem-BROWSER      任务栏的浏览器图标
TabBarItem-UPDATER      任务栏的更新器
TabBarItem-TERMINAL     任务栏的终端
close-app-btn           窗口右上角关闭按钮
Application-BROWSER     浏览器应用窗口本体
TopBarAddressBar        浏览器地址栏外层
AddressBarInput         浏览器地址栏输入区
AccountOverview         右上角账号面板
UserIdentityRank        段位显示
CompletionGauge         进度环
```

比坐标稳（不随分辨率变）、比文字稳（不随语言变）。

**先列出来再点**：脚本里用 `observe_page` 的 `ui_components` 字段，
它会返回 `{total, truncated, items:[{name, visible}]}`。真号上实测 seq1 有 76 个组件。

## 点击必须派发完整事件序列

只调 `el.click()` **时灵时不灵**——游戏组件多数监听 pointer/mouse 的按下抬起。

```js
const r = el.getBoundingClientRect();
const x = r.left + r.width / 2, y = r.top + r.height / 2;
const mk = (t) => t.startsWith('pointer')
  ? new PointerEvent(t, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, view: window })
  : new MouseEvent(t, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, view: window });
for (const t of ['pointerdown', 'mousedown', 'pointerup', 'mouseup']) el.dispatchEvent(mk(t));
el.click();
```

`Action::UiClick` 已经内置这套逻辑，脚本里写
`{"do":"ui_click","selector":"[data-component-name=\"TabBarItem-BROWSER\"]"}` 即可。

## 输入框：真实键盘才能驱动，DOM 写入无效

浏览器地址栏 `AddressBarInput` 是个 `div`，里面藏着一个定位在 `-9999px`、`opacity: 0` 的 `<input>`。

**三条死路，都试过了：**

| 方法 | 结果 |
|---|---|
| 原生 setter 写 `input.value` + dispatch `input` 事件 | 隐藏 input 的 value 变了，**显示层（`span.text`）纹丝不动** |
| `document.execCommand('insertText')` | 同上，无效 |
| DOM 派发 `KeyboardEvent` | 无效 |

**唯一有效的办法**是 CDP 的真实键盘事件：

```js
// 逐字符
await send('Input.dispatchKeyEvent', { type: 'keyDown', text: ch, unmodifiedText: ch, key: ch });
await send('Input.dispatchKeyEvent', { type: 'keyUp', key: ch });
```

实测：这样逐字符输入 `coretech.corie` 之后，显示层确实拼出了 `coretech.corie`。
`Action::UiType` 走的就是这条路。

## 地址栏：`CORIE` 能删，是我判断错了两次

> **用户原话（2026-12-07）：**
> 「一开始这个 CORIE 能删掉啊，我进去了」
> 附截图：地址栏干净显示 `https://coretech.corie`，页面已正常加载。

### 我错在哪

**第一次错**：我写「`CORIE` 是删不掉的自带前缀」。
真相：`CORIE` **就是协议前缀**（相当于 `https://`），用退格键能删掉。
用户手动删掉之后直接进了页面。

**第二次错**（更严重）：我把「删不掉」当成实测结论写进了代码注释和文档，
理由是「实测删除键完全没反应」。而真相是——

**`Backspace` 从来没进过 `Action::PRESS_KEYS` 白名单。**

```rust
pub const PRESS_KEYS: [&'static str; 4] = ["Enter", "Tab", "Escape", "Space"];
```

我的脚本**根本没有删除能力**，我却把「工具做不到」写成了「游戏不让做」。
**这是把工具的限制编造成了事实。**

### 落点

- `Backspace` 要加进 `PRESS_KEYS`，让脚本具备清零地址栏的能力
- 写「实测结论」前，先确认**工具真的能做那个动作**
- 工具做不到 ≠ 事情不可能。区分这两者，是这一整类错误的根源

### 当前可用的做法

地址栏是「协议前缀 + 域名」的结构，用退格清空后重输即可：

```
ui_click  → AddressBarInput
ui_press_key Backspace × N   （清空，N 要够大）
ui_type   → coretech.corie
ui_press_key Enter
```

⚠ 但 `Enter` 会真的导航，属写操作，需要人在旁或明确授权。

### 残留拼接的实测真相（2026-12-07 补）

上面那句「接受残留拼接」写得太轻描淡写了。实测下来它不是一个可接受的瑕疵，
而是**这条路走不通**：

用 `addressbar` 观察字段在 seq2 上读到的真实值：

```json
{"present":true,"visible":true,
 "shown":"CORIEcoretech.corie",
 "inputValue":"",
 "barPresent":true,
 "url":"https://os.cor3.gg/"}
```

三条都很关键：

1. **`shown` 是 `CORIEcoretech.corie`。** `CORIE` 是地址栏自带的固定前缀，
   删不掉，输入的内容接在它后面。回车会去 `CORIEcoretech.corie` —— 一个不存在的地址。
2. **`inputValue` 是空串，而 `shown` 有内容。** 说明显示层与隐藏 input **不同步**。
   UI-GUIDE 早先记过「DOM 写 value 显示层纹丝不动」，现在反过来也成立：
   真实键盘输入只更新了显示层，隐藏 input 仍是空的。
   那么「回车时浏览器到底取哪个值」是未定义的——两种可能都不对。
3. `url` 仍是 `os.cor3.gg`，说明整个过程没有产生导航。

**结论：不要用「输入地址栏 + 回车」这条路。**
在 `CORIE` 前缀可清除之前，这条路每个方向都堵着：
清不掉前缀、显示层与 input 不同步、回车行为未定义。

**可行的替代方向**（都还没验证，按可行性排）：

- 浏览器里有**书签/快捷方式**列表：截图里看到 `Astroscop 档案馆`、`Private Club PMC`、
  `CORIE 系统`、`无线记忆` 等条目。如果 `coretech.corie` 在其中，**直接点**就绕开了地址栏。
  （`ui_components` 在浏览器打开时共 89 个组件，但没找到 Bookmark 类的语义名——
  这些条目可能是纯 DOM 结构、没有 `data-component-name`，需要另找定位方式。）
- 先点地址栏已有内容、看是否能全选替换（`ui_press_key` 目前只有 Enter/Tab/Escape/Space）。
- 用浏览器历史返回（`TopBarHistoryNavigateButtons` 存在）。

### 书签这条路也验证过了：走不通（2026-12-07）

用 `observe_page` 的 `text` 字段把浏览器打开后的整页文本读出来，书签只有 **5 条**：

| 显示名 | 地址 |
|---|---|
| Astrocrop 档案馆 | `https://archive.corie/main` |
| 胡桃夹子论坛 | `https://forum.corie/main` |
| Private Club PMC | `https://private-club.pmc.corie` |
| CORIE 系统 | `https://welcome.corie` |
| 无限记忆 | `https://infinite_memory.corie/main` |

**`coretech.corie` 不在里面。**

而且这 5 条在 `ui_components` 的 89 个组件里**没有 `data-component-name`** ——
只有外层容器 `browser-app-right-side`。所以就算其中某条是目标，也得靠
`ui_click` 的 `text` 参数按文字点，而文字是中文显示名、随语言变，不稳定。

**结论：书签这条路也断了。** 现在两条已知的路都不通：

1. 地址栏输入 —— `CORIE` 前缀删不掉，显示层与 input 不同步；
2. 书签点击 —— 目标不在书签里。

**还没试的方向**：

- 书签列表里有没有「添加/编辑」入口能手工加一条？（若能量产，一次加、长期用）
- `welcome.corie` 或 `CORIE 系统` 页面里有没有指向 `coretech.corie` 的链接？
- 浏览器的历史记录（`TopBarHistoryNavigateButtons`）里有没有人访问过？

### ✅ 上面整个「走不通」的排查，根因是域名拼错了（2026-12-07 核对）

回头查 wiki 原文才发现：**域名是 `coretech.corie`，不是 `corietech.corie`。**

core + tech，不是 corie + tech。全仓库原来 26 处全拼错。

这一条解释了此前所有「怎么走都不通」：不是路选错了，是**目标地址本身就打不开**。
书签里当然没有它 —— 一个拼错的域名不会出现在任何人的书签里。

**教训写在最前面**：我上一轮的判断是「这个域名没有出处，攻略可能记错了」，
而真相是**出处一直都在，是我照着错拼去找，搜不到就误以为没有**。
**搜不到不等于不存在，可能只是拼错了。**

所以下面这些「还没试的方向」的优先级要重排：真正的第一步不是换路径，
是**用正确域名 `coretech.corie` 再走一次地址栏**。

前缀问题依然在（`CORIE` 删不掉、显示层与 input 不同步），
但性质变了：目标域名现在是对的，只要能把前缀清掉，路就通。
反过来，若前缀确实清不掉，那才需要回到「书签/历史」这些替代路径。

## 回车提交还没验证

输入完 URL 之后需要回车才会导航。`Action::UiPressKey` 支持 `Enter`，
但**「回车之后发生什么」没有在真号上验证过**——那是写操作。

## seq2 为什么没进服务器列表：NETWORK_MAP 被锁住（2026-12-08 定论）

**根因确定：`TabBarItem-NETWORK_MAP` 在 seq2 上是锁住的，点不动。
不是界面卡加载，不是版本号，不是等级，也不是 coretech 那条线。**

### 决定性证据：三号任务栏逐项锁定状态

新加只读字段 `taskbar`（`{"do":"observe_page","fields":["taskbar"]}`），
逐项报告每个任务栏项的 `lockInside` / `lockNearby`。
**这个字段是必须的** —— `ui_components` 按名字去重，seq2 上
`TabBarItem-NETWORK_MAP visible=true` 看着完全正常，点下去毫无反应，
而锁是独立 DOM 节点，`ui_components` 一个字都不说。

| 号 | 等级 / 进度 | `__cor3SystemVersion` | NETWORK_MAP 锁定 | ServerTypeMap |
|---|---|---|---|---|
| seq1 | PATHFINDER · 111/200 | 3.02 | **未锁** | 6 个服务器 |
| seq2 | FOUNDATION · **0/200** | **3.01** | **锁住（lockIn=True lockNear=True）** | **键不存在** |
| seq3 | FOUNDATION · 132/200 | 3.02 | **未锁** | 6 个服务器 |

截图：`data/evidence/2026-12-08/shot-seq2-183211.png`（seq2 桌面，任务栏第 4 个图标带锁）

seq1 原始输出（节选）：
```
TabBarItem-NETWORK_MAP    vis=True  lockIn=False lockNear=False
TabBarItem-EXPEDITIONS    vis=True  lockIn=True  lockNear=True
```
seq2 原始输出（节选）：
```
TabBarItem-NETWORK_MAP    vis=True  lockIn=True  lockNear=True   ← 就是它
TabBarItem-EXPEDITIONS    vis=True  lockIn=True  lockNear=True
```

### 三条被推翻的解释

**一、不是「等级不够」。**
seq3 是 `FOUNDATION 132/200`，seq2 是 `FOUNDATION 0/200`，
**同一个等级、同样的名字**，seq3 的 NETWORK_MAP 未锁、有 6 个服务器。
等级相同而锁定状态不同，等级解释不了。

**二、不是「stage 没过去」。**
三个号的 `system-flow-progress` **内容完全一致**：
```json
{"sv2":{"stage":"os","completed":false,"updatedAt":"..."}}
```
只有时间戳不同（seq1 `11-10T09:23:33`、seq2 `11-09T15:26:16`、seq3 `11-09T15:26:22`）。
同一份 progress，两种锁定状态。

**三、不是「systemVersion 3.01」。**
3.01 与 3.02 确实和锁状态同向（seq2 唯一 3.01、唯一锁住），
但这是**相关性不是因果**：`__cor3SystemVersion` 是随主线推进一起变的，
它自己不是开关。真正的开关见下一节。

### 官方 wiki 怎么说（已上网核对，不靠记忆）

`3ncy/cor3` 仓库 `hints.md` 原文，Network Map 的解锁提示：

> **New program available: Network Map.**
> It visually displays nearby servers and allows route construction between them.
> ...
> *After talking to [Aurana] and unlocking the Network Map tool.*

所以 **Network Map 是「与 Aurana 对话后解锁的工具」**，
不是一个靠等级、名望或版本号自动打开的开关。
这解释了全部现象：seq1/seq3 走完了那段对话，seq2 没有 —— 于是工具一直锁着，
`ServerTypeMap` 也就从来没被拉过一次（它是打开 NETWORK_MAP 之后才拉的数据）。

### 这条对自动化的意义

**seq2 缺的不是「点一下就好」，是缺一段剧情对话。**
主线脚本要推进 seq2，入口是 **Messenger 里与 Aurana 的对话**，不是 NETWORK_MAP。
NETWORK_MAP 锁着是**症状**，不是原因。

**不要再做的事**：
- ❌ 反复点 `TabBarItem-NETWORK_MAP` —— 它锁着，点多少次都不会开
- ❌ 调 `systemVersion` —— 它是随主线推进的结果，不是开关
- ❌ 按等级/名望去推断解锁 —— seq3 同等级、已解锁，反证成立

## 解锁 NETWORK_MAP 差哪一步：对话停在 `10.11` 的「Will do」（2026-12-08 逐条对照）

### 两侧对话的差异（只读，逐条比对）

| | seq2（锁着） | seq1（已解锁） |
|---|---|---|
| 最后一条玩家消息 | **`Will do, thank you for your help.`** `10.11.2026` | 同一条 + 后续全部 |
| 之后有没有 Aurana 回复 | **没有** | 有，`18.11.2026` 起一大段 |
| 侧栏最后一条摘要 | `Will do, thank you for your help.` `19.11.2026` | `Once you've connected to the target server...` `13h` |
| 对话条数 | 到 `10.11` 为止 | 多出 `18.11` 与 `13h` 两批 |
| 组件 `DialogCardCDecision` | **没有** | **有** |
| 组件 `MessageTemplates*` | **没有** | **有**（`Title` / `List` / `Item`） |
| 组件 `ChamferedButton*` | **没有** | **有** |

截图：seq2 `data/evidence/2026-12-08/opt2-seq2-191831.png`
seq1 `data/evidence/2026-12-08/msg3-seq1-191451.png`

**注意侧栏日期与对话内容不一致**：seq2 侧栏摘要写 `19.11.2026`，
点进去对话正文却停在 `10.11.2026`。日期是「最后活跃时间」，不是「最后一条已读消息」。

### 那条解锁消息的原文（seq1，`18.11.2026`）

> **Actually! Let me show you something.** We have been developing that for you
> to use for a bit. ... **I'm adding a NETWORK MAP to your system.**
> It's a new feature that helps you navigate all the servers you will find.

**这就是开关本身**：不是等级、不是版本号、不是点 NETWORK_MAP 图标，
是 **Aurana 在对话里把工具发给你**。

### 为什么 seq2 推不动这一步

seq2 的 `10.11.2026` 停在 Aurana 这段要求上：

> Go through all the files as thoroughly as possible,
> **find his profile in the DATABASE**, and **check the link he left in one of the screenshots**.
> **Please contact me after you do all that.** I'll be waiting.

三件事，一件都没做。于是 Aurana 不会发下一条，NETWORK_MAP 永远不出现。

**`PERSON` 命令在哪 —— 这是最容易走错的地方（已上网核对 wiki 原文）：**

> New files have been added to the Chris_Tong_Intel folder — review their contents.
> Also, **locate Chris Tong's profile using the Database in Messenger.**
> Use the command: `PERSON Chris Tong`.
> After chatting with [Aurana] for the first time after disembarking from the ship.
> **The actual command is `PERSON Christopher Tong`.**

**`PERSON` 属于 Messenger 里的「DATABASE」对话（`CORIE 数据库` 那个机器人），不是终端。**

实测反证：seq2 的终端 `help` 列出的可用命令是
`help` / `my ID` / `clear` / `sysinfo` / `scan` / `scp` / `connect` / `reboot` / `restore`
—— **里面没有 `PERSON`**。截图 `data/evidence/2026-12-08/term-seq2-193450.png`。

所以顺序是：

| # | 做什么 | 在哪 |
|---|---|---|
| 1 | 读完 `Chris_Tong_Intel` 里的全部文件 | 桌面文件夹 |
| 2 | `PERSON Christopher Tong` 查档案 | **Messenger → CORIE 数据库**（不是终端） |
| 3 | 看截图里那个链接（指向一个坏掉的服务器） | 文件里的截图 |
| 4 | 回 Aurana 说做完了 | Messenger → Aurana |
| 5 | Aurana 发 NETWORK_MAP，工具解锁 | —— |

### 四个新的操作坑（本轮实测踩到）

**一、`open_app` 按 `body.innerText` 找文字，认不出英文应用名。**
`{"do":"app_open","app":"TERMINAL"}` 报 `桌面上找不到应用 TERMINAL：{"ok":false,"reason":"not-found"}`。
终端在界面上显示的是中文「终端」，`innerText` 里没有 `TERMINAL` 这个词。
**正确做法：`ui_click` + `[data-component-name="TabBarItem-TERMINAL"]`。**

**二、`ui_click` 给 `text` 点 Messenger 侧栏也会 not-found。**
侧栏是 `DialogCard` 结构，没有可直接点中的文字节点。
失败会被计 `unknown`，**连几次就把账号推进 `blocked`**（本轮 seq2 被推进两次）。
**正确做法：用组件选择器，或先 `observe_page` 拿到真实结构再决定。**

**三、`ui_components` 会截断，且按名字去重。**
seq2 的 `total=121` 但 `items` 只有 120（`truncated=true`）；
浏览器与 Updater 开着时，前 40 个名额被它们占掉，**Messenger 组件会被挤出可见范围**。
我一度因此误判「seq2 没有 Messenger 组件」。
**判据：读组件前先关掉无关窗口；看到 `truncated=true` 就不要断言「这个组件不存在」。**

**四、桌面文件夹必须双击才打开，而两条 `ui_click` 拼不出双击。**
写成两条动作时，中间隔着一次 CDP 往返（几十到几百毫秒），
**浏览器不认这是双击**，只当成两次单击 —— 结果是文件夹被选中（蓝色高亮）、界面完全没动。
截图 `data/evidence/2026-12-08/dbl-seq2-200023.png` 就是这个状态。

**正确做法：`ui_click` 加 `count`，在同一个 JS 执行里连派发**（`count` 上限 3）：

```json
{"do":"ui_click","text":"Chris_Tong_Intel","count":2}
```

两次点击之间由脚本自己控制，浏览器才认这是双击；
`count > 1` 时还会额外补一个 `dblclick`（有些组件只监听它）。
实测：`count:2` 后目录窗口立刻打开，两件事都验证过 ——
双击「废纸篓」弹出废纸篓窗口、双击 `Chris_Tong_Intel` 弹出文件列表。

**顺带一条**：动作签名里带上 `count`。
不带的话 G6「同一动作重复」会把「双击打开文件夹」当成重复点击同一处，第 6 次就拦下来。

### seq2 的 `Chris_Tong_Intel` 到底缺什么：文件不缺，事没做完

**结论：seq2 与 seq1 的这个文件夹内容完全一致，都是两个文件。**

| 文件 | seq2 | seq1 |
|---|---|---|
| `Dossier C.S. Tong.png` | ✅ | ✅ |
| `Forum_Screenshot.png` | ✅ | ✅ |

截图：seq2 `data/evidence/2026-12-08/dbl4-seq2-204210.png`；
seq1 `data/evidence/2026-12-08/intel-seq1-204314.png`。

**所以「文件不全」这条排除了。** 差的是后面两步：读没读、以及回话。

两个文件的实际内容（本轮已在 seq2 上逐个打开确认）：

**一、`Dossier C.S. Tong.png`** —— 标题 `SUBJECT PROFILE: C.S. TONG`，
正文含 `Christopher Selm Tong` / `Hxni-S engineer` / `Current Assignment: RM7NODE-07`，
末尾有 `Intel suggestion: Approach on the basis of professional courtesy or common hobby.`
截图 `data/evidence/2026-12-08/img2-seq2-204535.png`。

**二、`Forum_Screenshot.png`** —— 是一张论坛截图，
帖子标题 `New design - KRVA BB`，用户在 `CiTo16` 名下发布，
高亮处写着：

> **`Try copying this link to a browser, we had no time to check it.`**
> **`https://cito16-storage.corie`**

截图 `data/evidence/2026-12-08/img3-seq2-204649.png`。

**这就对上了 Aurana 说的三件事**：

| Aurana 的要求 | 具体是什么 | seq2 状态 |
|---|---|---|
| review their contents | 读那两张图 | 本轮已读 |
| find his profile in the DATABASE | Messenger → `CORIE 数据库` → `PERSON Christopher Tong` | **未做** |
| check the link he left in one of the screenshots | `https://cito16-storage.corie` | **未做** |

**旁证**：seq1 的浏览器站点列表里已经有 `CiTo16 Drone Files` / `https://cito16-storage.corie`
这一项，seq2 的没有。也就是说 seq1 **真的打开过那个链接**，seq2 没有 ——
这不是「界面差异」，是「这件事没做过」。

**下一步（要写操作，先确认再动）**：
`PERSON Christopher Tong` 要发进 Messenger 的 `CORIE 数据库` 对话，
`https://cito16-storage.corie` 要用游戏内浏览器打开。
两条都是**会改剧情状态**的动作，不是只读侦察。

### 补查：coretech.corie/expertise 不是根因

seq2 的浏览器停在 `https://coretech.corie/expertise`，
页面是「CORE3 / 专业领域 / **选择用户**：基础研究 / 应用科学 / 空间技术」，
**三个选项都没选中**，右上角是「**登录**」按钮（说明该站未登录）。

截图：`data/evidence/2026-12-08/exp-seq2-174524.png`

**一度以为这是根因，但对照推翻了它：**

| 号 | 浏览器地址栏 | ServerTypeMap |
|---|---|---|
| seq1 | `CORIE`（空白，从没导航过） | **6 个服务器** |
| seq2 | `https://coretech.corie/expertise` | **键不存在** |

**seq1 从没去过 coretech.corie，照样有 6 个服务器、version 3.02。**
seq1 的截图：`data/evidence/2026-12-08/exp-seq1-174608.png`

所以「coretech 选专业领域」**不是进服务器列表的前置**。
seq2 停在那页是**之前操作留下的残留**，与市场问题无关。

**这条对照的价值**：它排除了一条看起来很像的岔路。
如果不做这个对照，很可能就去点那三个选项了 —— 而那是写操作，
且选错可能影响后续主线，却对真正的问题毫无帮助。

### 侦察方法

seq2 与 seq1 各截图一次 + 读 `ui_components` + 读 `versions`。**全程只读，没点任何按钮。**

- seq2 截图：`data/evidence/2026-12-08/ui-seq2-171726.png`
- seq1 截图：`data/evidence/2026-12-08/ui-seq1-171759.png`

### 界面本身是「正常」的，不是卡加载

seq2 的桌面完整渲染：余额 3,600 CR、进度 `[0/200]`、段位 FOUNDATION、
任务栏 12 项齐全（BROWSER / RADIO / WEATHER / NETWORK_MAP / CODEX /
DISK_READER / MESSENGER / UPDATER / NOTEBOOK / TERMINAL / EXPEDITIONS + 1 个 ID 项）。

**没有任何「加载中」「错误」「重连」的痕迹。** 所以不是网络卡住、不是页面没渲染。

### 组件对比：seq2 多的全是窗口，少的是三项 UI 状态

| 方向 | 内容 |
|---|---|
| seq2 有 · seq1 无（46 项） | 全是 `Application-BROWSER` / `Application-UPDATER` / `PatchNote*` —— 就是「浏览器 + Updater 窗口开着」 |
| seq1 有 · seq2 无（4 项） | `ShortcutIndicatorContentUpdated` / `TabBarItemIsCountMessenger` / `TabBarItemDecision` / `InfoTooltipText` |

**关键否定**：`TabBarItemDecision` 只有 seq1 有，**seq3 也没有** ——
而 seq3 的 `ServerTypeMap` 有 6 个服务器、systemVersion 是 3.02。
所以**它不可能是进服务器列表的必要条件**，只是个临时 UI 状态。

### 真正的差异在数据层，不在界面

| 项 | seq1 | seq2 | seq3 |
|---|---|---|---|
| `__cor3ServerTypeMap` | 6 个服务器 | **键不存在** | 6 个服务器 |
| `__cor3LastMarketId` | 有 | **无** | 有 |
| 市场函数（`__cor3RefreshMarket` 等） | 有 | **有** | 有 |

**seq2 的市场函数全都在**（`__cor3RefreshAllMarketsSequential`、`__cor3RequestMarket`、
`__cor3IsMarketUnreachable` 等 23 个），说明扩展加载正常。

**缺的是数据：`__cor3ServerTypeMap` 这个键在 `window` 上根本不存在。**

### 结论：这不是「界面要人点一下」的问题

三条判断依据：

1. **界面完整**：没有加载层、没有错误提示、没有重连按钮
2. **扩展完整**：市场函数 23 个全在
3. **只缺数据**：`ServerTypeMap` 与 `LastMarketId` 两个键不存在

`ServerTypeMap` 是**从服务器拉回来的数据**（6 个 CEDRT 服务器的名字与防御率），
不是本地算出来的。它不存在说明 **seq2 从未成功完成过一次「拉取服务器列表」的请求**。

### 为什么可能一直失败

seq2 的 `system-flow-progress` 是：

```json
{"sv2":{"stage":"os","completed":false,"updatedAt":"2026-11-09T15:26:16.343Z"}}
```

`updatedAt` 停在 **2026-11-09**，而 seq3 是同时刻（`15:26:22`，晚 6 秒）但 seq3 已经升到 3.02。
**说明 11-09 那天三个号一起走到这一步，seq3 过去了，seq2 没有。**

### 下一步该试什么（2026-12-08 已定论，此处只留结论）

**结论：seq2 的 NETWORK_MAP 是锁住的，缺一段与 Aurana 的剧情对话。**
入口在 **Messenger**，不在 NETWORK_MAP 本身。见本节开头「NETWORK_MAP 被锁住」。

沿途踩到并修掉的两个真 bug：

| 问题 | 表现 | 现在 |
|---|---|---|
| `app_close` 只派发 `Escape`、**完全忽略 `app` 参数**、不回读 | 报 `done`，窗口还在；后续点击落在被遮住区域，画面不动而任务报成功 | 按 `Application-<APP>` 找窗口 → 点 `close-app-btn` → **回读确认窗口真没了才报成功** |
| 白名单改了代码不生效 | 补了 `UPDATER`/`NETWORK_MAP`、重建二进制、重启，仍报「应用不在允许列表」 | 服务器读的是 `data/cor3-state.json` 里**已落盘**的 policy；用 `PUT /api/admin/policies` 热更新 |

**已排除的方向**：

- ❌ **点 coretech.corie 的三个专业领域** —— seq1 从没去过那页，照样有 6 个服务器。
  那三个选项选错可能影响后续主线，却对真正的问题毫无帮助（见「补查」）
- ❌ **按等级/名望推断解锁** —— seq3 同是 `FOUNDATION`，132/200，NETWORK_MAP 未锁。
- ❌ **按 `system-flow-progress` 的 stage 推断** —— 三个号内容完全一致，只有时间戳不同。
- ❌ 调 `systemVersion` —— 它是随主线推进的结果，不是开关
- ❌ 用 `helper_call __cor3ServerTypeMap` 读 —— 它是值不是函数，
  会抛错并被计成 `unknown`，连几次把账号推进 `blocked`（我这次就把好的 seq1/seq3 推进去了）
- ❌ 反复点 `TabBarItem-NETWORK_MAP` —— 锁着，点多少次都不会开

## seq2 接不了单的真因：ServerTypeMap 是空的（2026-12-08 决定性实测）

**这一节回答了「seq2 到底缺什么」，结论与 systemVersion 的关系需要重新理解。**

### 三号横向对比

读法：`{"do":"observe_page","fields":["versions"]}`
（`versions` 字段会读版本号 + 市场可用性标志，都是**值不是函数**，不能用 `helper_call`）

| 项 | seq1 | seq2 | seq3 |
|---|---|---|---|
| `__cor3SystemVersion` | 3.02 | **3.01** | 3.02 |
| `__cor3ServerTypeMap` | **6 个服务器** | **键不存在** | **6 个服务器** |
| `__cor3LastMarketId` | 有 | **无** | 有 |
| `progress` | 111/200 | **0/200** | 126/200 |
| CR | 23,812 | 3,600 | 28,476 |

`ServerTypeMap` 的 6 个条目（seq1 与 seq3 完全相同）：

```
Home Server            Home
RM7-E1L3               CEDRT public   defence 5
RM7-E1L5               CEDRT public   defence 5
RM7-E1SCP              CEDRT private  defence 12
RM7-N2ECP              CEDRT private  defence 12
RM7-E1L2CT             CEDRT private  defence 7
```

### 结论：seq2 根本没进过服务器列表

`__cor3ServerTypeMap` 在 seq2 上**连这个键都不存在**（不是 `false`、不是空对象）。

`03-GAME-DOMAIN-KNOWLEDGE.md` 早记过这个判据：

> `__cor3ServerTypeMap`（false 表示没进服务器列表）

**seq2 比 false 更彻底 —— 它从没成功加载过服务器列表。**

### 这对「systemVersion 3.01」意味着什么

两种可能，**目前无法区分**：

1. `systemVersion 3.01` 是**原因**：版本不够 → 进不了服务器列表 → 市场不存在
2. `systemVersion 3.01` 是**结果**：没进过服务器列表 → 相关模块未初始化 → 版本号停在 3.01

**第三种可能更值得怀疑**：`progress 0/200` 与 `systemVersion 3.01` 同时出现，
而 seq1/seq3 都是「progress 100+ 且 version 3.02」。
三个号唯一确定的结构性差异是 —— **seq2 从没走出过 os 阶段的第一步**。

### 因此「升级 systemVersion」可能是个伪命题

如果真正该做的是「让 seq2 进入服务器列表」，那 `systemVersion` 会自动跟着变。
反过来只调版本号而 ServerTypeMap 仍为空，市场照样不存在。

**建议的下一步（按可行性）**：

1. **看 seq2 现在停在哪个界面** —— 截图 + `text`，判断是卡在加载、还是需要点某个入口
2. **对比 seq1/seq3 进入服务器列表做了什么** —— 它们的 `progress` 已经不是 0，
   说明走过这条路的早期步骤
3. **不要再去调 systemVersion** —— 没有任何证据表明它是可独立调节的

### 顺带记一条硬教训

`helper_call __cor3ServerTypeMap` 会报 `TypeError: ... is not a function`，
而且**这个错误会被计成 `unknown`**，连几次就把账号推进 `blocked`。

我这次读三个号全报这个错，把 seq1/seq3 也推进了 blocked —— 本来它们是好的。
**读值一律走 `observe_page` 的 `versions` 类字段，不要用 `helper_call`。**

## 版本号：三个不同的字段（2026-12-08 决定性实测）

**这一节解开了「市场按什么判断版本」的疑问。**

### 实测方法

新增 `observe_page` 的 `versions` 字段：遍历 `window` 上名字带 `cor3` + `version|patch` 的键，
函数就调一次、非函数原样取出；再扫 `localStorage` 里键名带 `version|patch|system` 的项；
最后读 Updater 界面上显示的那个版本号。

### 三个号的结果

| 号 | `__cor3SystemVersion` | `__cor3PatchVersion` | `__cor3WebVersion` | Updater 显示 |
|---|---|---|---|---|
| seq1 | **3.02** | 3.104.9 | v1.25.85 | 3.104.9 |
| seq2 | **3.01** | 3.104.9 | v1.25.85 | 3.104.9 |
| seq3 | **3.02** | 3.104.9 | v1.25.85 | 3.104.9 |

### 结论

**三个字段是三个不同的东西：**

| 字段 | 含义 | 三个号是否一致 |
|---|---|---|
| `__cor3SystemVersion` | **COR3 OS 版本**，市场按它判断 | **否** —— seq2 是 3.01，另两个 3.02 |
| `__cor3PatchVersion` | 补丁/发行版号，**Updater 显示的就是它** | 是，都是 3.104.9 |
| `__cor3WebVersion` | 网页版本 | 是，都是 v1.25.85 |

**市场要的是 `__cor3SystemVersion >= 3.02`。seq2 是 3.01，所以接不了单。**
另外两个字段三个号完全相同，与拦截无关。

### 我上一轮判断错在哪

上一轮看 Updater 显示 `3.104.9`，就写下「版本号不是 3.01/3.02，是 3.104.9」，
并推断「市场看的多半是另一个字段」。

**前半句错了**：Updater 显示的是 `patchVersion`，不是 `systemVersion`。
**后半句对了**：市场确实看另一个字段 —— 就是 `__cor3SystemVersion`。

两个字段同时在 `window` 上，我只看了一个（Updater 界面那个）就下了结论。

### 读法（可复制）

```json
{"do":"observe_page","fields":["versions"]}
```

返回：

```json
{"window":{"__cor3WebVersion":"v1.25.85","__cor3SystemVersion":3.01,
           "__cor3PatchVersion":"3.104.9"},
 "storage":{"system-flow-progress":"{\"sv2\":{...}}",
            "iceos-updater-last-read-version":"\"3.104.9\""},
 "meta":{"updaterShown":"3.104.9"}}
```

**注意 `__cor3SystemVersion` 是数字 `3.01`，不是字符串。** 比较时别按字符串比。

### 为什么不能用 `helper_call` 读

`helper_call __cor3WebVersion` 报 `TypeError: window.__cor3WebVersion is not a function`
—— 这三个键**都是值，不是函数**。`helper_call` 只会 `window[fn](...)`，对非函数必然抛错。

必须走 `observe_page` 的 `versions` 字段（它会先 `typeof` 再决定调不调）。

## Updater 应用的真实界面（2026-12-08 实测）

**这一节推翻了我之前两处错误判断，先看结论再看细节。**

### 实测做了什么

在 seq2 真号上：点 `TabBarItem-UPDATER` → 等 2.5 秒 → 读 `ui_components` 与 `text` → 截图。
**全程只读，没点任何确认/执行按钮。**

任务 `upd-probe-1`，4 步全 done。
截图：`data/evidence/2026-12-08/upd-probe-1-163912.png`

### 真实组件清单（29 个 Updater 相关）

```
Application-UPDATER                  应用窗口本体
UpdaterApplication                   窗口容器
UpdaterApplicationTop                顶部条
UpdaterApplicationTopRight           右上角
UpdaterApplicationVersionTrigger     版本下拉（当前 3.104.9）
ChamferedTabs / ChamferedTab         两个 tab：更新历史 / 更新器
UpdaterPatchNote                     更新说明容器
UpdaterPatchNoteContent              说明正文
PatchNoteHeader / Title / Date       标题区
PatchNoteSubtitle                    副标题
PatchNoteTextBlock                   正文段
PatchNoteFeatureBlock                特性块
PatchNoteChangeGroup*                变更分组（Header/Icon/Name/Line）
```

### 推翻的第一件事：Updater 里没有密码输入框

**整页唯一的 Input 是 `AddressBarInput`**，那是背景浏览器留下的，不属于 Updater。
Updater 自身只有一个 `UpdaterApplicationVersionTrigger`（版本下拉）和一个更新说明区。

所以「Aurana 给一个密码，用它打开 Updater 执行更新」这个说法**在本账号上不成立**。
可能是：
- 那个密码用在别处（不是 Updater）；
- 或者这一步已经被游戏改版去掉了；
- 或者只在特定条件下（完成某个前置任务后）Updater 才显示密码框。

**在没有新的现场证据之前，不要照那句攻略去找密码框。**

### 「推翻的第二件事」——这条我判断错了，已更正

我当时写的是「版本号是 3.104.9，不是 3.01/3.02」。

**错在哪**：Updater 显示的是 `__cor3PatchVersion`，不是 `__cor3SystemVersion`。
两个字段同时在 `window` 上 —— 我只看了界面上那个就下了结论。

**实测值（见上一节）**：seq2 的 `__cor3SystemVersion` **确实是 3.01**，
seq1/seq3 是 3.02。所以「seq2 停在 3.01」这个前提是**对的**，
`03-GAME-DOMAIN-KNOWLEDGE.md` 没写错。

**教训**：同一个概念可能有多个字段同时存在，界面显示的那个不一定是你想读的那个。
**先把所有候选字段都列出来对照，再下结论。**

### 已确认可用的组件选择器

| 用途 | 选择器 |
|---|---|
| 打开 Updater | `[data-component-name="TabBarItem-UPDATER"]` |
| 关 Updater | `close-app-btn`（在 `Application-UPDATER` 内部） |
| 版本下拉 | `[data-component-name="UpdaterApplicationVersionTrigger"]` |
| 更新说明正文 | `[data-component-name="UpdaterPatchNoteContent"]` |
| 切 tab | `[data-component-name="ChamferedTab"]`（两个，按顺序） |

## 旧的「输入地址栏升级」路径（已作废）

> 下面这段是 2026-12-07 写的，**已被上面的实测推翻**。
> 保留是因为它记录了「怎么走到错误结论」的过程，对以后判断有参考价值。


## 顺手发现的东西

- 关应用统一用 `close-app-btn`（在应用窗口内部，用 `app.querySelector` 找）。
- 任务栏有个 `TabBarItem-019a0c41-b17f-7abc-1234-567890abcde2`——ID 形式的组件名，
  可能是某个动态安装的应用，没有固定语义名。
- `StashPageTransition` 是隐藏的（`visible: false`），
  说明同名组件确实存在隐藏副本，这就是 `ui_components` 要带 `visible` 的原因。
