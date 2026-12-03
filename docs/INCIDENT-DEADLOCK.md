# 2026-12-03 服务器卡死

## 现象

服务器进程活着、端口 LISTENING、TCP 能连上，但所有 HTTP 请求不回包（`curl` 超时），
日志停在某一刻不再输出。节点交回执后一直等不到下一个任务。

## 根因

`Store::with()` 的实现是：

```rust
let mut db = self.inner.lock().unwrap();
let r = f(&mut db);
let _ = self.persist(&db);   // 持锁 + to_string_pretty + write_all + sync_all
```

也就是说**每一次状态读写都在持锁状态下把整个状态文件落盘**，而且调了 `sync_all()`
（强制等磁盘确认）。当时的状态文件 725 KB，其中 199 条 evidence 带着截图的 base64。

六个账号的心跳、任务领取、回执、面板轮询全都排队等同一把锁，
一次 `sync_all` 卡几百毫秒，叠加起来就是整机无响应。

## 修复

1. **写盘移出锁**：锁内只做 `serde_json::to_vec`，把结果丢进一个 `Mutex<Option<Vec<u8>>>` 槽位。
   后台线程每 400ms 取一次、写文件、rename。高频写天然合并成一次。
2. **去掉 `sync_all`**：`write` 完直接 `rename`，交给系统刷盘。
3. **evidence 的 `inline` 一律不进状态库**：截图 base64 落盘到 `evidence/<日期>/`，
   状态里只留路径。单个账号几十张截图就能把状态撑到几 MB。
4. **事件表上限 5000 → 500**。

## 顺带修的两处

- `Cdp::connect` 加 6 秒超时。扩展的 service worker 休眠时，WebSocket 握手会一直挂着，
  整个任务永久停在 running。
- `Cdp::rpc` 加 20 秒超时。worker 不回应时不再无限等待。

## 教训

**状态文件的大小要当成硬指标。** 二进制 base64 绝不能进会被高频序列化的结构。
**任何在锁内做的 I/O 都是定时炸弹。** 尤其 `sync_all`。

---

# 2026-12-03 12:50 服务器反复退出

## 现象

进程启动后几秒到几分钟就消失，`server.log` 最后一行是正常业务日志，
没有任何 panic 记录，`tasklist` 里找不到进程。半小时内重启了 4 次。

## 根因

`Cargo.toml` 的 release profile 里写了 `panic = "abort"`——为了压缩可执行文件体积。
配合 `Mutex::lock().unwrap()`：任何一处 panic（比如某个 handler 里的 unwrap 失败、
或锁已被前一个 panic 污染）都会让**整个进程立刻退出**，而且不写任何堆栈。

也就是说：一个请求出错 → 整个服务消失 → 用户看到的是"服务器挂了，不知道为什么"。

## 修复

1. **`panic = "unwind"`**：tokio 的每个连接是独立 task，panic 只结束那个 task。
2. **锁中毒不再连锁**：`lock().unwrap_or_else(|e| e.into_inner())`。
   某个 handler panic 后锁会带毒，原来会让之后每一个请求都跟着 panic。
3. **装 panic hook**：panic 信息同时写 `data/panic.log`，下次不用再靠猜。
4. **服务用 `:loop` 包装启动**（`data/run-server.cmd`）：真挂了也会在 6 秒内自己起来。

## 顺带

`upsert_account` 原来会把 `last_status` 覆盖成 `None`，导致解封账号后余额那一列变空。
现在保留旧读数和连续无进展计数。（这处改动在下一次编译后生效。）
