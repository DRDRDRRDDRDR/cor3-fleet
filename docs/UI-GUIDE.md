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

## seq2 的系统版本升级（3.01 → 3.02）

背景：市场要求 3.02，seq2 停在 3.01，连单都接不了。升法见
`03-GAME-DOMAIN-KNOWLEDGE.md`：游戏内 CORIE Browser 访问 `coretech.corie`，
装 CST-HR23 Rev.B 的 v.1.16.05 固件。

**已验证的部分**（只读）：
1. `TabBarItem-BROWSER` 存在且可见，点击能打开浏览器；
2. `AddressBarInput` 能聚焦，能用真实键盘输入 `coretech.corie`；
3. 输入过程中页面 URL 保持 `os.cor3.gg`，不产生任何游戏状态变化。

**没验证的部分**（写操作，需要人在旁）：
4. 回车之后会不会真的导航；
5. `coretech.corie` 页面长什么样、固件列表的选择器是什么；
6. 安装固件会不会有二次确认、装完版本号怎么刷新。

**因此没有把升级脚本放进 `playbooks/`。**
`pending` 这个机制只接受 `__cor3*` 函数名（它表达的是「这个扩展函数没核实过」），
表达不了「这个界面流程没验证」——硬塞进去会被 `check_pending` 拒掉。
这份侦察结论放在这里，等人确认第 4–6 步之后再写正式脚本。

## 顺手发现的东西

- 关应用统一用 `close-app-btn`（在应用窗口内部，用 `app.querySelector` 找）。
- 任务栏有个 `TabBarItem-019a0c41-b17f-7abc-1234-567890abcde2`——ID 形式的组件名，
  可能是某个动态安装的应用，没有固定语义名。
- `StashPageTransition` 是隐藏的（`visible: false`），
  说明同名组件确实存在隐藏副本，这就是 `ui_components` 要带 `visible` 的原因。
