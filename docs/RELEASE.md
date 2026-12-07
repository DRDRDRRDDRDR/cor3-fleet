# 发布流程

> 写这份是因为 2026-12-07 出过一次事故：源码里加了 `ui_press_key`，
> 但 GitHub Release 上的 zip 是三小时前构建的旧二进制。
> 下载页上看不出来——文件名一样、版本号一样、大小只差几 KB。
> 用户拿到的是一个「缺功能但看起来正常」的包。

## 三条命令

```bash
# 1. 构建（release profile 有 LTO + strip，与 debug 产物不同，必须单独跑）
cargo build --release -p cor3-server -p cor3-node

# 2. 打包 + 压缩 + 生成 SHA256SUMS（一条命令做完，不留"手动补一步"的口子）
node scripts/pack-release.cjs

# 3. 校验（不过不能发）
node scripts/verify-release.cjs dist/release/cor3-fleet-0.1.0-win-x64.zip
```

第 2 步现在会自己压缩并写 `dist/release/SHA256SUMS.txt`。
之所以不让压缩留在外面手动做：以前是「组装」与「压缩」两步，
压完忘了更新摘要就会出现「发布页写的是旧值、包是新包」——
下载者照着校验会报不一致，看着像文件被篡改。

第 3 步的校验**必须过**。它做的事：

1. 从源码里抓「应该出现」的特征串——所有动作名（`ui_click`、`ui_press_key`…）
   与所有 `OBSERVE_FIELDS`（`ui_components`…），不是手写清单；
2. 解开 zip，到 `cor3-node.exe` 的字节里逐个找；
3. 缺任何一个就非零退出，并点名缺了哪些；
4. **核对 `SHA256SUMS.txt` 与实际包是否一致**，不一致就报「包改过但摘要没更新」。

加了新动作/新字段不用改这个脚本，它自己会跟上。

## 为什么不能只看版本号

| 检查 | 能发现什么 | 漏掉什么 |
|---|---|---|
| 文件名 / 版本号 | 大版本更新 | 同版本重新构建（就是那次事故） |
| 文件大小 | 明显膨胀 | 几 KB 的差异 |
| 构建时间戳 | 明显很旧 | 时间对但代码不对（如从别的分支构建） |
| **特征串扫描** | **二进制与源码是否一致** | — |

## 上传资产

GitHub API 上传（本机没装 `gh`）：

```
POST https://uploads.github.com/repos/<owner>/<repo>/releases/<release_id>/assets?name=<文件名>
Content-Type: application/zip
Authorization: Bearer <token>
```

替换已有资产要先 `DELETE /repos/<owner>/<repo>/releases/assets/<asset_id>`，
因为同名资产不能覆盖。

## 发布后自检

```bash
# 从 Release 重新下载，比对 SHA256
curl -L -o /tmp/dl.zip https://github.com/<owner>/<repo>/releases/download/v0.1.0/cor3-fleet-0.1.0-win-x64.zip
sha256sum /tmp/dl.zip
sha256sum dist/release/cor3-fleet-0.1.0-win-x64.zip
```

两个值必须一致。不一致说明 CDN 还缓存着旧文件，等几分钟再试。

## 转正式版

Release 默认建成 `prerelease: true`。验收之后：

```
PATCH /repos/<owner>/<repo>/releases/<id>
{ "prerelease": false, "name": "v0.1.0 — 首个正式版本" }
```

## 检查清单

- [ ] `cargo test --all` 全绿
- [ ] `cargo clippy --all-targets -- -D warnings` 零 warning
- [ ] `cargo fmt --all --check` 零差异
- [ ] CI 三平台绿灯（不是"本地能过就行"）
- [ ] `cargo build --release` 刚跑过（不是拿几小时前的产物）
- [ ] `node scripts/verify-release.cjs <zip>` 通过（含 SHA256SUMS 对账）
- [ ] 上传 zip **与** `SHA256SUMS.txt` 两个资产
- [ ] Release notes 里写出摘要（下载者不用翻仓库就能看到）
- [ ] 从 Release 重新下载比对 SHA256
- [ ] 解压后二进制能起：`cor3-server.exe` 的 `/healthz` 通

## 给下载者的那一半

发版方验的是"包对不对"；下载者验的是"我拿到的是不是那个包"。
后者不需要看源码，只要比对 SHA256 —— 说明在
[`VERIFY-DOWNLOAD.md`](VERIFY-DOWNLOAD.md)，README 与 Release notes 都指过去。

两件事分开写是因为受众不同：发版方要理解特征串扫描为什么比版本号可靠，
下载者只想知道那三行 PowerShell 怎么用。
