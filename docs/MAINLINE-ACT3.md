# ACT 3 第一环：从桌面文件到 NETWORK MAP 解锁

2026-12-14 在 seq2 上**全程实测跑通**的一份记录。每一步都有可复现的操作与当场读到的值。
本文只写「怎么做、做到什么算成」，不写推测。没有实测的部分明确标注「未验证」。

结论先行：ACT 3 第一环的完整链路是

```
CODEX 读 Entry 3
  → CORIE 数据库查人，拿到 FREEL 代码
  → 添加联系人
  → 论坛找到 cito16 帖子
  → 浏览器访问 cito16-storage.corie，看到「内部服务器错误」
  → 回报 Aurana
  → 得到 2000 CR，NETWORK MAP 解锁
  → 服务端 systemVersion 3.01 → 3.02
```

---

## 0. 一句话判据

| 阶段 | 判据 | 读法 |
|---|---|---|
| 剧情有没有走到 | `NETWORK_MAP` 的 `lockInside` | `observe_page fields:["taskbar"]` |
| 钱到没到 | 余额 | `observe_status` |
| 版本升没升 | 服务端 `systemVersion` | `GET /api/users/me` |
| 本地缓存同步没 | `window.__cor3SystemVersion` | CDP evaluate |

`lockInside` 从 `true` 变 `false` = 真的解锁了。
`window` 上的版本号可能滞后，**以服务端 `/api/users/me` 为准**。

---

## 1. 桌面文件：双击能打开，此前「别再挖」是错的

旧文档把「桌面文件交互」列进死路，理由是「四种点击方式都打不开」。
真因不是文件打不开，是**没给 `count:2`**。文件夹和图片都是双击才响应。

```
ui_click  text=Chris_Tong_Intel  count=2
```

打开后文件夹里有两个文件：

- `Dossier C.S. Tong.png`
- `Forum_Screenshot.png`

`Dossier C.S. Tong.png` 是人物档案全图，`Forum_Screenshot.png` 是那张带链接的论坛截图。
两者都在 `data/evidence/2026-12-14/` 下有实测截图：`act3-dossier-165611.png`、`act3-forum-shot-162814.png`。

CODEX 会自动收录这些文件，不需要额外下载动作。
实测 CODEX 里出现新分类 `Entry 3: The Way`，5 条目：
`3.1: BACK TO BASICS`、`Dossier C.S.Tong — Text`、`Backstory`、`I Arrived`、`Dossier C.S.Tong`、`Forum screenshot`。

---

## 2. CORIE 数据库：查人的正确命令

输入框是终端式结构，不是普通对话框：

```
TerminalLineWrapper
  └ TerminalLine          role="textbox"
      ├ TerminalLinePrefix  只读，显示 "CORIE 顾问: $"
      └ TerminalLineText    可编辑
      └ TerminalLineBtn     "发送"
```

### 正确命令

```
PERSON Christopher Tong
```

**必须是 `Christopher`，不是 `Chris`。** 用 `Chris` 查不到。
`PERSON Christopher Selm Tong` 也查不到。

### 返回结果

`CORIE 个人档案` 面板，字段实测值：

| 字段 | 值 |
|---|---|
| 全名 | Christopher Tong |
| 性别 | Male |
| 年龄 | 35 |
| 出生 | Jan. 2 2216 |
| 注册 | TEMP, REPNODE-M7 |
| 公司 | CEDRT |
| 职位 | Ring Leader |
| 等级 | Overseer |
| 用户 ID | `FREEL_019D4E49-6FC8` |
| 账户状态 | Active |

### ⚠ 攻略写错了：没有 6 位数字 ID

外部攻略说「用 `PERSON` 查到 6 位 ID，再用 6 位 ID 加联系人」。
**实测不是。** Christopher Tong 的 ID 就是 `FREEL_019D4E49-6FC8`，
格式和玩家自己的 `FREEL_xxxx` 完全一样，而且对所有玩家都是同一个值。

网上资料里记的也是同一串：`User ID | {{019d4e49-6fc8-7556-b967-ea3777ee4708}}`，
并注明「Christopher Tong doesn't have the common 6-digit ID」。

照攻略找 6 位数字会一直查不到，这是**攻略错，不是游戏坏**。

### 请求次数

面板底部显示：

```
请求次数： 3
重置剩余时间： 3h:58m:08s
```

每发一次查询扣一次。实测 seq2 只剩 3～4 次，重置周期约 4 小时。
**拼错一次就白扔一次额度**，所以命令要在本地先确认好再发。

---

## 3. 输入到 CORIE 终端：不要点，直接 ui_type

这是本次最费时间的一处，记清楚。

### 反例：`ui_click` 打输入框

```
ui_click  selector=div[role="textbox"]
```

报错：

```
失败 div[role="textbox"]：被 ClickThroughBlocker 挡住：
鼠标点不到它，会点到别的东西，那样任务会报成功、游戏却没反应
```

这个报错是**正确的**。终端输入框上面盖着一层 `ClickThroughBlocker`，
真实鼠标事件进不去。以前那轮任务里它能报 done，是因为当时没做遮挡检测。

### 正例：直接 `ui_type`

```
ui_type  selector=div[role="textbox"]  text=PERSON Christopher Tong
```

`cdp.focus()` 会自己往下找到内层隐藏 `<input>` 并聚焦，
然后逐字符派发 `keyDown` + `keyUp`，最后回读 `TerminalLineText` 校验。
实测 `state=done`，连续 6 次成功。

### 三个细节

1. **不要用 `Input.insertText`**。它对终端输入框无效：
   `input.value` 会变，但 React 状态不动，界面上的 `TerminalLineText` 仍然是空的。
2. **清空只能按 Backspace**。改 `input.value` 同样绕不过受控组件，
   会留下肉眼看不见的脏值。
3. **提交只发一次 `keyDown Enter`**。带上 `keyUp` 会消耗 **2** 次请求额度。
   实测 `keyDown` 单独发，请求次数正好减 1。

### 追加修正：`type_text` 不需要 char 事件

旧结论说「必须 char + keyDown + keyUp」。
2026-12-14 对照实验推翻了它：

| 序列 | 读回 |
|---|---|
| 仅 keyDown + keyUp | `"AB "` |
| char + keyDown + keyUp | `"ABAB "`，未清空，属累积 |

所以 `type_text` 现在这两条消息就够，char 不是必要条件。
真正决定成败的是**焦点落在内层 input 上**，而不是事件序列的形状。

---

## 4. 添加联系人

侧栏按钮 `添加联系人 [freel 代码]`，点击后出现终端式面板：

```
检测到的 FREEL 总数： 478162
锁定：[无数据]
在线：[无数据]
输入 FREEL 代码 [6 位数字]
它在 CORIE NET 的各处都能找到。仔细留意。
FREEL 代码: $
                          [添加]
```

面板提示写「6 位数字」，**但实际接受 `FREEL_` 全格式**。
实测输入 `FREEL_019D4E49-6FC8` 可以提交，联系人加得上。

按钮选择器：`[data-component-name="TerminalLineBtn"]`，位置约 `1163,609`。

---

## 5. 论坛与 cito16 链接

浏览器 → 胡桃夹子论坛 `https://forum.corie/main`。
主题列表里点 **「新 3D 射击游戏」**，帖子地址变成：

```
https://forum.corie/branch9
```

帖子里提到 `CORIE.Games`，这是发行站，不是目标。
真正要的是 `Forum_Screenshot.png` 里那条链接：

```
https://Cito16-storage.corie
```

### 浏览器地址栏怎么输入

`AddressBarInput` 是 DIV，不是 input。要先真实点击让它进入可编辑态，
再按 Backspace 清空原有内容，然后逐字符派发按键，最后一次 `keyDown Enter`。

实测打开后页面标题 `CiTo16 Drone Files`，正文只有一行：

```
内部服务器错误
```

**这是剧情设定，不是故障。** Aurana 的下一句就是
「Yes, it leads to some sort of a server but seems to be corrupt」。
别在这里排查前端或重试，直接回去找她。

浏览器流量消耗实测：每次页面切换约 50 Mb，剩余额度从 1950 一路降到 1800。
四个小时刷新一次。

---

## 6. 回报 Aurana：2000 CR 与解锁

对话第 25 条是任务原文：

> Go through all the files as thoroughly as possible, find his profile in the DATABASE,
> and check the link he left in one of the screenshots.
> Please contact me after you do all that. I'll be waiting.

回复用选项按钮，不是自由输入。按钮在 `[data-component-name="ChamferedButton"]`，
点击要发真实鼠标事件 `mousePressed` + `mouseReleased`，坐标取元素矩形中心。

实测顺序：

| 步 | 点击的选项 | 结果 |
|---|---|---|
| 1 | 关于 Chris 的看法 | Aurana 回「Did you check that link that was in the file?」 |
| 2 | 「Yes, it leads to some sort of a server but seems to be corrupt」 | 余额 3,600 → **5,600** |

第 2 步之后 Aurana 发来长文，核心内容：

> I'm adding a NETWORK MAP to your system. ... Find the server **RM7-E1L2CT** —
> it's tied to the site you discovered earlier.
> Keep in mind it might be located behind another server,
> so try connecting through the nearby ones.

再点最后那个选项「I'll take a look and see what I can find.」，
对话结束，`NETWORK_MAP` 的 `lockInside` 立刻变 `false`。

**钱和功能是分开到账的**：2000 CR 在第 2 步就到，NETWORK MAP 要等整段对话走完。

---

## 7. 版本升级：3.01 → 3.02 的真因

旧文档写着「3.01 → 3.02 的正确做法：尚未找到」。
现在有了：**把 ACT 3 第一环的对话走完，服务端自己升。**

实测三处读数：

| 位置 | 升级前 | 升级后 |
|---|---|---|
| `GET /api/users/me` → `systemVersion` | 3.01 | **3.02** |
| `window.__cor3SystemVersion` | 3.01 | 3.01，`Page.reload` 后变 3.02 |
| `observe_page fields:["versions"]` | 3.01 | 3.02 |

`window` 上那个值是扩展在 WS 连上时写入的缓存。
seq2 当时的长连接被单边掐断过，所以缓存不更新 —— **读到 3.01 不代表服务端没升**。
判版本一律以 `/api/users/me` 为准，或先 reload 再读。

### 版本与功能对照

| systemVersion | 解锁 |
|---|---|
| 3.01 | CODEX |
| 3.02 | NETWORK MAP |
| 3.03 | EXPEDITIONS |

实测佐证：seq2 升到 3.02 后，
`taskbar` 里只有 `TabBarItem-EXPEDITIONS` 还是 `lockInside=true lockNearby=true`，
其余 11 项全是 false。

### 锁的判据只看结构

```
'[class*="lock" i],[data-component-name*="Lock"]'
```

与 `observe_page fields:["taskbar"]` 的 `lockInside` / `lockNearby` 同口径。
seq2 带锁时，命中的是 `TabBarLockIcon` 这个节点。
不要用渲染出来的锁图标做视觉判断，也不要用 styled-components 哈希类名。

---

## 8. 可直接复用的动作序列

下面这段是 seq2 上跑通的原样，`account` 换成目标号即可。
CORIE 查询单独跑，因为它扣额度。

```json
[
  { "do": "observe_page", "fields": ["taskbar", "versions"] },
  { "do": "ui_click", "text": "Chris_Tong_Intel", "count": 2 },
  { "do": "wait", "ms": 2500 },
  { "do": "observe_shot", "tag": "act3-folder" }
]
```

CORIE 查询：

```json
[
  { "do": "ui_click", "selector": "[data-component-name=\"TabBarItem-MESSENGER\"]" },
  { "do": "wait", "ms": 3000 },
  { "do": "ui_click", "text": "CORIE 数据库" },
  { "do": "wait", "ms": 5000 },
  { "do": "ui_type", "selector": "div[role=\"textbox\"]", "text": "PERSON Christopher Tong" },
  { "do": "wait", "ms": 1200 },
  { "do": "ui_press_key", "key": "Enter" },
  { "do": "wait", "ms": 9000 },
  { "do": "observe_page", "fields": ["text"] },
  { "do": "observe_shot", "tag": "corie-person" }
]
```

注意这里**没有** `ui_click` 输入框那一步 —— 加了会被 `ClickThroughBlocker` 拦下。

---

## 9. 还没验证的部分

- Network Map 内部怎么连 `RM7-E1L2CT`、要经过哪个中转节点，**未验证**。
- Aurana 长文里剩下的要求，**未读完**。
- seq4 有没有走到同一环，**未复测**。
- 2000 CR 到账后能否直接买 Porter-lite，**未验证**：市场当时缺货，13,225 CR 也仍然不够。

---

## 附：一次完整跑通的耗时参考

| 段 | 耗时 |
|---|---|
| 打开文件夹读两个文件 | 约 40 秒 |
| CORIE 查询到出档案 | 约 15 秒 |
| 加联系人 | 约 30 秒 |
| 论坛找帖 + 打开 cito16 | 约 2 分钟 |
| Aurana 两轮对话 | 约 1 分钟 |

单个号跑完这一环约 5 分钟，其中只有 CORIE 查询会扣游戏内额度。
