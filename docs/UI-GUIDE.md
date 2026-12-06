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

实测：这样逐字符输入 `corietech.corie` 之后，显示层确实拼出了 `corietech.corie`。
`Action::UiType` 走的就是这条路。

## 地址栏清不掉——这是硬限制

`Ctrl+A`、`Backspace`、连按 20 次退格，**显示层完全没反应**。
地址栏只接受字符输入，不处理删除键。

所以脚本不能写「先清空再输入」。要么依赖它初始为空，
要么接受残留拼接（`CORIEcorietech.corie` 这种）。

`Action::PRESS_KEYS` 里因此**不含 Backspace**——放进去只会让人以为能用。

## 回车提交还没验证

输入完 URL 之后需要回车才会导航。`Action::UiPressKey` 支持 `Enter`，
但**「回车之后发生什么」没有在真号上验证过**——那是写操作。

## seq2 的系统版本升级（3.01 → 3.02）

背景：市场要求 3.02，seq2 停在 3.01，连单都接不了。升法见
`03-GAME-DOMAIN-KNOWLEDGE.md`：游戏内 CORIE Browser 访问 `corietech.corie`，
装 CST-HR23 Rev.B 的 v.1.16.05 固件。

**已验证的部分**（只读）：
1. `TabBarItem-BROWSER` 存在且可见，点击能打开浏览器；
2. `AddressBarInput` 能聚焦，能用真实键盘输入 `corietech.corie`；
3. 输入过程中页面 URL 保持 `os.cor3.gg`，不产生任何游戏状态变化。

**没验证的部分**（写操作，需要人在旁）：
4. 回车之后会不会真的导航；
5. `corietech.corie` 页面长什么样、固件列表的选择器是什么；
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
