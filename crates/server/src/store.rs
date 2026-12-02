//! 状态库。
//!
//! 本机没有 C 编译器，因此 v0 不用 SQLite：用一个内存结构 + 原子落盘的单文件存储。
//! 表结构、字段和查询语义与设计文档一致，规模是六个账号，单进程加锁即可。
//! 将来换 SQLite 只需要替换本文件的持久化部分，接口不变。

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cor3_common::{
    AccountMode, GuardPolicy, Task, TaskState,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeRow {
    pub node_id: String,
    #[serde(default)]
    pub token_hash: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub env_ids: Vec<String>,
    pub last_seen: i64,
    pub policy_version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRow {
    pub alias: String,
    pub node_id: String,
    pub env_id: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub last_status: Option<StatusReading>,
    #[serde(default)]
    pub last_task_at: Option<i64>,
    #[serde(default)]
    pub no_progress: u32,
}

impl AccountRow {
    pub fn mode_enum(&self) -> AccountMode {
        AccountMode::parse(&self.mode)
    }
    pub fn state_enum(&self) -> &'static str {
        match self.state.as_str() {
            "running" => "running",
            "blocked" => "blocked",
            "cooldown" => "cooldown",
            _ => "idle",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusReading {
    pub credits: i64,
    pub renown: f64,
    pub raw: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub task: Task,
    pub state: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub evidence: Vec<Value>,
    pub created_at: i64,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub finished_at: Option<i64>,
    #[serde(default)]
    pub node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRow {
    pub seq: i64,
    pub at: i64,
    pub source: String,
    pub kind: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub account_alias: Option<String>,
    pub details: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerRow {
    pub seq: i64,
    pub at: i64,
    pub account_alias: String,
    pub source: String,
    pub delta: i64,
    pub balance_after: Option<i64>,
    pub renown_after: Option<f64>,
    #[serde(default)]
    pub evidence_path: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Db {
    pub next_event_seq: i64,
    pub next_ledger_seq: i64,
    pub nodes: HashMap<String, NodeRow>,
    pub accounts: HashMap<String, AccountRow>,
    pub tasks: HashMap<String, TaskRow>,
    pub events: Vec<EventRow>,
    pub ledger: Vec<LedgerRow>,
    pub policy: GuardPolicy,
    pub paused: bool,
}

pub struct Store {
    inner: Mutex<Db>,
    path: PathBuf,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let db = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            serde_json::from_str::<Db>(&raw).unwrap_or_default()
        } else {
            Db::default()
        };
        Ok(Self {
            inner: Mutex::new(db),
            path,
        })
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut Db) -> R) -> R {
        let mut db = self.inner.lock().unwrap();
        let r = f(&mut db);
        let _ = self.persist(&db);
        r
    }

    fn persist(&self, db: &Db) -> anyhow::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let mut f = fs::File::create(&tmp)?;
        f.write_all(serde_json::to_string_pretty(db)?.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    // ---- 节点 ----

    pub fn register_node(
        &self,
        node_id: &str,
        token_hash: &str,
        version: &str,
        env_ids: Vec<String>,
        now: i64,
    ) -> NodeRow {
        self.with(|db| {
            let policy_version = db.policy.version;
            let row = db
                .nodes
                .entry(node_id.to_string())
                .or_insert_with(|| NodeRow {
                    node_id: node_id.to_string(),
                    token_hash: token_hash.to_string(),
                    version: version.to_string(),
                    env_ids: env_ids.clone(),
                    last_seen: now,
                    policy_version,
                });
            row.token_hash = token_hash.to_string();
            row.version = version.to_string();
            row.env_ids = env_ids;
            row.last_seen = now;
            row.clone()
        })
    }

    pub fn node_token_hash(&self, node_id: &str) -> Option<String> {
        self.with(|db| db.nodes.get(node_id).map(|n| n.token_hash.clone()))
    }

    pub fn touch_node(&self, node_id: &str, now: i64) {
        self.with(|db| {
            if let Some(n) = db.nodes.get_mut(node_id) {
                n.last_seen = now;
            }
        });
    }

    pub fn node_envs(&self, node_id: &str) -> Vec<String> {
        self.with(|db| {
            db.nodes
                .get(node_id)
                .map(|n| n.env_ids.clone())
                .unwrap_or_default()
        })
    }

    // ---- 账号 ----

    pub fn upsert_account(&self, row: AccountRow) {
        self.with(|db| db.accounts.insert(row.alias.clone(), row));
    }

    pub fn accounts_of_node(&self, node_id: &str) -> Vec<AccountRow> {
        self.with(|db| {
            let mut v: Vec<AccountRow> = db
                .accounts
                .values()
                .filter(|a| a.node_id == node_id)
                .cloned()
                .collect();
            v.sort_by(|a, b| a.alias.cmp(&b.alias));
            v
        })
    }

    /// 回收卡住的任务：节点重启或断线后，running 任务没人回执，
    /// 会一直占着账号，导致调度器再也派不进去。超过时限一律标失败。
    pub fn reap_stuck(&self, now: i64, timeout_secs: i64) -> usize {
        self.with(|db| {
            let stuck: Vec<(String, String)> = db
                .tasks
                .values()
                .filter(|t| {
                    t.state == TaskState::Running.as_str()
                        && t.started_at
                            .map(|s| now - s > timeout_secs)
                            .unwrap_or(true)
                })
                .map(|t| (t.task.id.clone(), t.task.account.clone()))
                .collect();

            for (id, account) in &stuck {
                if let Some(t) = db.tasks.get_mut(id) {
                    t.state = TaskState::Failed.as_str().to_string();
                    t.finished_at = Some(now);
                    t.result = json!({"error": "任务超时，节点可能已断开或重启"});
                }
                if let Some(a) = db.accounts.get_mut(account) {
                    if a.state == "running" {
                        a.state = "idle".into();
                    }
                }
            }
            stuck.len()
        })
    }

    /// 全部账号，按别名排序。
    pub fn all_accounts(&self) -> Vec<AccountRow> {
        self.with(|db| {
            let mut v: Vec<AccountRow> = db.accounts.values().cloned().collect();
            v.sort_by(|a, b| a.alias.cmp(&b.alias));
            v
        })
    }

    pub fn account(&self, alias: &str) -> Option<AccountRow> {
        self.with(|db| db.accounts.get(alias).cloned())
    }

    pub fn set_account_flags(&self, alias: &str, mode: Option<String>, read_only: Option<bool>, state: Option<String>) {
        self.with(|db| {
            if let Some(a) = db.accounts.get_mut(alias) {
                if let Some(m) = mode {
                    a.mode = m;
                }
                if let Some(r) = read_only {
                    a.read_only = r;
                }
                if let Some(s) = state {
                    a.state = s;
                }
            }
        });
    }

    // ---- 任务 ----

    /// 入队。相同 requestKey 返回已有任务，不新建。
    pub fn enqueue(&self, task: Task, now: i64) -> TaskRow {
        self.with(|db| {
            if let Some(existing) = db
                .tasks
                .values()
                .find(|t| t.task.request_key == task.request_key)
            {
                return existing.clone();
            }
            let row = TaskRow {
                task: task.clone(),
                state: TaskState::Queued.as_str().into(),
                attempts: 0,
                result: Value::Null,
                evidence: vec![],
                created_at: now,
                started_at: None,
                finished_at: None,
                node_id: None,
            };
            db.tasks.insert(task.id.clone(), row.clone());
            row
        })
    }

    /// 为某个节点领取一个任务。同一账号同时最多一个 running。
    pub fn claim_for_node(&self, node_id: &str, now: i64, max_actions: u32) -> Option<Task> {
        self.with(|db| {
            if db.paused {
                return None;
            }
            let mut candidates: Vec<TaskRow> = db
                .tasks
                .values()
                .filter(|t| {
                    t.state == "queued"
                        && db
                            .accounts
                            .get(&t.task.account)
                            .map(|a| {
                                a.node_id == node_id
                                    && a.mode == "automation"
                                    && a.state != "blocked"
                            })
                            .unwrap_or(false)
                })
                .cloned()
                .collect();
            candidates.sort_by_key(|t| t.created_at);

            for c in candidates {
                if c.task.too_long(max_actions) {
                    continue;
                }
                let account_running = db.tasks.values().any(|t| {
                    t.state == "running" && t.task.account == c.task.account
                });
                if account_running {
                    continue;
                }
                if let Some(row) = db.tasks.get_mut(&c.task.id) {
                    row.state = "running".into();
                    row.started_at = Some(now);
                    row.attempts += 1;
                    row.node_id = Some(node_id.to_string());
                }
                if let Some(a) = db.accounts.get_mut(&c.task.account) {
                    a.state = "running".into();
                }
                self.push_event_locked(db, "api", "task.claimed", Some(&c.task.id), Some(&c.task.account), json!({"node": node_id}));
                return Some(c.task);
            }
            None
        })
    }

    pub fn finish_task(
        &self,
        task_id: &str,
        state: TaskState,
        result: Value,
        evidence: Vec<Value>,
        now: i64,
    ) -> Option<String> {
        self.with(|db| {
            let (account, kind) = {
                let t = db.tasks.get_mut(task_id)?;
                t.state = state.as_str().into();
                t.finished_at = Some(now);
                t.result = result.clone();
                t.evidence = evidence.clone();
                (t.task.account.clone(), format!("{:?}", t.task.kind).to_lowercase())
            };

            // 账本：observe_status 的回执里若带 credits 与 renown，记一笔
            if let Some(c) = result.get("credits").and_then(Value::as_i64) {
                let balance_after = c;
                let renown = result.get("renown").and_then(Value::as_f64);
                let prev = db
                    .accounts
                    .get(&account)
                    .and_then(|a| a.last_status.as_ref())
                    .map(|s| s.credits)
                    .unwrap_or(balance_after);
                db.next_ledger_seq += 1;
                let seq = db.next_ledger_seq;
                db.ledger.push(LedgerRow {
                    seq,
                    at: now,
                    account_alias: account.clone(),
                    source: kind,
                    delta: balance_after - prev,
                    balance_after: Some(balance_after),
                    renown_after: renown,
                    evidence_path: evidence
                        .iter()
                        .find_map(|e| e.get("path").and_then(Value::as_str).map(str::to_string)),
                    task_id: Some(task_id.to_string()),
                });
                if let Some(a) = db.accounts.get_mut(&account) {
                    a.last_status = Some(StatusReading {
                        credits: balance_after,
                        renown: renown.unwrap_or(0.0),
                        raw: result
                            .get("raw")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        at: now,
                    });
                }
            }

            // expect 判定：只记录是否达标，不改变任务状态
            if let Some(expect) = db.tasks.get(task_id).and_then(|t| t.task.expect.clone()) {
                let before = db
                    .accounts
                    .get(&account)
                    .and_then(|a| a.last_status.as_ref())
                    .map(|s| s.credits);
                let verdict = eval_expect(&expect, &result, before);
                if let Some(t) = db.tasks.get_mut(task_id) {
                    t.result["expectMet"] = verdict;
                }
            }

            let next_account_state = match state {
                TaskState::Done => "idle",
                TaskState::Failed => "idle",
                TaskState::Blocked => "blocked",
                TaskState::Unknown => "blocked",
                TaskState::Queued | TaskState::Running => "running",
            };
            if let Some(a) = db.accounts.get_mut(&account) {
                a.state = next_account_state.into();
                if state == TaskState::Done {
                    a.no_progress = 0;
                } else if matches!(state, TaskState::Failed | TaskState::Unknown | TaskState::Blocked) {
                    a.no_progress += 1;
                    // G9：连续多次没有进展，账号进入 blocked，等人工处理
                    if a.no_progress >= db.policy.max_no_progress {
                        a.state = "blocked".into();
                    }
                }
            }
            self.push_event_locked(db, "node", "task.finished", Some(task_id), Some(&account), json!({"state": state.as_str()}));
            Some(account)
        })
    }

    pub fn set_task_state(&self, task_id: &str, state: &str) {
        self.with(|db| {
            if let Some(t) = db.tasks.get_mut(task_id) {
                t.state = state.to_string();
            }
        });
    }

    pub fn tasks(&self) -> Vec<TaskRow> {
        self.with(|db| {
            let mut v: Vec<TaskRow> = db.tasks.values().cloned().collect();
            v.sort_by_key(|t| t.created_at);
            v
        })
    }

    pub fn running_or_queued(&self) -> Vec<TaskRow> {
        self.tasks()
            .into_iter()
            .filter(|t| t.state == "running" || t.state == "queued")
            .collect()
    }

    pub fn has_pending_for(&self, alias: &str) -> bool {
        self.with(|db| {
            db.tasks
                .values()
                .any(|t| t.task.account == alias && (t.state == "queued" || t.state == "running"))
        })
    }

    // ---- 事件与暂停 ----

    pub fn push_event(
        &self,
        source: &str,
        kind: &str,
        task_id: Option<&str>,
        account: Option<&str>,
        details: Value,
        now: i64,
    ) {
        self.with(|db| {
            db.next_event_seq += 1;
            let seq = db.next_event_seq;
            db.events.push(EventRow {
                seq,
                at: now,
                source: source.to_string(),
                kind: kind.to_string(),
                task_id: task_id.map(str::to_string),
                account_alias: account.map(str::to_string),
                details,
            });
        });
    }

    fn push_event_locked(
        &self,
        db: &mut Db,
        source: &str,
        kind: &str,
        task_id: Option<&str>,
        account: Option<&str>,
        details: Value,
    ) {
        db.next_event_seq += 1;
        let seq = db.next_event_seq;
        // 事件只保留最近 5000 条，避免状态文件无限增长
        if db.events.len() > 5000 {
            let cut = db.events.len() - 5000;
            db.events.drain(0..cut);
        }
        db.events.push(EventRow {
            seq,
            at: chrono::Utc::now().timestamp(),
            source: source.to_string(),
            kind: kind.to_string(),
            task_id: task_id.map(str::to_string),
            account_alias: account.map(str::to_string),
            details,
        });
    }

    pub fn paused(&self) -> bool {
        self.with(|db| db.paused)
    }

    pub fn set_paused(&self, paused: bool, reason: &str) {
        self.with(|db| {
            db.paused = paused;
            let kind = if paused { "paused" } else { "resumed" };
            self.push_event_locked(db, "admin", kind, None, None, json!({ "reason": reason }));
        });
    }

    pub fn policy(&self) -> GuardPolicy {
        self.with(|db| db.policy.clone())
    }

    pub fn set_policy(&self, p: GuardPolicy) {
        self.with(|db| {
            db.policy = p;
        });
    }

    pub fn snapshot_for_planner(&self) -> Value {
        self.with(|db| {
            let mut accounts = vec![];
            let mut aliases: Vec<&String> = db.accounts.keys().collect();
            aliases.sort();
            for alias in aliases {
                let a = &db.accounts[alias];
                let recent: Vec<&TaskRow> = {
                    let mut v: Vec<&TaskRow> = db
                        .tasks
                        .values()
                        .filter(|t| &t.task.account == alias)
                        .collect();
                    v.sort_by_key(|t| t.created_at);
                    v.iter().rev().take(3).copied().collect()
                };
                let today_start = chrono::Local::now()
                    .date_naive()
                    .and_hms_opt(0, 0, 0)
                    .map(|d| d.and_utc().timestamp())
                    .unwrap_or(0);
                let today: i64 = db
                    .ledger
                    .iter()
                    .filter(|l| &l.account_alias == alias && l.at >= today_start)
                    .map(|l| l.delta)
                    .sum();
                accounts.push(json!({
                    "account": alias,
                    "mode": a.mode,
                    "state": a.state,
                    "frozen": a.read_only,
                    "lastStatus": a.last_status,
                    "recentTasks": recent.iter().map(|t| json!({
                        "id": t.task.id, "kind": t.task.kind, "state": t.state,
                        "result": t.result,
                    })).collect::<Vec<_>>(),
                    "todayDelta": today,
                }));
            }
            json!({
                "paused": db.paused,
                "accounts": accounts,
                "openTasks": db.tasks.values().filter(|t| t.state == "queued" || t.state == "running").count(),
            })
        })
    }

    pub fn overview(&self) -> Value {
        self.with(|db| {
            let now = chrono::Utc::now().timestamp();
            let nodes: Vec<Value> = {
                let mut v: Vec<&NodeRow> = db.nodes.values().collect();
                v.sort_by(|a, b| a.node_id.cmp(&b.node_id));
                v.iter()
                    .map(|n| json!({
                        "nodeId": n.node_id, "version": n.version, "envIds": n.env_ids,
                        "lastSeen": n.last_seen, "online": now - n.last_seen < 60,
                    }))
                    .collect()
            };
            let today_start = chrono::Local::now()
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .map(|d| d.and_utc().timestamp())
                .unwrap_or(0);
            let accounts: Vec<Value> = {
                let mut v: Vec<&AccountRow> = db.accounts.values().collect();
                v.sort_by(|a, b| a.alias.cmp(&b.alias));
                v.iter()
                    .map(|a| {
                        let today: i64 = db
                            .ledger
                            .iter()
                            .filter(|l| l.account_alias == a.alias && l.at >= today_start)
                            .map(|l| l.delta)
                            .sum();
                        let last = db
                            .tasks
                            .values()
                            .filter(|t| t.task.account == a.alias)
                            .max_by_key(|t| t.created_at);
                        json!({
                            "alias": a.alias, "nodeId": a.node_id, "envId": a.env_id,
                            "mode": a.mode, "state": a.state, "frozen": a.read_only,
                            "credits": a.last_status.as_ref().map(|s| s.credits),
                            "renown": a.last_status.as_ref().map(|s| s.renown),
                            "statusAt": a.last_status.as_ref().map(|s| s.at),
                            "todayDelta": today,
                            "lastTask": last.map(|t| json!({
                                "id": t.task.id, "kind": t.task.kind,
                                "state": t.state, "at": t.finished_at.or(Some(t.created_at)),
                            })),
                        })
                    })
                    .collect()
            };
            let tasks: Vec<Value> = {
                let mut v: Vec<&TaskRow> = db.tasks.values().collect();
                v.sort_by_key(|t| std::cmp::Reverse(t.created_at));
                v.iter().take(50).map(|t| json!({
                    "id": t.task.id, "account": t.task.account, "kind": t.task.kind,
                    "state": t.state, "createdAt": t.created_at, "finishedAt": t.finished_at,
                    "result": t.result, "evidence": t.evidence,
                })).collect()
            };
            let events: Vec<Value> = db.events.iter().rev().take(100).map(|e| json!({
                "seq": e.seq, "at": e.at, "source": e.source, "kind": e.kind,
                "taskId": e.task_id, "account": e.account_alias, "details": e.details,
            })).collect();
            json!({
                "paused": db.paused,
                "policyVersion": db.policy.version,
                "nodes": nodes,
                "accounts": accounts,
                "tasks": tasks,
                "events": events,
                "ledger": db.ledger.iter().rev().take(50).collect::<Vec<_>>(),
            })
        })
    }
}

/// 判定任务里的 expect 是否达成。只做比较，不改变状态。
///
/// 支持的写法：
/// `{"anyOf":[{"metric":"credits","op":">","than":"before"},{"metric":"dailyDone","eq":true}]}`
/// 也支持 anyOf 里只给一项。取不到的值记 null，不猜。
pub fn eval_expect(expect: &Value, result: &Value, before_credits: Option<i64>) -> Value {
    let clauses = expect
        .get("anyOf")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| expect.as_array().cloned())
        .unwrap_or_else(|| vec![expect.clone()]);

    let mut details = vec![];
    let mut any_true = false;
    let mut any_known = false;

    for c in clauses {
        let metric = c.get("metric").and_then(Value::as_str).unwrap_or("");
        let current = match metric {
            "credits" => result.get("credits").and_then(Value::as_i64).map(|v| v as f64),
            "renown" => result.get("renown").and_then(Value::as_f64),
            "dailyDone" => result.get("dailyDone").and_then(Value::as_bool).map(|b| if b { 1.0 } else { 0.0 }),
            _ => None,
        };
        let Some(cur) = current else {
            details.push(json!({"metric": metric, "met": null, "reason": "结果里没有该指标"}));
            continue;
        };
        // eq 直接比较
        if let Some(eq) = c.get("eq") {
            let target = eq.as_f64().or_else(|| eq.as_bool().map(|b| if b { 1.0 } else { 0.0 }));
            let met = target.map(|t| (cur - t).abs() < f64::EPSILON).unwrap_or(false);
            if target.is_some() {
                any_known = true;
            }
            any_true |= met;
            details.push(json!({"metric": metric, "met": met, "value": cur, "eq": eq}));
            continue;
        }

        // op + than（than 可以是 before 或数字）
        let op = c.get("op").and_then(Value::as_str).unwrap_or(">");
        let baseline = match c.get("than") {
            Some(Value::String(s)) if s == "before" => before_credits.map(|v| v as f64),
            Some(Value::Number(n)) => n.as_f64(),
            _ => None,
        };
        let Some(base) = baseline else {
            details.push(json!({"metric": metric, "met": null, "reason": "没有可比的前值"}));
            continue;
        };
        any_known = true;
        let met = match op {
            ">" => cur > base,
            ">=" => cur >= base,
            "<" => cur < base,
            "<=" => cur <= base,
            "==" => (cur - base).abs() < f64::EPSILON,
            _ => false,
        };
        any_true |= met;
        details.push(json!({"metric": metric, "met": met, "value": cur, "op": op, "than": base}));
    }

    json!({
        "met": if !any_known { Value::Null } else { Value::Bool(any_true) },
        "details": details,
    })
}

/// 把截图写到服务器侧目录，返回可直接放进面板的路径。
pub fn save_screenshot(dir: &std::path::Path, task_id: &str, b64: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let d = dir.join(&day);
    std::fs::create_dir_all(&d).ok()?;
    let name = format!("{}-{}.png", task_id, chrono::Utc::now().format("%H%M%S"));
    let p = d.join(&name);
    std::fs::write(&p, bytes).ok()?;
    Some(p.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cor3_common::{Action, TaskKind};

    fn tmp_store(name: &str) -> Store {
        let p = std::env::temp_dir().join(format!("cor3-test-{name}.json"));
        let _ = std::fs::remove_file(&p);
        Store::open(p).unwrap()
    }

    fn task(id: &str, alias: &str) -> Task {
        Task {
            id: id.into(),
            request_key: format!("{alias}/{id}"),
            account: alias.into(),
            kind: TaskKind::Daily,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        }
    }

    fn account(alias: &str, node: &str, mode: &str) -> AccountRow {
        AccountRow {
            alias: alias.into(),
            node_id: node.into(),
            env_id: format!("env-{alias}"),
            read_only: false,
            mode: mode.into(),
            state: "idle".into(),
            last_status: None,
            last_task_at: None,
            no_progress: 0,
        }
    }

    #[test]
    fn one_running_task_per_account() {
        let s = tmp_store("one-running");
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.enqueue(task("t1", "seq1"), 1);
        s.enqueue(task("t2", "seq1"), 2);

        let first = s.claim_for_node("node-a", 10, 60);
        assert!(first.is_some(), "第一个任务应当被领走");
        let second = s.claim_for_node("node-a", 11, 60);
        assert!(second.is_none(), "同一账号不应同时领到第二个任务");
    }

    #[test]
    fn idempotent_request_key() {
        let s = tmp_store("idem");
        s.upsert_account(account("seq2", "node-a", "automation"));
        let a = s.enqueue(task("t1", "seq2"), 1);
        let b = s.enqueue(task("t1", "seq2"), 2);
        assert_eq!(a.task.id, b.task.id);
        assert_eq!(s.tasks().len(), 1);
    }

    #[test]
    fn disabled_account_gets_nothing() {
        let s = tmp_store("disabled");
        s.upsert_account(account("seq3", "node-a", "disabled"));
        s.enqueue(task("t1", "seq3"), 1);
        assert!(s.claim_for_node("node-a", 2, 60).is_none());
    }

    #[test]
    fn wrong_node_gets_nothing() {
        let s = tmp_store("wrong-node");
        s.upsert_account(account("seq4", "node-a", "automation"));
        s.enqueue(task("t1", "seq4"), 1);
        assert!(s.claim_for_node("node-b", 2, 60).is_none());
    }

    #[test]
    fn pause_blocks_claims() {
        let s = tmp_store("pause");
        s.upsert_account(account("seq5", "node-a", "automation"));
        s.enqueue(task("t1", "seq5"), 1);
        s.set_paused(true, "测试");
        assert!(s.claim_for_node("node-a", 2, 60).is_none());
    }

    #[test]
    fn expect_credits_increased() {
        let expect = json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]});
        let result = json!({"credits": 5200});
        let v = eval_expect(&expect, &result, Some(5000));
        assert_eq!(v["met"], true);
        let v = eval_expect(&expect, &result, Some(6000));
        assert_eq!(v["met"], false);
    }

    #[test]
    fn expect_daily_done_and_unknown_metric() {
        let expect = json!({"anyOf":[{"metric":"dailyDone","eq":true}]});
        assert_eq!(eval_expect(&expect, &json!({"dailyDone": true}), None)["met"], true);
        assert_eq!(eval_expect(&expect, &json!({"dailyDone": false}), None)["met"], false);

        let unknown = json!({"anyOf":[{"metric":"somethingElse","eq":true}]});
        assert_eq!(eval_expect(&unknown, &json!({}), None)["met"], Value::Null);
        // 没有前值时不能猜
        let need_before = json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]});
        assert_eq!(eval_expect(&need_before, &json!({"credits":1}), None)["met"], Value::Null);
    }

    #[test]
    fn saves_screenshot_from_base64() {
        use base64::Engine;
        let dir = std::env::temp_dir().join("cor3-shot-test");
        let _ = std::fs::remove_dir_all(&dir);
        // 1x1 PNG
        let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let p = save_screenshot(&dir, "t9", b64).expect("应当落盘");
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(bytes.len(), base64::engine::general_purpose::STANDARD.decode(b64).unwrap().len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn g9_blocks_account_after_repeated_failures() {
        let s = tmp_store("g9");
        s.upsert_account(account("seq7", "node-a", "automation"));
        for i in 0..2 {
            let t = task(&format!("t{i}"), "seq7");
            s.enqueue(t.clone(), 1);
            s.claim_for_node("node-a", 2, 60);
            s.finish_task(&t.id, TaskState::Failed, json!({"error":"x"}), vec![], 3);
        }
        assert_eq!(s.account("seq7").unwrap().state, "blocked");
        // blocked 的账号不再被派任务
        s.enqueue(task("t9", "seq7"), 4);
        assert!(s.claim_for_node("node-a", 5, 60).is_none());
    }

    #[test]
    fn ledger_records_delta() {
        let s = tmp_store("ledger");
        s.upsert_account(account("seq6", "node-a", "automation"));
        let t = task("t1", "seq6");
        s.enqueue(t.clone(), 1);
        s.claim_for_node("node-a", 2, 60);
        s.finish_task(
            &t.id,
            TaskState::Done,
            json!({"credits": 5000, "renown": 10.5, "raw": "status ok"}),
            vec![],
            3,
        );
        let acc = s.account("seq6").unwrap();
        assert_eq!(acc.last_status.unwrap().credits, 5000);
        let ov = s.overview();
        // 第一次读数是基线，没有前值可比，增量记 0
        assert_eq!(ov["ledger"][0]["delta"], 0);
        assert_eq!(ov["ledger"][0]["balanceAfter"], 5000);
    }
}
