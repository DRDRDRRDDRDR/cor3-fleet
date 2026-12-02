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
