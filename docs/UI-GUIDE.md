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

### 推翻的第二件事：版本号不是 3.01/3.02，是 3.104.9

界面上 `UpdaterApplicationVersionTrigger` 显示 **`3.104.9`**，
更新说明标题是 `Update 3.104.9`、日期 `03.11.2026`，
内容是 `Continue Act 3 with "Herald's Trail"`（Quest 305）。

**`3.104.9` 与 `3.01` / `3.02` 不是同一个编号体系。**
前者是游戏客户端版本（COR3 OS 的发行版号），后者是
`localStorage['system-flow-progress']` 里的阶段标记（`sv2.stage=os`）。

**这两个是不同的东西，我之前把它们混成一件事了。**

### 与市场拦截的关系待查

`03-GAME-DOMAIN-KNOWLEDGE.md` 说 seq4/seq6 因为 `systemVersion 3.01 < 3.02` 被市场拒。
但 seq2 现在 Updater 显示 3.104.9 —— 如果那真是 systemVersion，它早该过 3.02 了。

**所以要么：**
- 市场看的是另一个字段（不是 Updater 显示的这个）；
- 要么 `systemVersion` 记在别处，需要通过别的方式读。

**下一步该做的**：直接读 `__cor3SystemVersion` 的真实返回值
（上一轮试过 `helper_call __cor3SystemVersion` 但任务停在 queued，
因为那时 `ext_trigger` 的返回值还没进 result，已在本轮修好）。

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
