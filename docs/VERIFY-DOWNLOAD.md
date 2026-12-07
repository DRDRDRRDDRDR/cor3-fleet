# 校验下载的文件

> 这一页是给**下载程序的人**看的。发版方怎么打包看 [RELEASE.md](RELEASE.md)。

你从 [Releases](../../releases) 下载的 zip，应当和发布页上写的 SHA256 一致。
验它有两个用处：确认文件没在下载过程中损坏；确认拿到的确实是那一版（不是别人换过的）。

## Windows（PowerShell）

```powershell
# 1. 算你手上这个文件的摘要
Get-FileHash .\cor3-fleet-0.1.0-win-x64.zip -Algorithm SHA256

# 输出形如
# Algorithm       Hash                                                                   Path
# ---------       ----                                                                   ----
# SHA256          C8B5A7EABE477A7107AF441743DFFB8109345C4A6767FFE5EEA80F8587AB4256       C:\Users\...\cor3-fleet-0.1.0-win-x64.zip
```

把这个 Hash 和发布页 `SHA256SUMS.txt` 里那一行对比。
**大小写不敏感**，`C8B5...` 与 `c8b5...` 是同一个值。

## 一次校验所有文件

Release 里有 `SHA256SUMS.txt`，格式是标准 sha256sum：

```
c8b5a7eabe477a7107af441743dfffb8109345c4a6767ffe5eea80f8587ab4256  cor3-fleet-0.1.0-win-x64.zip
```

把它和 zip 下到同一个目录，然后：

```bash
# Linux / macOS / Git Bash
sha256sum -c SHA256SUMS.txt
# 输出：cor3-fleet-0.1.0-win-x64.zip: OK

# macOS 自带的是 shasum
shasum -a 256 -c SHA256SUMS.txt
```

PowerShell 不认 `SHA256SUMS.txt` 这种格式，只认单个路径，所以照上面第一节逐个数。

## 验不过怎么办

**先别运行里面的 exe。**

1. 重新下一次。偶尔是下载中断导致文件不完整。
2. 还不对，就说明这个文件不是你应得的那份。去 Release 页面核对 `SHA256SUMS.txt`
   里的值（别用聊天里别人发你的值）。
3. 仍然对不上，把「你算出的 Hash + 文件名 + 下载时间」发出来，不要运行文件。

## 为什么值得这么做

这个项目会连你的指纹浏览器与游戏账号。一个被动过手的 exe 能做的事，
远超过"看看别人怎么用"。校验只要十几秒。

## 另一种验证：不用哈希

如果只是想确认"包里的二进制确实是这一版的代码"，还有一招：
下载后把它和自己从源码构建的结果对比功能特征。但这对普通使用者太麻烦，
所以发布流程里已经由发版方跑 `scripts/verify-release.cjs` 做掉了，
你只需要对一下 SHA256。
