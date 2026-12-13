//! 状态库。
//!
//! 本机没有 C 编译器，因此 v0 不用 SQLite：用一个内存结构 + 原子落盘的单文件存储。
//! 表结构、字段和查询语义与设计文档一致，规模是六个账号，单进程加锁即可。
//! 将来换 SQLite 只需要替换本文件的持久化部分，接口不变。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cor3_common::{AccountMode, Action, GuardPolicy, Task, TaskState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 事件表上限。超了从最旧的整段丢掉，序号继续涨。
const EVENT_KEEP: usize = 500;

/// 总管连续失败到这个次数就够上横幅了。
///
/// 一次失败可能只是上游超时——网关自己会换个 deployment 重试一次，
/// 连续两轮（默认间隔 10 分钟）还是失败，就不是抖动，是模型那一侧真断了。
pub const PLANNER_ALERT_STREAK: i64 = 2;

/// 连败头三次每轮记一条事件，之后每 6 次一条（约一小时一条）。
/// 否则连续挂三天就是 400 多条 `planner.failed`，把护栏事件挤出 500 条的事件表。
const PLANNER_EVENT_VERBOSE: i64 = 3;
const PLANNER_EVENT_EVERY: i64 = 6;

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
    /// 这条任务**开始时**的余额，给 `expect.than: "before"` 当基准。
    ///
    /// 不能拿账号的 `last_status.credits` 代替：那是**上一次任务结束时**的读数，
    /// 两条任务之间可能隔了几小时、中间跑过别的活。用它会把这个任务之前赚的钱
    /// 算进这个任务头上——`valuable-seller` 跑完看到余额涨了，涨的却是上一个
    /// `auto-jobs` 的收益，于是「卖货有效」被误判成立。
    ///
    /// 任务开始时账号可能还没被读过（新号第一次），那就是 `None`；
    /// `eval_expect` 遇到 `None` 会记 `met: null`（判不出来），不会瞎判。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_credits: Option<i64>,
}

impl TaskRow {
    /// 还没落地：排队中或执行中。这类任务永远不能裁剪。
    pub fn is_open(&self) -> bool {
        self.state == TaskState::Queued.as_str() || self.state == TaskState::Running.as_str()
    }

    /// 结束时刻，用于按时间裁剪。没写 finished_at 的退回 created_at。
    pub fn ended_at(&self) -> i64 {
        self.finished_at.unwrap_or(self.created_at)
    }
}

/// 本地时区今天的零点（时间戳）。面板的「今日收益」都以它为界。
pub fn today_start(now: i64) -> i64 {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(now, 0)
        .single()
        .map(|dt| {
            dt.date_naive()
                .and_hms_opt(0, 0, 0)
                .map(|d| {
                    chrono::Local
                        .from_local_datetime(&d)
                        .single()
                        .map(|x| x.timestamp())
                        .unwrap_or_else(|| d.and_utc().timestamp())
                })
                .unwrap_or(now)
        })
        .unwrap_or(now)
}

/// 一次裁剪的结果，写进日志和事件表，方便回头看「文件怎么突然小了」。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub tasks: usize,
    pub ledger: usize,
    pub events: usize,
    /// 被截断的超大 result 条数。
    ///
    /// 2026-12-11 加。`mainline-status` 的 result 里塞了整份服务器拓扑，
    /// 单条 208KB，导致状态文件长到 33MB。截断后单独计数，
    /// 否则日志里只会看到「tasks=0」而文件却小了，对不上。
    pub truncated: usize,
}

impl PruneReport {
    pub fn is_empty(&self) -> bool {
        self.tasks == 0 && self.ledger == 0 && self.events == 0 && self.truncated == 0
    }
}

/// 总管健康度：面板横幅与 `/api/admin/overview` 的 `planner` 段都用它。
///
/// 只描述「模型那一侧是否正常」，不影响调度器——固定工作流照跑。
#[derive(Debug, Clone, Default)]
pub struct PlannerHealth {
    pub consecutive_failures: i64,
    pub last_error: Option<String>,
    pub last_error_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    /// 最近一次成功用的是哪个模型；`None` 表示还没成功过。
    pub last_model: Option<String>,
    /// 最近一次成功是否用了备用模型。
    pub fallback_used: bool,
    pub budget_day: String,
    pub budget_used: u32,
    pub budget_limit: u32,
    pub budget_exhausted: bool,
}

impl PlannerHealth {
    /// 该不该挂横幅。一次失败不算：网关自己会换上游重试，抖动不该叫人。
    pub fn alert(&self) -> bool {
        self.consecutive_failures >= PLANNER_ALERT_STREAK
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.consecutive_failures == 0,
            "alert": self.alert(),
            "consecutiveFailures": self.consecutive_failures,
            "lastError": self.last_error,
            "lastErrorAt": self.last_error_at,
            "lastOkAt": self.last_ok_at,
            "lastModel": self.last_model,
            "fallbackUsed": self.fallback_used,
            "budget": {
                "day": self.budget_day,
                "used": self.budget_used,
                "limit": self.budget_limit,
                "exhausted": self.budget_exhausted,
            },
        })
    }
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
#[serde(rename_all = "camelCase", default)]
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
    /// 总管当日调用次数。LiteLLM 的 max_budget 需要 PostgreSQL 才生效，
    /// 这里做一个应用层兜底，防止模型调用失控。
    #[serde(default)]
    pub planner_day: String,
    #[serde(default)]
    pub planner_calls: u32,
    #[serde(default = "default_planner_limit")]
    pub planner_daily_limit: u32,
    /// 总管连续失败次数。成功一次清零；只用来给人看，不参与任何调度决策。
    #[serde(default)]
    pub planner_fail_streak: i64,
    #[serde(default)]
    pub planner_last_error: Option<String>,
    #[serde(default)]
    pub planner_last_error_at: Option<i64>,
    #[serde(default)]
    pub planner_last_ok_at: Option<i64>,
    /// **最近一次总管运行实际用的是哪个模型。**
    ///
    /// 2026-12-13 加。主模型被限流时会换备用模型跑，但面板上原来只有
    /// 「总管正常」四个字 —— 跑的是备用模型没人知道。
    /// 这两个字段让面板能说出「现在是谁在管、是不是备用」。
    #[serde(default)]
    pub planner_last_model: Option<String>,
    /// 最近一次是否用了备用模型（主模型不可用）。
    #[serde(default)]
    pub planner_fallback_used: bool,
    /// **操作记忆**：按「剧情节点」记下「谁试过、结果如何」。
    ///
    /// ## 为什么需要它
    ///
    /// 六个号各自从零试错，同一个死路能被踩六遍：
    ///
    /// - seq1 花 20 分钟发现「先点 NETWORK_MAP 再按 E」不对
    /// - seq3 再花 20 分钟发现同一件事
    /// - seq5 又来一遍
    ///
    /// 更糟的是总管每轮只看当前快照（`snapshot_for_planner`），
    /// **没有跨轮记忆**：它会反复派同一条已经被证明行不通的脚本。
    ///
    /// ## 键为什么是「剧情节点」不是「账号」
    ///
    /// 因为要跨账号复用。`RM7-E1L2CT/hack` 这个节点的经验
    /// 对六个号都成立；按账号存的话 seq1 学到的 seq5 用不上，
    /// 那等于没解决问题。
    ///
    /// 节点名用「服务器/动作」这种稳定写法，不用任务 id
    /// （任务 id 每次都变，没法聚合）。
    #[serde(default)]
    pub lessons: Vec<LessonRow>,
}

/// 一条操作记忆：某个剧情节点上，谁试过、结果如何。
///
/// 只记**结论**，不记过程。「第 3 步点了 X 然后报 Y」那种细节在
/// 任务的 evidence 里已经有了；这里要的是「这条路上次走通没有」。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LessonRow {
    /// 剧情节点，形如 `RM7-E1L2CT/hack`、`loadout/equip-hack`。
    pub node: String,
    /// 最近一次是成功还是失败。
    pub ok: bool,
    /// 试过的账号（去重，最多留 6 个 —— 一共就六个号）。
    #[serde(default)]
    pub tried_by: Vec<String>,
    /// 失败原因摘要（成功时为空）。截断到 200 字，只留最有用的那句。
    #[serde(default)]
    pub why: Option<String>,
    /// 最后一次尝试的时间。
    pub at: i64,
    /// 累计尝试次数。用来判「是不是在死磕同一条路」。
    #[serde(default)]
    pub attempts: u32,
}

impl LessonRow {
    /// 一条记忆最多被几个账号试过之后就不再值得记（一共六个号）。
    pub const MAX_TRIED_BY: usize = 6;
    /// 失败原因最多留多少字。
    pub const WHY_MAX_CHARS: usize = 200;
}

fn default_planner_limit() -> u32 {
    48
}

/// 状态文件解析失败时留下的痕迹。
///
/// `open` 遇到坏文件会退回空状态继续起服务，但**不能一声不响**：
/// 六个账号、节点令牌、账本全在那一个 JSON 里，静默从零开始等于「账号凭空消失」，
/// 而且下一轮落盘就会把坏文件覆盖掉——原始证据也没了。
struct StartupDamage {
    error: String,
    bytes: usize,
    /// 坏文件被挪走的路径；连备份都失败时为 None（那时只能靠日志和事件报）。
    backup: Option<String>,
    /// 上一次「读得动」的状态留在这里，是**唯一能手工回退的那份**。
    rollback: Option<RollbackCopy>,
}

/// 上一份读得动的状态：路径、写入时间、字节数。
struct RollbackCopy {
    file: String,
    at: i64,
    bytes: u64,
}

/// `cor3-state.json` → `cor3-state.prev.json`。
///
/// 不叫 `state.json.prev` 是因为要还能被同一个 `*.json` 工具打开；
/// 也不放进子目录，回退时一条 `cp` 就够，断网断电现场没人想翻文档。
fn prev_state_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "state.json".into());
    let stem = match name
        .strip_suffix(".json")
        .or_else(|| name.strip_suffix(".JSON"))
    {
        Some(s) => s.to_string(),
        None => name.clone(),
    };
    let file = format!("{stem}.prev.json");
    // 用状态文件自己的路径写法拼（`C:/x/st.json` 就出 `C:/x/st.prev.json`），
    // 免得日志里一半正斜杠一半反斜杠、复制粘贴回去还得先改。
    match path.parent().filter(|d| !d.as_os_str().is_empty()) {
        Some(dir) => PathBuf::from(format!("{}/{}", dir.display(), file)),
        None => PathBuf::from(file),
    }
}

/// 把一份**已经解析成功**的状态原件复制成 `*.prev.json`，返回写入时间。
///
/// 只在解析成功之后调用——这是全部价值所在：`.prev.json` 永远是一份读得动的文件，
/// 而 `.bad-*` 只是坏文件的证据。写失败返回 None，不拦启动。
fn save_rollback_copy(raw: &str, path: &Path) -> Option<RollbackCopy> {
    let target = prev_state_path(path);
    let tmp = target.with_extension("json.tmp");
    if let Some(dir) = target.parent() {
        let _ = fs::create_dir_all(dir);
    }
    fs::write(&tmp, raw.as_bytes()).ok()?;
    fs::rename(&tmp, &target).ok()?;
    let at = fs::metadata(&target)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    Some(RollbackCopy {
        file: target.display().to_string(),
        at,
        bytes: raw.len() as u64,
    })
}

/// 读一下已有的 `*.prev.json`（上次启动留下的），给损坏事件补充「能退回哪里」。
fn describe_rollback(path: &Path) -> Option<RollbackCopy> {
    let target = prev_state_path(path);
    let meta = fs::metadata(&target).ok()?;
    let at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Some(RollbackCopy {
        file: target.display().to_string(),
        at,
        bytes: meta.len(),
    })
}

/// 时间戳 → 本地时间字符串，日志和事件里给人看。
fn format_local(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| ts.to_string())
}

/// 把读不出来的状态文件挪到 `<原名>.bad-<时间>`，返回备份路径。
///
/// 用改名而不是复制：挪走之后下次启动读不到该文件，走正常的「首次启动」分支，
/// 不会每次都拿同一份坏文件再报一遍、把备份目录堆满。
/// 改名失败（跨设备、文件被占用）时退回复制；复制成功再尝试删除原件，
/// 删不掉就留着，宁可下次再报一次也不丢内容。
fn backup_bad_state(path: &Path, now: i64) -> Option<PathBuf> {
    use chrono::TimeZone;
    let stamp = chrono::Local
        .timestamp_opt(now, 0)
        .single()
        .map(|t| t.format("%Y%m%dT%H%M%S").to_string())
        .unwrap_or_else(|| now.to_string());
    let base = format!("{}.bad-{}", path.display(), stamp);
    let mut candidate = PathBuf::from(&base);
    let mut n = 1;
    while candidate.exists() {
        candidate = PathBuf::from(format!("{base}-{n}"));
        n += 1;
        if n > 100 {
            return None;
        }
    }
    if fs::rename(path, &candidate).is_ok() {
        return Some(candidate);
    }
    if fs::copy(path, &candidate).is_err() {
        return None;
    }
    let _ = fs::remove_file(path);
    Some(candidate)
}

pub struct Store {
    inner: Mutex<Db>,
    /// 待落盘的内容。每次写入只覆盖这一个槽，天然合并高频写。
    pending: Arc<Mutex<Option<Vec<u8>>>>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut damage: Option<StartupDamage> = None;
        let mut db = if path.exists() {
            let raw = fs::read_to_string(&path)?;
            match serde_json::from_str::<Db>(&raw) {
                Ok(db) => {
                    // 读得动就先留一份「上一份好状态」：`.bad-*` 只是坏文件的证据，
                    // 真出事时人需要的是一个能退回去的文件，而不是一份同样解析不了的归档。
                    save_rollback_copy(&raw, &path);
                    db
                }
                Err(e) => {
                    // 以前这里是 `unwrap_or_default()`：写坏一份 state.json
                    // 就等于账号、令牌、账本一起蒸发，而且没人知道为什么。
                    let backup = backup_bad_state(&path, chrono::Utc::now().timestamp());
                    damage = Some(StartupDamage {
                        error: e.to_string(),
                        bytes: raw.len(),
                        backup: backup.map(|p| p.display().to_string()),
                        rollback: describe_rollback(&path),
                    });
                    Db::default()
                }
            }
        } else {
            Db::default()
        };
        // `Db::default()` 走的是 derive，拿不到 serde 的 `default = "..."`，
        // 新装的第一份状态里这个字段是 0，算额度时被 `max(1)` 变成「每天只调一次总管」。
        // 老状态文件里也可能是 0，这里一并修好。
        if db.planner_daily_limit == 0 {
            db.planner_daily_limit = default_planner_limit();
        }
        let pending = Arc::new(Mutex::new(None::<Vec<u8>>));
        {
            let slot = pending.clone();
            let target = path.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let bytes = match slot.lock() {
                    Ok(mut g) => g.take(),
                    Err(_) => None,
                };
                if let Some(b) = bytes {
                    if let Some(dir) = target.parent() {
                        let _ = fs::create_dir_all(dir);
                    }
                    let tmp = target.with_extension("json.tmp");
                    // 写完再改名，避免读到半个文件。不 sync_all，交给系统刷。
                    if fs::write(&tmp, &b).is_ok() {
                        let _ = fs::rename(&tmp, &target);
                    }
                }
            });
        }
        let store = Self {
            inner: Mutex::new(db),
            pending,
        };
        if let Some(d) = damage {
            // 日志和事件都要留：看日志的人在现场，看面板的人不在。
            let rollback_at = d
                .rollback
                .as_ref()
                .map(|r| format_local(r.at))
                .unwrap_or_else(|| "<无>".into());
            let rollback_line = match &d.rollback {
                Some(r) => format!(
                    "\n可回退的上一次好状态：{}（{}，{} 字节）——把它复制回 {} 再启动即可",
                    r.file,
                    rollback_at,
                    r.bytes,
                    path.display()
                ),
                None => "\n没有 .prev.json 可回退，只能以空状态继续（账号与令牌要重新注册）".into(),
            };
            tracing::error!(
                state = %path.display(),
                error = %d.error,
                bytes = d.bytes,
                backup = d.backup.as_deref().unwrap_or("<备份失败>"),
                rollback = d.rollback.as_ref().map(|r| r.file.as_str()).unwrap_or(""),
                rollback_at = %rollback_at,
                "状态文件读不出来，本次以空状态启动{rollback_line}"
            );
            store.push_event(
                "server",
                "state.recovered",
                None,
                None,
                json!({
                    "file": path.display().to_string(),
                    "error": d.error,
                    "bytes": d.bytes,
                    "backup": d.backup,
                    "emptyStart": true,
                    "rollback": d.rollback.as_ref().map(|r| json!({
                        "file": r.file,
                        "at": r.at,
                        "atLocal": format_local(r.at),
                        "bytes": r.bytes,
                        // 手工回退只有两步，写在事件里就不必再去翻文档
                        "howTo": format!("cp {} {} 后重启服务器", r.file, path.display()),
                    })),
                }),
                chrono::Utc::now().timestamp(),
            );
        }
        Ok(store)
    }

    /// 改状态。序列化在锁内（必须），写盘交给后台线程（不能在锁内做）。
    ///
    /// 之前这里每次都在持锁状态下 `sync_all` 落盘 700KB，
    /// 六个节点的心跳一重叠，整个服务器就卡死。
    pub fn with<R>(&self, f: impl FnOnce(&mut Db) -> R) -> R {
        let (r, json) = {
            let mut db = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let r = f(&mut db);
            let json = serde_json::to_vec(&*db).ok();
            (r, json)
        };
        if let Some(bytes) = json {
            if let Ok(mut slot) = self.pending.lock() {
                *slot = Some(bytes);
            }
        }
        r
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

    /// 心跳 + 刷新节点自报的版本。
    ///
    /// **为什么单独一个方法**：`register_node` 只在节点首次注册时调用，
    /// 而节点一旦有了 token 文件就不再注册（直接 connect）。
    /// 于是换了二进制之后，面板上的版本号会永远停在注册那天 ——
    /// 2026-12-09 实测：B 机已经在跑新版（能收 `policy version=2`），
    /// 面板还写 `0.1.0`。
    ///
    /// 版本号是判断「换没换干净」唯一的抓手。它一旦撒谎，
    /// 后面所有排查都建在假前提上，所以必须每次 Hello 都刷新。
    pub fn touch_node_with_version(&self, node_id: &str, version: &str, now: i64) {
        self.with(|db| {
            if let Some(n) = db.nodes.get_mut(node_id) {
                n.last_seen = now;
                if !version.is_empty() {
                    n.version = version.to_string();
                }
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

    /// 写入账号。已有的读数、最近任务时间、连续无进展计数会保留下来——
    /// 解封或改模式不该把余额清成空。
    ///
    /// 注意：所有读取都在这一个 `with` 闭包里做。
    /// 如果先调 `self.account()` 再调 `self.with()`，会在同一把锁上嵌套加锁，直接死锁。
    pub fn upsert_account(&self, mut row: AccountRow) {
        self.with(|db| {
            if let Some(old) = db.accounts.get(&row.alias) {
                if row.last_status.is_none() {
                    row.last_status = old.last_status.clone();
                }
                if row.last_task_at.is_none() {
                    row.last_task_at = old.last_task_at;
                }
                if row.no_progress == 0 {
                    row.no_progress = old.no_progress;
                }
            }
            db.accounts.insert(row.alias.clone(), row);
        });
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

    /// 总管今日的调用情况：(日期, 已调用次数, 上限)。跨天自动清零。
    pub fn planner_budget(&self) -> (String, u32, u32) {
        self.with(|db| {
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            if db.planner_day != today {
                db.planner_day = today.clone();
                db.planner_calls = 0;
            }
            (
                db.planner_day.clone(),
                db.planner_calls,
                db.planner_daily_limit.max(1),
            )
        })
    }

    pub fn note_planner_call(&self) {
        // 先走一遍跨天检查：不然零点后第一次调用会把昨天的计数带到今天
        let _ = self.planner_budget();
        self.with(|db| {
            db.planner_calls = db.planner_calls.saturating_add(1);
        });
    }

    pub fn set_planner_limit(&self, limit: u32) {
        self.with(|db| {
            db.planner_daily_limit = limit.max(1);
        });
    }

    /// 总管这一轮失败了：累加连续失败、记下原因，按节流规则落一条 `planner.failed`。
    ///
    /// 返回累计的连续失败次数。这不是护栏事件，不暂停任何东西——
    /// 调度器的固定工作流照跑，只是让人知道模型那一侧已经断了。
    pub fn note_planner_failure(&self, now: i64, error: &str) -> i64 {
        self.with(|db| {
            db.planner_fail_streak = db.planner_fail_streak.saturating_add(1);
            db.planner_last_error = Some(error.chars().take(300).collect());
            db.planner_last_error_at = Some(now);
            let streak = db.planner_fail_streak;
            if streak <= PLANNER_EVENT_VERBOSE || streak % PLANNER_EVENT_EVERY == 0 {
                let detail = json!({
                    "streak": streak,
                    "error": db.planner_last_error,
                    "throttled": streak > PLANNER_EVENT_VERBOSE,
                });
                self.push_event_at(db, now, "planner", "planner.failed", None, None, detail);
            }
            streak
        })
    }

    /// 总管成功跑完一轮：连败清零，记下最后一次成功的时间。
    /// 上一次的失败原因留着——「上次报什么错」比「现在正常」更有用。
    pub fn note_planner_success(&self, now: i64) {
        self.with(|db| {
            db.planner_fail_streak = 0;
            db.planner_last_ok_at = Some(now);
        });
    }

    /// 记下这一轮总管实际用的是哪个模型、是不是备用。
    ///
    /// 和 `note_planner_success` 分开是有意的：成功那一瞬间还不知道
    /// 最终用了谁（降级链可能还在试下一个），只有跑完才知道。
    /// 分开记就不会出现「成功记了、模型名还是上一轮」这种错配。
    pub fn note_planner_model(&self, model: &str, fallback_used: bool) {
        self.with(|db| {
            db.planner_last_model = Some(model.to_string());
            db.planner_fallback_used = fallback_used;
        });
    }

    /// 总管的健康度：连败次数、最近一次错误、今天还剩多少额度。
    pub fn planner_health(&self) -> PlannerHealth {
        let (day, used, limit) = self.planner_budget();
        self.with(|db| PlannerHealth {
            consecutive_failures: db.planner_fail_streak,
            last_error: db.planner_last_error.clone(),
            last_error_at: db.planner_last_error_at,
            last_ok_at: db.planner_last_ok_at,
            last_model: db.planner_last_model.clone(),
            fallback_used: db.planner_fallback_used,
            budget_day: day,
            budget_used: used,
            budget_limit: limit,
            budget_exhausted: used >= limit,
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
                        && t.started_at.map(|s| now - s > timeout_secs).unwrap_or(true)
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

    /// 撤销排队中、且创建时间早于 `now - older_than_secs` 的任务。
    ///
    /// 两种场景会用到：
    /// - 全局暂停（`older_than_secs = 0`）：暂停期间的排队任务没有意义，
    ///   恢复那一刻一起放出去，六个账号会同时抢浏览器，护栏和超时全被触发。
    /// - 节点长时间离线：两小时前的「刷新市场」现在补跑也是过期数据。
    ///
    /// 撤销不是失败：任务从未下发，账号状态保持不动，也不计入 G9 的连续无进展。
    pub fn cancel_queued(&self, now: i64, older_than_secs: i64, reason: &str) -> usize {
        self.with(|db| self.cancel_queued_locked(db, now, older_than_secs, reason))
    }

    /// 立刻作废排队中的任务，返回条数。`alias` 给 `None` 就清全部。
    ///
    /// 与 `cancel_queued` 的区别：那个按「排队多久了」筛，
    /// 这个不看时长 —— 是人工主动叫停。
    ///
    /// ## 为什么需要「不看时长」这一版（2026-12-13 实测）
    ///
    /// 调度器派出的固定工作流进队后只能等 1800 秒自然过期，
    /// 而它们的 slot id 按时间算，关掉调度器后残留的几条
    /// 仍然会占住节点槽位半小时。
    ///
    /// 实测现场：关掉调度器后队列还剩 5 条，手动派的诊断任务
    /// 因为「同一账号只能跑一个」而迟迟领不到 —— 测不出东西。
    ///
    /// 只碰 `queued`，不碰 `running`：后者正在节点上执行，
    /// 作废它会让回执找不到自己。
    pub fn cancel_queued_now(&self, alias: Option<&str>) -> usize {
        self.with(|db| {
            let dead: Vec<(String, String)> = db
                .tasks
                .values()
                .filter(|t| {
                    t.state == TaskState::Queued.as_str()
                        && alias.map(|a| t.task.account == a).unwrap_or(true)
                })
                .map(|t| (t.task.id.clone(), t.task.account.clone()))
                .collect();

            let now = chrono::Utc::now().timestamp();
            for (id, account) in &dead {
                if let Some(t) = db.tasks.get_mut(id) {
                    t.state = TaskState::Cancelled.as_str().to_string();
                    t.finished_at = Some(now);
                    t.result = json!({
                        "error": "任务未执行即被撤销",
                        "reason": "人工从管理接口叫停"
                    });
                }
                self.push_event_locked(
                    db,
                    "admin",
                    "task.cancelled",
                    Some(id),
                    Some(account),
                    json!({ "reason": "人工叫停" }),
                );
            }
            dead.len()
        })
    }

    /// 把 `blocked` 账号名下的排队任务就地作废，返回条数。
    ///
    /// ## 这条修的是哪个堵点（2026-12-11 实测）
    ///
    /// `claim_for_node` 的候选条件里有 `a.state != "blocked"` ——
    /// 账号一旦被 G9 推成 `blocked`，**它名下的排队任务永远领不到**。
    ///
    /// 而它们并不会立刻消失：`cancel_queued` 只在排队超过
    /// `STALE_QUEUE_SECS`（1800 秒）后才回收。于是这些任务在队列里
    /// 干躺半小时，期间：
    ///
    ///   - 面板上看着「队列里有活」，实际一条都跑不了
    ///   - `claim_for_node` 每 5 秒扫一遍全表，白扫
    ///   - 人工排查时以为是「节点不干活」，实际是任务注定领不到
    ///
    /// 2026-12-11 实测：`buy5` 在队列里躺了 1391 秒，seq1 一直 blocked。
    ///
    /// 这些任务是**确定性的死任务**（不是「可能领到」），
    /// 所以不必等超时，发现即作废。
    ///
    /// ## 为什么不顺手把账号解封
    ///
    /// 解封是**人的决定**。账号被 block 意味着连续失败到 G9 门槛，
    /// 自动解封会让它立刻再撞同一堵墙 —— 那正是 `no_progress` 想防的事。
    /// 这里只清垃圾，不动账号状态。
    pub fn cancel_queued_of_blocked(&self, now: i64) -> usize {
        self.with(|db| {
            let dead: Vec<(String, String)> = db
                .tasks
                .values()
                .filter(|t| {
                    t.state == TaskState::Queued.as_str()
                        && db
                            .accounts
                            .get(&t.task.account)
                            .map(|a| a.state == "blocked")
                            .unwrap_or(false)
                })
                .map(|t| (t.task.id.clone(), t.task.account.clone()))
                .collect();

            for (id, account) in &dead {
                if let Some(t) = db.tasks.get_mut(id) {
                    t.state = TaskState::Cancelled.as_str().to_string();
                    t.finished_at = Some(now);
                    t.result = json!({
                        "error": "任务未执行即被撤销",
                        "reason": "账号处于 blocked，这条任务永远不会被领取"
                    });
                }
                self.push_event_locked(
                    db,
                    "scheduler",
                    "task.cancelled",
                    Some(id),
                    Some(account),
                    json!({ "reason": "账号 blocked，清掉注定领不到的排队任务" }),
                );
            }
            dead.len()
        })
    }

    fn cancel_queued_locked(
        &self,
        db: &mut Db,
        now: i64,
        older_than_secs: i64,
        reason: &str,
    ) -> usize {
        let stale: Vec<(String, String)> = db
            .tasks
            .values()
            .filter(|t| {
                t.state == TaskState::Queued.as_str()
                    && now.saturating_sub(t.created_at) >= older_than_secs
            })
            .map(|t| (t.task.id.clone(), t.task.account.clone()))
            .collect();

        for (id, account) in &stale {
            if let Some(t) = db.tasks.get_mut(id) {
                t.state = TaskState::Cancelled.as_str().to_string();
                t.finished_at = Some(now);
                t.result = json!({"error": "任务未执行即被撤销", "reason": reason});
            }
            self.push_event_locked(
                db,
                "scheduler",
                "task.cancelled",
                Some(id),
                Some(account),
                json!({ "reason": reason }),
            );
        }
        stale.len()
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

    /// 全部账号，按别名排序。
    ///
    /// 给执行 agent 用：它要遍历「现在 blocked 的号」，
    /// 不能只靠「最近失败」那个时间窗（blocked 的号不再派活，
    /// 因此永远不会产生窗口内的新失败 —— 那是自锁）。
    pub fn accounts(&self) -> Vec<AccountRow> {
        self.with(|db| {
            let mut v: Vec<AccountRow> = db.accounts.values().cloned().collect();
            v.sort_by(|a, b| a.alias.cmp(&b.alias));
            v
        })
    }

    /// 某个账号**最后一条失败任务**的 `(状态, 错误文本)`。
    ///
    /// 不看时间窗。给执行 agent 破死锁用：
    /// 账号 blocked 之后不再派活，也就不会再有新的失败记录；
    /// 只按「最近 N 秒内的失败」去捞，超过 N 秒就永远捞不到。
    ///
    /// 返回的「状态」是那条任务的状态（`blocked` / `unknown` / `failed`），
    /// 让调用方保持和 `recent_failed_tasks` 一样的判据。
    pub fn last_failure_of(&self, alias: &str) -> Option<(String, String)> {
        self.with(|db| {
            db.tasks
                .values()
                .filter(|t| t.task.account == alias)
                .filter(|t| t.state != "done" && t.state != "cancelled")
                .max_by_key(|t| t.finished_at.unwrap_or(t.created_at))
                .map(|t| {
                    let err = t
                        .result
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| t.result.to_string());
                    (t.state.clone(), err)
                })
        })
    }

    pub fn set_account_flags(
        &self,
        alias: &str,
        mode: Option<String>,
        read_only: Option<bool>,
        state: Option<String>,
    ) {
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

    /// 人工解封一个 `blocked` 账号。
    ///
    /// **为什么需要这个：`blocked` 是个死锁状态。**
    ///
    /// `claim_for_node` 会跳过 `blocked` 账号（`a.state != "blocked"`），
    /// 而账号回到 `idle` 的唯一路径是「有一条任务跑完（`Done`）」。
    /// 两者合起来就是：**解封需要跑任务，跑任务需要先解封**。
    /// 一旦账号被推进 `blocked`，除了改状态文件或 `upsert_account`（会清空
    /// `last_status`，等于丢掉所有历史读数），没有任何办法把它拿出来。
    ///
    /// 2026-12-07 实测踩到这个：seq1/2/3 因历史截图超时进了 `blocked`，
    /// 根因已在 v0.2.0 修掉，但三条号无法自行恢复 —— `revoke` 只改任务状态、
    /// 不改账号状态，试过无效。
    ///
    /// 这个函数做两件事，缺一不可：
    /// 1. 把 `state` 置回 `idle`；
    /// 2. **把 `no_progress` 清零** —— 不清的话，下一条任务但凡不达标就立刻
    ///    再次撞上 `max_no_progress` 门槛，等于没解开。
    ///
    /// 不动 `mode`、`read_only`、`last_status`：解封不该顺手改别的语义，
    /// 也不该丢掉历史读数（那正是 `upsert_account` 做不到这件事的原因）。
    ///
    /// 返回 `false` 表示账号不存在。
    pub fn unblock_account(&self, alias: &str) -> bool {
        self.with(|db| match db.accounts.get_mut(alias) {
            Some(a) => {
                a.state = "idle".into();
                a.no_progress = 0;
                true
            }
            None => false,
        })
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
                // 入队时不快照：排队期间账号可能还在跑别的任务，
                // 真正的「开始时余额」要在 `claim_for_node` 转 running 那一刻取。
                before_credits: None,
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
            // **领取顺序：主线优先，其次按创建时间。**
            //
            // 2026-12-09 实测的冲突：原来是纯先进先出。
            // `monitor` 每 10 分钟建一条、`keep-alive` 每 15 分钟一条，
            // 六个账号共用一个节点串行执行 —— 一条人工下发的主线任务
            // 排在它们后面，等了 12 轮（约 1 分钟一轮）还没轮到。
            //
            // 而主线是**推进剧情唯一的途径**，监控和保活只是维持。
            // 让「维持」堵住「推进」，进度就永远不动。
            //
            // 先按 kind 排序再按时间：主线最前，然后是市场/日常，观察类垫底。
            candidates.sort_by_key(|t| {
                let prio = match t.task.kind {
                    cor3_common::TaskKind::Mainline => 0,
                    cor3_common::TaskKind::Daily => 1,
                    cor3_common::TaskKind::Market => 2,
                    cor3_common::TaskKind::Observe => 3,
                };
                (prio, t.created_at)
            });

            for c in candidates {
                if c.task.too_long(max_actions) {
                    continue;
                }
                let account_running = db
                    .tasks
                    .values()
                    .any(|t| t.state == "running" && t.task.account == c.task.account);
                if account_running {
                    continue;
                }
                if let Some(row) = db.tasks.get_mut(&c.task.id) {
                    row.state = "running".into();
                    row.started_at = Some(now);
                    row.attempts += 1;
                    row.node_id = Some(node_id.to_string());
                    // 快照「此刻」的余额当 expect 的基准。取账号当前的 last_status：
                    // 一条任务开始前，账号刚跑完的上一条任务已经把最新读数写进去了，
                    // 所以这就是本任务真正的起点。排队期间账号若还在跑别的活，
                    // 那些收益不该算到这条任务头上——这也是为什么不在 enqueue 时取。
                    row.before_credits = db
                        .accounts
                        .get(&c.task.account)
                        .and_then(|a| a.last_status.as_ref())
                        .map(|s| s.credits);
                }
                if let Some(a) = db.accounts.get_mut(&c.task.account) {
                    a.state = "running".into();
                }
                self.push_event_locked(
                    db,
                    "api",
                    "task.claimed",
                    Some(&c.task.id),
                    Some(&c.task.account),
                    json!({"node": node_id}),
                );
                return Some(c.task);
            }
            None
        })
    }

    /// 从一条刚结束的任务里提炼「操作记忆」。
    ///
    /// ## 节点名怎么来
    ///
    /// 不靠人填、不靠任务 id（每次都变，没法聚合）。从两处提炼：
    ///
    /// 1. `result.playbooks[].name` —— 脚本名就是最稳的节点名，
    ///    形如 `mainline-hack`、`mainline-loadout-hack`
    /// 2. `result.error` 里出现的服务器名 —— 补成 `<脚本>/<服务器>`，
    ///    这样「同一脚本对 A 服成功、对 B 服失败」能分开记
    ///
    /// 拿不到脚本名就退回任务 kind（`mainline` / `daily`），
    /// 粒度粗一点但总比不记好。
    ///
    /// ## 为什么只记结论
    ///
    /// 「第 3 步点了 X 报 Y」那种细节在任务的 evidence 里已经有了。
    /// 这里要的是「这条路走通没有」—— 一行字，能塞进提示词。
    fn record_lesson(
        db: &mut Db,
        account: &str,
        kind: &str,
        state: TaskState,
        result: &Value,
        now: i64,
    ) {
        // 节点名：优先脚本名
        let mut node = result
            .get("playbooks")
            .and_then(Value::as_array)
            .and_then(|arr| arr.last())
            .and_then(|b| b.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if node.is_none() {
            node = Some(kind.to_string());
        }
        let mut node = node.unwrap_or_else(|| kind.to_string());

        // 错误里带服务器名就补进去，让「同脚本不同服」分开记
        let err_text = result
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        for srv in ["RM7-E1L2CT", "RM7-E1L5", "RM7-E1SCP", "RM7-E1L3"] {
            if err_text.contains(srv) {
                node = format!("{node}/{srv}");
                break;
            }
        }

        // `unknown` 不算成功也不算失败：它意味着「不知道做没做」，
        // 记成失败会误导（下次以为这条路不通），记成成功更糟。
        // 直接不记，让它保持「没数据」。
        if state == TaskState::Unknown {
            return;
        }
        let ok = state == TaskState::Done;

        let why = if ok {
            None
        } else {
            let raw = if err_text.is_empty() {
                // 没有 error 字段就退回整个 result 的第一行
                result.to_string()
            } else {
                err_text
            };
            Some(
                raw.lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(LessonRow::WHY_MAX_CHARS)
                    .collect::<String>(),
            )
        };

        if let Some(row) = db.lessons.iter_mut().find(|l| l.node == node) {
            row.ok = ok;
            row.why = why;
            row.at = now;
            row.attempts = row.attempts.saturating_add(1);
            if !row.tried_by.iter().any(|a| a == account)
                && row.tried_by.len() < LessonRow::MAX_TRIED_BY
            {
                row.tried_by.push(account.to_string());
            }
            return;
        }
        db.lessons.push(LessonRow {
            node,
            ok,
            tried_by: vec![account.to_string()],
            why,
            at: now,
            attempts: 1,
        });
    }

    /// 给总管看的操作记忆。
    ///
    /// 只给**有信息量**的那些：
    /// - 失败过的（告诉它别走这条路）
    /// - 成功过的（告诉它这条路能走通，别重复摸索）
    ///
    /// 按「失败优先、次数多的优先」排 —— 提示词长度有限，
    /// 最该看到的排前面。
    pub fn lessons_for_planner(&self, limit: usize) -> Vec<LessonRow> {
        self.with(|db| {
            let mut v: Vec<LessonRow> = db.lessons.clone();
            // 失败优先。
            //
            // `ok` 是 bool：`false < true`。要「失败排前面」就得让 false 更小，
            // 所以用 `a.ok.cmp(&b.ok)`（a 是 false 时返回 Less → a 排前）。
            //
            // 第一版写的是 `b.ok.cmp(&a.ok)`，方向正好相反 ——
            // 成功的全排在最前面，失败的被挤到后面甚至被 truncate 掉，
            // 那等于「最该看到的反而看不到」。
            v.sort_by(|a, b| {
                a.ok.cmp(&b.ok)
                    .then(b.attempts.cmp(&a.attempts))
                    .then(b.at.cmp(&a.at))
            });
            v.truncate(limit);
            v
        })
    }

    /// 某个节点试过几次、成没成。给测试与面板用。
    pub fn lesson_of(&self, node: &str) -> Option<LessonRow> {
        self.with(|db| db.lessons.iter().find(|l| l.node == node).cloned())
    }

    pub fn finish_task(
        &self,
        task_id: &str,
        state: TaskState,
        result: Value,
        evidence: Vec<Value>,
        now: i64,
    ) -> Option<String> {
        let out = self.with(|db| {
            let (account, kind) = {
                let t = db.tasks.get_mut(task_id)?;
                t.state = state.as_str().into();
                t.finished_at = Some(now);
                t.result = result.clone();
                t.evidence = evidence.clone();
                (t.task.account.clone(), t.task.kind.as_str().to_string())
            };
            // 记一条操作记忆。放在这里是因为 `finish_task` 是**唯一**的落库点 ——
            // 放别处会漏（节点回执、超时作废、手动取消都走这里）。
            //
            // 用 `result` 而不是 `evidence`：前者是结构化回执，
            // 后者是给人看的文本，提炼不出节点。
            Self::record_lesson(db, &account, &kind, state, &result, now);

            // 前值必须在账本写下去**之前**取。下面那段会把 `last_status` 换成这一轮的读数，
            // 之后再读拿到的就是「刚写进去的新值」——`{"op":">","than":"before"}` 会变成自己跟自己比，
            // 于是一条「余额没涨」的任务也被判成达标。这个坑只有在 `finish_task` 里走一遍才看得见，
            // 直接测 `eval_expect` 是测不出来的（它拿到的前值是外面给的）。
            //
            // **优先用任务自己的快照**（`claim_for_node` 转 running 时取的），
            // 只有老任务没有这个字段时才退回账号的 `last_status`。
            // 两者的区别是真实的：`last_status` 是「上一条任务结束时」的数，
            // 两条任务之间隔了几小时、中间可能跑过别的活；拿它当基准会把别人赚的钱
            // 算到这条任务头上（`valuable-seller` 跑完看到余额涨了，涨的却是上一个
            // `auto-jobs` 的收益）。老任务没快照是因为那时候还没有这个字段，
            // 退回旧口径至少不比以前更差。
            let before_credits = db
                .tasks
                .get(task_id)
                .and_then(|t| t.before_credits)
                .or_else(|| {
                    db.accounts
                        .get(&account)
                        .and_then(|a| a.last_status.as_ref())
                        .map(|s| s.credits)
                });

            // 账本：observe_status 的回执里若带 credits 与 renown，记一笔
            if let Some(c) = result.get("credits").and_then(Value::as_i64) {
                let balance_after = c;
                let renown = result.get("renown").and_then(Value::as_f64);
                let prev = before_credits.unwrap_or(balance_after);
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
                let verdict = eval_expect(&expect, &result, before_credits);
                if let Some(t) = db.tasks.get_mut(task_id) {
                    t.result["expectMet"] = verdict;
                }
            }

            let next_account_state = match state {
                TaskState::Done => "idle",
                TaskState::Failed => "idle",
                // 撤销的任务从未下发，账号跟着回到 idle，不当作失败
                TaskState::Cancelled => "idle",
                TaskState::Blocked => "blocked",
                TaskState::Unknown => "blocked",
                TaskState::Queued | TaskState::Running => "running",
            };
            if let Some(a) = db.accounts.get_mut(&account) {
                a.state = next_account_state.into();
                if state == TaskState::Done {
                    a.no_progress = 0;
                } else if matches!(
                    state,
                    TaskState::Failed | TaskState::Unknown | TaskState::Blocked
                ) {
                    a.no_progress += 1;
                    // G9：连续多次没有进展，账号进入 blocked，等人工处理
                    if a.no_progress >= db.policy.max_no_progress {
                        a.state = "blocked".into();
                    }
                }
            }
            self.push_event_locked(
                db,
                "node",
                "task.finished",
                Some(task_id),
                Some(&account),
                json!({"state": state.as_str()}),
            );
            Some(account)
        });
        out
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

    /// 最近 `since` 之后结束、且状态不是 done 的任务：`(账号, 状态, 错误文本)`。
    ///
    /// 给执行 agent 用。**只取结束时间晚于 `since` 的**，
    /// 是为了避免启机瞬间把历史失败全捞出来重新处理一遍 ——
    /// 那会在开机那一刻把所有 blocked 账号一起放跑，
    /// 连「有人手动停掉的号」也被放出来。
    ///
    /// 错误文本取 `result.error`；没有的话退回整个 result 的 JSON 串，
    /// 因为不同动作把原因放在不同位置（`error` / `reason` / `message`），
    /// 逐个字段去猜会漏。分类器只需要看文本，不需要结构化。
    pub fn recent_failed_tasks(&self, since: i64) -> Vec<(String, String, String)> {
        self.with(|db| {
            let mut v: Vec<(String, String, String)> = db
                .tasks
                .values()
                .filter(|t| {
                    t.finished_at.map(|f| f >= since).unwrap_or(false)
                        && t.state != "done"
                        && t.state != "cancelled"
                })
                .map(|t| {
                    let err = t
                        .result
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| t.result.to_string());
                    (t.task.account.clone(), t.state.clone(), err)
                })
                .collect();
            // 同一账号同一状态可能出现很多条，最后来的那条最能说明现状
            v.sort();
            v.dedup();
            v
        })
    }

    pub fn has_pending_for(&self, alias: &str) -> bool {
        self.with(|db| {
            db.tasks
                .values()
                .any(|t| t.task.account == alias && (t.state == "queued" || t.state == "running"))
        })
    }

    // ---- 历史裁剪 ----

    /// 裁剪历史，控制状态文件体积。
    ///
    /// 任务表与账本只增不减：六个账号 × 六条工作流，一天几百行，全塞进一个
    /// JSON 状态文件里，几个月后单次落盘就是几十兆，锁一长服务器就卡。
    ///
    /// 规则（宁可留多，不可留错）：
    /// - 排队中 / 执行中的任务永远不删；
    /// - 每个账号最近一条已结束任务必须留着 —— 面板的「最近任务」列、
    ///   调度器的最小间隔判断都靠它；
    /// - 其余已结束任务：早于 `keep_days` 天的删掉，再把超出 `keep_tasks` 条的从最旧的补删；
    /// - 账本只保留 `keep_days` 天，但**今天一条都不删**，否则「今日收益」会在凌晨变少。
    ///   `delta` 是落库时就算好的，删旧行不会改变今天的合计。
    pub fn prune(&self, now: i64, keep_days: i64, keep_tasks: usize) -> PruneReport {
        let keep_days = keep_days.max(1);
        let keep_tasks = keep_tasks.max(1);
        let cutoff = now - keep_days * 86_400;

        self.with(|db| {
            let mut report = PruneReport::default();

            // **单条任务的结果太大时截断它。**
            //
            // 2026-12-11 实测：`cor3-state.json` 长到 33MB，
            // 而 `tasks` 表 3018 条占了 32.9MB —— 平均每条 11KB，
            // 最大的几条 `mainline-status` 各 208KB。
            //
            // 原因：`mainline-status` 的 result 里塞了整份服务器拓扑
            // （`COR3_WS_MAP_DATA` 有十几个 server、几十条 connection，
            // 每条都带完整的 color / icon / 描述）。它是有用的诊断数据，
            // 但不该以这个体积永久留在状态文件里。
            //
            // 33MB × 每 400ms 全量落盘 = 每秒 80MB 的磁盘写入。
            // 那会把整个系统的响应拖垮，6 小时无人值守根本撑不住。
            //
            // 处理方式：超过 `MAX_RESULT_BYTES` 的 result 换成一条
            // **说明**，而不是整个丢掉 —— 丢掉的话事后查「那次任务
            // 到底读到了什么」就永远没有答案了。
            //
            // 判据用序列化后的字节数，不是字段数：字段多不一定大，
            // 而一个 `raw` 字符串可以几 MB。
            const MAX_RESULT_BYTES: usize = 8 * 1024;
            for t in db.tasks.values_mut() {
                if t.result.is_null() {
                    continue;
                }
                let size = serde_json::to_string(&t.result)
                    .map(|s| s.len())
                    .unwrap_or(0);
                if size <= MAX_RESULT_BYTES {
                    continue;
                }
                // 保留键名清单，让人知道原本有什么
                let keys: Vec<String> = t
                    .result
                    .as_object()
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                t.result = json!({
                    "truncated": true,
                    "reason": format!(
                        "原 result 有 {size} 字节，超过 {MAX_RESULT_BYTES} 的上限，\
                         已截断以免状态文件无限膨胀"
                    ),
                    "originalKeys": keys,
                    // 错误信息永远要留 —— 它是最小、也最有用的一段
                    "error": t.result.get("error").cloned().unwrap_or(Value::Null),
                });
                report.truncated += 1;
            }

            // 每个账号最后一条已结束任务：锁死
            let mut newest: HashMap<String, (i64, String)> = HashMap::new();
            for t in db.tasks.values().filter(|t| !t.is_open()) {
                let at = t.ended_at();
                let slot = newest
                    .entry(t.task.account.clone())
                    .or_insert_with(|| (at, t.task.id.clone()));
                if at >= slot.0 {
                    *slot = (at, t.task.id.clone());
                }
            }
            let protected: HashSet<String> = newest.into_values().map(|(_, id)| id).collect();

            let mut finished: Vec<(i64, String)> = db
                .tasks
                .values()
                .filter(|t| !t.is_open() && !protected.contains(&t.task.id))
                .map(|t| (t.ended_at(), t.task.id.clone()))
                .collect();
            finished.sort_by_key(|(at, _)| *at);

            let mut drop: HashSet<String> = finished
                .iter()
                .filter(|(at, _)| *at < cutoff)
                .map(|(_, id)| id.clone())
                .collect();

            // 按条数收口：算一下还剩多少，再从最旧的补删
            let mut remaining = db.tasks.len() - drop.len();
            if remaining > keep_tasks {
                for (_, id) in &finished {
                    if remaining <= keep_tasks {
                        break;
                    }
                    if drop.contains(id) {
                        continue;
                    }
                    drop.insert(id.clone());
                    remaining -= 1;
                }
            }
            for id in &drop {
                db.tasks.remove(id);
            }
            report.tasks = drop.len();

            let keep_from = cutoff.max(today_start(now));
            let before = db.ledger.len();
            db.ledger.retain(|l| l.at >= keep_from);
            report.ledger = before - db.ledger.len();

            if db.events.len() > EVENT_KEEP {
                let cut = db.events.len() - EVENT_KEEP;
                db.events.drain(0..cut);
                report.events = cut;
            }

            if !report.is_empty() {
                self.push_event_at(
                    db,
                    now,
                    "scheduler",
                    "state.pruned",
                    None,
                    None,
                    json!({
                        "tasks": report.tasks,
                        "ledger": report.ledger,
                        "events": report.events,
                        "keepDays": keep_days,
                        "keepTasks": keep_tasks,
                    }),
                );
            }
            report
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
        self.with(|db| self.push_event_at(db, now, source, kind, task_id, account, details));
    }

    /// 七个参数都是事件的必要字段，缺一个事件就不完整。
    /// 拆结构体只会让每个调用点多一次拼装，而这是内部函数、调用点很集中。
    #[allow(clippy::too_many_arguments)]
    fn push_event_at(
        &self,
        db: &mut Db,
        at: i64,
        source: &str,
        kind: &str,
        task_id: Option<&str>,
        account: Option<&str>,
        details: Value,
    ) {
        db.next_event_seq += 1;
        let seq = db.next_event_seq;
        if db.events.len() >= EVENT_KEEP {
            let cut = db.events.len() + 1 - EVENT_KEEP;
            db.events.drain(0..cut);
        }
        db.events.push(EventRow {
            seq,
            at,
            source: source.to_string(),
            kind: kind.to_string(),
            task_id: task_id.map(str::to_string),
            account_alias: account.map(str::to_string),
            details,
        });
    }

    /// 事件表上限。超了从最旧的整段丢掉，序号继续涨。
    fn push_event_locked(
        &self,
        db: &mut Db,
        source: &str,
        kind: &str,
        task_id: Option<&str>,
        account: Option<&str>,
        details: Value,
    ) {
        self.push_event_at(
            db,
            chrono::Utc::now().timestamp(),
            source,
            kind,
            task_id,
            account,
            details,
        );
    }

    pub fn paused(&self) -> bool {
        self.with(|db| db.paused)
    }

    pub fn set_paused(&self, paused: bool, reason: &str) {
        self.with(|db| {
            db.paused = paused;
            let kind = if paused { "paused" } else { "resumed" };
            self.push_event_locked(db, "admin", kind, None, None, json!({ "reason": reason }));
            // 暂停的同时清掉队列：留着的话恢复那一刻会一次性全放出去
            if paused {
                let n = self.cancel_queued_locked(
                    db,
                    chrono::Utc::now().timestamp(),
                    0,
                    "全局暂停，排队任务作废",
                );
                if n > 0 {
                    tracing::info!(count = n, "全局暂停：撤销排队任务");
                }
            }
        });
    }

    // ---- 空转告警 ----

    /// 当前卡住的工作流：账号 × 工作流最近连续失败达到 `STALL_STREAK`。
    pub fn stalled_workflows(&self) -> Vec<Stalled> {
        self.with(|db| stalled_locked(db, STALL_STREAK))
    }

    /// 给一条卡住的工作流落 `workflow.stalled` 事件，同一账号 × 同一工作流每天至多一条。
    ///
    /// 返回 true 表示这次真的写了。调度器每轮都会问一遍，去重直接回查事件表，
    /// 不另存状态：状态越少，重启和裁剪时越不容易对不上。
    /// 收整个 `&Stalled` 而不是几个散参数：四种告警的上报口形状一致，
    /// 事件里也就都能带上 `since`（这一串从什么时候开始）。
    pub fn report_stall_once(&self, s: &Stalled, now: i64) -> bool {
        self.with(|db| {
            let day_start = today_start(now);
            let already = db.events.iter().any(|e| {
                e.kind == "workflow.stalled"
                    && e.account_alias.as_deref() == Some(s.account.as_str())
                    && e.details.get("workflow").and_then(Value::as_str)
                        == Some(s.workflow.as_str())
                    && e.at >= day_start
            });
            if already {
                return false;
            }
            self.push_event_at(
                db,
                now,
                "scheduler",
                "workflow.stalled",
                None,
                Some(&s.account),
                json!({
                    "workflow": s.workflow,
                    "streak": s.streak,
                    "lastAt": s.last_at,
                    "since": s.since,
                }),
            );
            true
        })
    }

    // ---- 脚本跳过告警 ----

    /// 当前连着几轮都没真跑的脚本。
    pub fn skipping_books(&self) -> Vec<SkippingBook> {
        self.with(|db| skipping_locked(db))
    }

    /// 给一个连续在跳的脚本落 `playbook.skipping` 事件，同一脚本每天至多一条。
    ///
    /// 去重口径照 `report_stall_once`：回查事件表，不另存状态。
    /// 返回 true 表示这次真的写了。
    pub fn report_skipping_once(&self, book: &SkippingBook, now: i64) -> bool {
        self.with(|db| {
            let day_start = today_start(now);
            let already = db.events.iter().any(|e| {
                e.kind == "playbook.skipping"
                    && e.details.get("playbook").and_then(Value::as_str) == Some(book.name.as_str())
                    && e.at >= day_start
            });
            if already {
                return false;
            }
            self.push_event_at(
                db,
                now,
                "scheduler",
                "playbook.skipping",
                None,
                None,
                json!({
                    "playbook": book.name,
                    "streak": book.streak,
                    "skippedSteps": book.skipped,
                    "ranSteps": book.ran,
                    "skipRate": book.skip_rate(),
                    "lastTask": book.last_task,
                    "lastAt": book.last_at,
                    "since": book.since,
                    "accounts": book.accounts,
                }),
            );
            true
        })
    }

    // ---- 连续未达标告警 ----

    /// 当前连着几条都没达到预期的工作流（账号 × 工作流）。
    pub fn unmet_workflows(&self) -> Vec<UnmetWorkflow> {
        self.with(|db| unmet_locked(db))
    }

    /// 给一条连续未达标的工作流落 `expect.unmet` 事件，同一账号 × 同一工作流每天至多一条。
    ///
    /// 去重口径照 `report_stall_once`：回查事件表，不另存状态。
    /// **只是告警**：既不改任务状态，也不像空转那样停发——「余额没涨」不能停掉一条工作流，
    /// 那等于用一次没达到预期把功能关死（跟跳过那条一样的道理）。
    pub fn report_unmet_once(&self, u: &UnmetWorkflow, now: i64) -> bool {
        self.with(|db| {
            let day_start = today_start(now);
            let already = db.events.iter().any(|e| {
                e.kind == "expect.unmet"
                    && e.account_alias.as_deref() == Some(u.account.as_str())
                    && e.details.get("workflow").and_then(Value::as_str)
                        == Some(u.workflow.as_str())
                    && e.at >= day_start
            });
            if already {
                return false;
            }
            self.push_event_at(
                db,
                now,
                "scheduler",
                "expect.unmet",
                None,
                Some(&u.account),
                json!({
                    "workflow": u.workflow,
                    "streak": u.streak,
                    "metrics": u.metrics,
                    "lastTask": u.last_task,
                    "since": u.since,
                }),
            );
            true
        })
    }

    pub fn policy(&self) -> GuardPolicy {
        self.with(|db| db.policy.clone())
    }

    // ---- 「判得动却没带预期」告警 ----
    //
    // 采纳率那个百分比只在面板上看得见。没人盯面板的时候，「这一批任务全都没带 expect」
    // 不留任何痕迹：判定不会触发、事件不会落、日志里也没有一行——面板上「未达标 0」
    // 和「一切正常」长得一模一样。而这两件事的处置完全不同：一个是提示词退化了，
    // 一个是这条工作流本来就不产出余额。
    //
    // 所以让缺失自己吭声。口径上刻意比 `unmet` 更窄：
    // - 只看**判得动**的任务（动作里或脚本里有 `observe_status`），读不到数的任务
    //   既说明不了提示词退化，也说明不了它没退化；
    // - 跳过「按设计就不带预期」的工作流（调度器那四条 `expect: None`）。`monitor`
    //   每十分钟一条、自己就是读数那一步，把它算成「忘了写预期」等于给面板装一个
    //   从上线第一天就天天响的警报器——上一轮那个永远亮黄的采纳率就是同一个毛病。

    /// 当前连着几条「判得动却没带预期」的工作流（账号 × 工作流）。
    pub fn missing_expects(
        &self,
        reads_status: &std::collections::BTreeSet<String>,
        no_expect_by_design: &std::collections::BTreeSet<String>,
    ) -> Vec<MissingExpect> {
        self.with(|db| missing_locked(db, reads_status, no_expect_by_design))
    }

    /// 给一条「一直没带预期」的工作流落 `expect.missing` 事件，同一账号 × 同一工作流每天至多一条。
    ///
    /// 去重口径照 `report_unmet_once`：回查事件表，不另存状态。
    /// **只是告警**：不改任务状态、不停发。缺预期不是失败，是「这个数没法问责」。
    pub fn report_missing_once(&self, m: &MissingExpect, now: i64) -> bool {
        self.with(|db| {
            let day_start = today_start(now);
            let already = db.events.iter().any(|e| {
                e.kind == "expect.missing"
                    && e.account_alias.as_deref() == Some(m.account.as_str())
                    && e.details.get("workflow").and_then(Value::as_str)
                        == Some(m.workflow.as_str())
                    && e.at >= day_start
            });
            if already {
                return false;
            }
            self.push_event_at(
                db,
                now,
                "scheduler",
                "expect.missing",
                None,
                Some(&m.account),
                json!({
                    "workflow": m.workflow,
                    "streak": m.streak,
                    "lastTask": m.last_task,
                    "since": m.since,
                    "reads": m.reads,
                }),
            );
            true
        })
    }

    pub fn set_policy(&self, p: GuardPolicy) {
        self.with(|db| {
            db.policy = p;
        });
    }

    pub fn snapshot_for_planner(&self) -> Value {
        let now = chrono::Utc::now().timestamp();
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
                let day_start = today_start(now);
                let today: i64 = db
                    .ledger
                    .iter()
                    .filter(|l| &l.account_alias == alias && l.at >= day_start)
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

    /// 面板与 `/api/admin/overview` 的那一份快照。
    ///
    /// 不带脚本信息：`judgeable` 只看任务顶层动作。真实入口用 `overview_with`，
    /// 把脚本目录里「展开后能读数」的脚本名一起传进来——那是存储层拿不到的东西
    /// （`Store` 不认识文件路径，也不该在持锁期间读盘）。
    pub fn overview(&self) -> Value {
        self.overview_with(
            &std::collections::BTreeSet::new(),
            &std::collections::BTreeSet::new(),
        )
    }

    /// 同上，但把「哪些脚本展开后能读数」与「哪些工作流按设计就不带预期」一起交给
    /// `expect_rollup`。这两样存储层都拿不到：一个要读脚本目录，一个要知道调度器怎么排的活。
    ///
    /// 传空集合时行为和 `overview()` 完全一样：`playbook` 动作按判不动算，也就没有
    /// 「判得动却没带预期」可报——宁可在没有信息时什么都不说，也不按名字猜。
    /// 猜错的代价是那条告警指向一个不存在的问题（把 `monitor` 算成「忘了写预期」），
    /// 然后天天响、响到没人再看。
    pub fn overview_with(
        &self,
        reads_status: &std::collections::BTreeSet<String>,
        no_expect_by_design: &std::collections::BTreeSet<String>,
    ) -> Value {
        self.with(|db| {
            let now = chrono::Utc::now().timestamp();
            let nodes: Vec<Value> = {
                let mut v: Vec<&NodeRow> = db.nodes.values().collect();
                v.sort_by(|a, b| a.node_id.cmp(&b.node_id));
                v.iter()
                    .map(|n| {
                        json!({
                            "nodeId": n.node_id, "version": n.version, "envIds": n.env_ids,
                            "lastSeen": n.last_seen, "online": now - n.last_seen < 60,
                        })
                    })
                    .collect()
            };
            // 用同一个「今天零点」：面板的今日合计与精算结果对不上，
            // 八成是两处各算了一次本地时区。
            let day_start = today_start(now);
            let accounts: Vec<Value> = {
                let mut v: Vec<&AccountRow> = db.accounts.values().collect();
                v.sort_by(|a, b| a.alias.cmp(&b.alias));
                v.iter()
                    .map(|a| {
                        let today: i64 = db
                            .ledger
                            .iter()
                            .filter(|l| l.account_alias == a.alias && l.at >= day_start)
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
                            // 面板的「剧情进度」列要 `[305/400]` 里的分子。
                            //
                            // 那个数字不在 credits/renown 里，只能从
                            // `last_status.raw`（面板右上角的原始文本）里抠。
                            // 不暴露 raw 的话前端只能显示「—」——
                            // 而「剧情进度」恰恰是验收指标，不能看不见。
                            "statusRaw": a.last_status.as_ref().map(|s| s.raw.clone()),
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
            // **每个号最近一次主线回执**，不受上面 50 条窗口限制。
            //
            // 为什么单独给：面板的「主线进度」区要回答「这个号现在卡在哪」，
            // 而诊断任务（mainline-status）可能几十分钟前就跑完了 ——
            // 之后调度器又塞了十几条 keep-alive / monitor，把 50 条窗口填满，
            // 于是主线回执被挤出去，面板只能显示「—」。
            //
            // 那个「—」会让人以为「没跑过主线」，而实际是跑过、只是看不见。
            // 这类「数据在，但看不见」比没数据更误导。
            // **每个号最近一次「有 WS 回执」的主线任务**，不受 tasks 50 条窗口限制。
            //
            // 挑法有个讲究（2026-12-11 修）：
            // 第一版取「最新一条有 result 的主线任务」，于是面板上全「—」——
            // 因为最新那条往往是个失败的 `mainline-loadout-hack`，
            // 它没有 `COR3_*` 回执，面板读不到 hackTools / servers。
            //
            // 现在按优先级挑：
            //   1. 成功的、带 `COR3_` 回执的（最好是 mainline-status 那种诊断）
            //   2. 失败的也留着 —— 它标明了卡点，但没有回执就只是「一条错误」
            //
            // 判据用「result 里有没有 COR3_ 开头的键」，不是「任务 state 是不是 done」：
            // 有些诊断任务 done 但没回执（脚本早早失败），那种对面板没用。
            let mainline: Vec<Value> = {
                let has_receipt = |v: &Value| {
                    v.as_object()
                        .map(|m| m.keys().any(|k| k.starts_with("COR3_")))
                        .unwrap_or(false)
                };
                let mut best: std::collections::BTreeMap<&str, (&TaskRow, u8)> =
                    std::collections::BTreeMap::new();
                for t in db.tasks.values() {
                    let is_mainline_task = t.task.kind == cor3_common::TaskKind::Mainline
                        || t.task.actions.iter().any(|a| {
                            matches!(a, cor3_common::Action::Playbook { name, .. }
                                     if name.starts_with("mainline"))
                        });
                    if !is_mainline_task || t.result.is_null() {
                        continue;
                    }
                    // 分越高越优先：有回执且成功 = 2，有回执但失败 = 1，其他 = 0
                    let rank = match (has_receipt(&t.result), t.state == "done") {
                        (true, true) => 2u8,
                        (true, false) => 1,
                        _ => 0,
                    };
                    // 只有状态非空的任务才进榜：用户手动 cancelled 的、还在排队的都不要
                    if t.state == "queued" || t.state == "running" || t.state == "cancelled" {
                        continue;
                    }
                    best.entry(t.task.account.as_str())
                        .and_modify(|(old, old_rank)| {
                            // 先比等级，同等级再比时间
                            if rank > *old_rank
                                || (rank == *old_rank && t.created_at > old.created_at)
                            {
                                *old = t;
                                *old_rank = rank;
                            }
                        })
                        .or_insert((t, rank));
                }
                best.into_iter()
                    .map(|(alias, (t, rank))| {
                        json!({
                            "account": alias,
                            "id": t.task.id,
                            "state": t.state,
                            "createdAt": t.created_at,
                            "hasReceipt": rank >= 1,
                            "result": t.result,
                        })
                    })
                    .collect()
            };
            // 面板用的操作记忆。和总管看到的是同一份内容，
            // 只是这里不截断排序（面板会自己排）。
            let lessons: Vec<Value> = {
                let mut v: Vec<&LessonRow> = db.lessons.iter().collect();
                // 和 `lessons_for_planner` 同一个顺序（失败优先），
                // 面板和总管看到的东西必须一致。
                v.sort_by(|a, b| {
                    a.ok.cmp(&b.ok)
                        .then(b.attempts.cmp(&a.attempts))
                        .then(b.at.cmp(&a.at))
                });
                v.into_iter()
                    .map(|l| {
                        json!({
                            "node": l.node,
                            "ok": l.ok,
                            "triedBy": l.tried_by,
                            "why": l.why,
                            "at": l.at,
                            "attempts": l.attempts,
                        })
                    })
                    .collect()
            };
            let events: Vec<Value> = db
                .events
                .iter()
                .rev()
                .take(100)
                .map(|e| {
                    json!({
                        "seq": e.seq, "at": e.at, "source": e.source, "kind": e.kind,
                        "taskId": e.task_id, "account": e.account_alias, "details": e.details,
                    })
                })
                .collect();
            // 总管健康度。这里不能调 planner_health()：那会再拿一次锁。
            // 跨天顺手清零，免得凌晨面板还显示昨天的调用次数。
            let today_key = chrono::Local::now().format("%Y-%m-%d").to_string();
            if db.planner_day != today_key {
                db.planner_day = today_key;
                db.planner_calls = 0;
            }
            let planner = json!({
                "ok": db.planner_fail_streak == 0,
                "alert": db.planner_fail_streak >= PLANNER_ALERT_STREAK,
                "consecutiveFailures": db.planner_fail_streak,
                "lastError": db.planner_last_error,
                "lastErrorAt": db.planner_last_error_at,
                "lastOkAt": db.planner_last_ok_at,
                "lastModel": db.planner_last_model,
                "fallbackUsed": db.planner_fallback_used,
                "budget": {
                    "day": db.planner_day,
                    "used": db.planner_calls,
                    "limit": db.planner_daily_limit.max(1),
                    "exhausted": db.planner_calls >= db.planner_daily_limit.max(1),
                },
            });
            // 四种告警各算一遍，然后同一份数据出两个形状：
            // 分组原样的四组数组（兼容老调用方）+ 合成好的 `alerts`（面板只看这个）。
            // 分成两次算会把「同一份数据」这句话变成谎话——两处只要有一处口径漂了，
            // 「四组合起来正好等于 alerts」就不再成立，而那正是这轮要钉住的东西。
            let stalled = stalled_locked(db, STALL_STREAK);
            let skipping = skipping_locked(db);
            let unmet = unmet_locked(db);
            let missing = missing_locked(db, reads_status, no_expect_by_design);
            let alerts = alerts_from(&stalled, &skipping, &unmet, &missing);
            json!({
                "paused": db.paused,
                "policyVersion": db.policy.version,
                "nodes": nodes,
                "accounts": accounts,
                "workflows": workflow_rollup(db),
                "playbooks": playbook_rollup(db, now, &skipping),
                "expects": expect_rollup(
                    db,
                    now,
                    reads_status,
                    &unmet,
                    &missing,
                ),
                "planner": planner,
                "stalled": stalled.iter().map(Stalled::to_json).collect::<Vec<_>>(),
                // 待处理清单：服务器排好序、合好并，面板只负责写成中文。
                "alertsCount": alerts.len(),
                "alerts": alerts,
                "tasks": tasks,
                "mainline": mainline,
                // 操作记忆：哪个节点试过、成没成、谁试的。
                // 面板要能看到 —— 否则「AI 在不在重复踩坑」这件事没人监督得了。
                "lessons": lessons,
                "events": events,
                "ledger": db.ledger.iter().rev().take(50).collect::<Vec<_>>(),
            })
        })
    }
}

/// 任务属于哪条工作流。
///
/// 调度器发的任务 id 固定是 `账号-工作流-时间槽`（slot 是纯数字），
/// 工作流名从中段取；别人手工塞的任务（id 随便起）退回任务类型。
/// 别用 `id.contains(name)` 反推——`keep-alive` 与 `alive` 会互相误伤。
pub fn workflow_of(task: &Task) -> String {
    let prefix = format!("{}-", task.account);
    let Some(rest) = task.id.strip_prefix(&prefix) else {
        return task.kind.as_str().to_string();
    };
    match rest.rsplit_once('-') {
        Some((name, slot)) if !name.is_empty() && slot.chars().all(|c| c.is_ascii_digit()) => {
            name.to_string()
        }
        _ => task.kind.as_str().to_string(),
    }
}

/// 一条账号 × 工作流的累计口径。
#[derive(Default)]
struct WfAcc {
    total: i64,
    done: i64,
    failed: i64,
    cancelled: i64,
    /// 只累加同时有 started_at 与 finished_at 的任务，平均耗时才有意义。
    dur_sum: i64,
    dur_n: i64,
    last_at: Option<i64>,
    last_state: String,
}

impl WfAcc {
    fn add(&mut self, other: &WfAcc) {
        self.total += other.total;
        self.done += other.done;
        self.failed += other.failed;
        self.cancelled += other.cancelled;
        self.dur_sum += other.dur_sum;
        self.dur_n += other.dur_n;
        if other.last_at > self.last_at {
            self.last_at = other.last_at;
            self.last_state = other.last_state.clone();
        }
    }

    /// 撤销的任务不算分母：暂停期间排队被作废，不该把成功率拉到 0。
    fn judged(&self) -> i64 {
        self.total - self.cancelled
    }

    fn rate(&self) -> Option<i64> {
        match self.judged() {
            0 => None,
            n => Some((self.done as f64 * 100.0 / n as f64).round() as i64),
        }
    }

    fn avg_secs(&self) -> Option<i64> {
        match self.dur_n {
            0 => None,
            n => Some((self.dur_sum as f64 / n as f64).round() as i64),
        }
    }

    /// 空转：跑过至少三次、一次都没成。间隔再密也只是在烧浏览器。
    fn spinning(&self) -> bool {
        self.judged() >= 3 && self.done == 0
    }

    fn to_json(&self) -> Value {
        json!({
            "total": self.total,
            "done": self.done,
            "failed": self.failed,
            "cancelled": self.cancelled,
            "successRate": self.rate(),
            "avgSecs": self.avg_secs(),
            "spinning": self.spinning(),
            "lastAt": self.last_at,
            "lastState": if self.last_state.is_empty() { Value::Null } else { json!(self.last_state) },
        })
    }
}

/// 每个账号 × 每条工作流的成功率与平均耗时，再按工作流汇总。
///
/// 排序把有问题的放前面：空转优先，其次成功率低的，再按次数和名字，
/// 面板从上往下看就是「先调哪条间隔、先修哪条」的顺序。
fn workflow_rollup(db: &Db) -> Vec<Value> {
    let mut per: HashMap<(String, String), WfAcc> = HashMap::new();
    for t in db.tasks.values() {
        // 排队中 / 执行中还没结果，算进去会把平均值拉低
        if t.is_open() {
            continue;
        }
        let e = per
            .entry((t.task.account.clone(), workflow_of(&t.task)))
            .or_default();
        e.total += 1;
        match t.state.as_str() {
            "done" => e.done += 1,
            "cancelled" => e.cancelled += 1,
            // failed / unknown / blocked 都算没成
            _ => e.failed += 1,
        }
        if let (Some(s), Some(f)) = (t.started_at, t.finished_at) {
            if f >= s {
                e.dur_sum += f - s;
                e.dur_n += 1;
            }
        }
        let ended = t.ended_at();
        if e.last_at.map(|l| ended >= l).unwrap_or(true) {
            e.last_at = Some(ended);
            e.last_state = t.state.clone();
        }
    }

    let mut by_wf: HashMap<String, Vec<(String, WfAcc)>> = HashMap::new();
    for ((account, wf), acc) in per {
        by_wf.entry(wf).or_default().push((account, acc));
    }

    let mut out: Vec<Value> = by_wf
        .into_iter()
        .map(|(wf, mut rows)| {
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            let mut agg = WfAcc::default();
            let accounts: Vec<Value> = rows
                .iter()
                .map(|(account, acc)| {
                    agg.add(acc);
                    let mut v = acc.to_json();
                    v["account"] = json!(account);
                    v
                })
                .collect();
            let mut v = agg.to_json();
            v["workflow"] = json!(wf);
            v["accounts"] = Value::Array(accounts);
            v
        })
        .collect();

    out.sort_by(|a, b| {
        let key = |v: &Value| {
            (
                // 空转排最前
                !v["spinning"].as_bool().unwrap_or(false),
                // 没跑过的（rate 为 null）排在有数据的后面
                v["successRate"].as_i64().unwrap_or(999),
                -v["total"].as_i64().unwrap_or(0),
                v["workflow"].as_str().unwrap_or("").to_string(),
            )
        };
        key(a).cmp(&key(b))
    });
    out
}

/// 一个脚本累计跑了多少次、走了几步、跳过多少步。
#[derive(Default)]
struct BookAcc {
    /// 被执行器加载了几次（同一个脚本在一份任务里被调两次就算两次）。
    runs: i64,
    /// 真跑了的步数（不含跳过的）。
    ran: i64,
    /// 因为参数没填上而整步跳过的次数。
    skipped: i64,
    last_at: Option<i64>,
    last_task: String,
    accounts: Vec<String>,
    /// 最近几次「跳过」的任务，最多留三条：再多面板上也没人看。
    recent: Vec<Value>,
}

impl BookAcc {
    fn steps(&self) -> i64 {
        self.ran + self.skipped
    }

    /// 跳过比例。一步都没走（脚本第一步就失败了）时返回 `None`——
    /// 那不是「跳过 0%」，是「压根没跑起来」，两种要分开说。
    fn skip_rate(&self) -> Option<i64> {
        match self.steps() {
            0 => None,
            n => Some((self.skipped as f64 * 100.0 / n as f64).round() as i64),
        }
    }

    fn to_json(&self, name: &str) -> Value {
        let mut recent = self.recent.clone();
        recent.sort_by_key(|v| std::cmp::Reverse(v["at"].as_i64().unwrap_or(0)));
        recent.truncate(3);
        json!({
            "name": name,
            "runs": self.runs,
            "ranSteps": self.ran,
            "skippedSteps": self.skipped,
            "skipRate": self.skip_rate(),
            // 一步都没走：不是跳过，是加载完就失败，比跳过更该修
            "noSteps": self.steps() == 0,
            "skipping": self.skipped > 0,
            "lastAt": self.last_at,
            "lastTask": if self.last_task.is_empty() { Value::Null } else { json!(self.last_task) },
            "accounts": self.accounts,
            "recentSkips": recent,
        })
    }
}

/// 按脚本名汇总「跑了多少、跳过了多少」。
///
/// `skippedSteps` 以前只躺在每条任务的回执里：一条任务看着 `done`，
/// 实际那几步因为 `${单号}` 没填上整步跳过了——什么都没做，却是绿的。
/// 单看一条任务看不出来（「跳过 2 步」也可能是脚本本来就这么设计的），
/// 按脚本名累计才看得出来：同一份脚本连着跳过，就是总管一直没把参数给对。
///
/// 数据源就是已结束任务的结果（`result.playbooks`），不另存新状态：
/// 这样历史任务立刻就能统计进来，也不用担心新字段和旧状态文件对不上。
///
/// `skipping` 由调用方算好传进来：概览要拿同一份「连着几轮在跳」同时喂告警清单，
/// 各算一遍会得到两个相等的数组，但没人能保证以后也相等。
fn playbook_rollup(db: &Db, now: i64, skipping: &[SkippingBook]) -> Value {
    let day_start = today_start(now);
    let mut per: HashMap<String, BookAcc> = HashMap::new();
    let mut today_skipped: i64 = 0;
    let mut total_skipped: i64 = 0;

    for t in db.tasks.values() {
        // 排队中 / 执行中的还没有结果，统计进去只会让比例跳来跳去
        if t.is_open() {
            continue;
        }
        let Some(books) = t.result.get("playbooks").and_then(Value::as_array) else {
            continue;
        };
        let at = t.ended_at();
        for b in books {
            let Some(name) = b.get("name").and_then(Value::as_str) else {
                continue;
            };
            let ran = b.get("ran").and_then(Value::as_i64).unwrap_or(0);
            let skipped = b.get("skipped").and_then(Value::as_i64).unwrap_or(0);
            total_skipped += skipped;
            if at >= day_start {
                today_skipped += skipped;
            }
            let acc = per.entry(name.to_string()).or_default();
            acc.runs += 1;
            acc.ran += ran;
            acc.skipped += skipped;
            if !acc.accounts.iter().any(|a| a == &t.task.account) {
                acc.accounts.push(t.task.account.clone());
            }
            if acc.last_at.map(|l| at >= l).unwrap_or(true) {
                acc.last_at = Some(at);
                acc.last_task = t.task.id.clone();
            }
            if skipped > 0 {
                let mut row = json!({
                    "taskId": t.task.id,
                    "account": t.task.account,
                    "skipped": skipped,
                    "at": at,
                });
                // 回执是外部输入，参数快照在服务器侧**再压一次**：
                // 节点那一份已经打过渡码，但服务器不能只信一次。
                // 只有回执里真带了 args 才写这个键——老任务没有，面板要能分清
                // 「那时候回执没带参数」与「带了但是空的」，后者才是结论。
                if let Some(raw) = b.get("args") {
                    row["args"] = cor3_common::args_snapshot(raw);
                }
                acc.recent.push(row);
            }
        }
    }

    let mut rows: Vec<(String, BookAcc)> = per.into_iter().collect();
    for (_, acc) in rows.iter_mut() {
        acc.accounts.sort();
    }
    // 跳过比例高的排最前：那一列才是「派了但没真跑」，次数多只是勤快。
    // 中间是「一步没跑」——不是跳过，是加载完就失败，比跳过更该修；
    // 最后才是老老实实跑完、一步没跳的。
    rows.sort_by(|a, b| {
        let key = |(_, acc): &(String, BookAcc)| {
            let rank = if acc.skipped > 0 {
                0
            } else if acc.steps() == 0 {
                1
            } else {
                2
            };
            (
                rank,
                -(acc.skip_rate().unwrap_or(0)),
                -acc.skipped,
                -acc.runs,
            )
        };
        key(a).cmp(&key(b)).then_with(|| a.0.cmp(&b.0))
    });

    let books: Vec<Value> = rows.iter().map(|(name, acc)| acc.to_json(name)).collect();
    // 「连着几轮都在跳」与上面的累计是两回事：累计高可能只是跑得多，
    // 连续三轮才说明总管一直没把参数给对。这里一并给出去，面板直接点名。
    let flagged: Vec<Value> = skipping.iter().map(SkippingBook::to_json).collect();
    json!({
        "todaySkipped": today_skipped,
        "totalSkipped": total_skipped,
        "skipping": books.iter().filter(|b| b["skipping"] == json!(true)).count(),
        "flaggedCount": flagged.len(),
        "flagged": flagged,
        "streak": SKIP_STREAK,
        "books": books,
    })
}

/// expect 判定的计数：达标几条、没达标几条、判不出来几条。
#[derive(Default)]
struct ExpectTally {
    checked: i64,
    met: i64,
    unmet: i64,
    unknown: i64,
}

impl ExpectTally {
    fn add(&mut self, met: Option<bool>) {
        self.checked += 1;
        match met {
            Some(true) => self.met += 1,
            Some(false) => self.unmet += 1,
            // 结果里没有该指标 / 没有可比的前值：判不出来就记 null，不猜
            None => self.unknown += 1,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "checked": self.checked,
            "met": self.met,
            "unmet": self.unmet,
            "unknown": self.unknown,
        })
    }
}

/// 这条任务跑完会不会有可比读数：顶层有没有 `observe_status`，或者调的脚本展开后有没有。
///
/// 只看顶层动作会漏掉 `{"do":"playbook","name":"market-refresh"}` 这类任务——
/// 它跑起来真读了一次余额，只是那一步藏在脚本文件里。`reads_status` 由调用方
/// （`crate::playbooks_reading_status` 读服务器本机脚本目录）给出，存储层自己不去读盘。
///
/// 脚本名不在集合里（文件缺失、解析不了、或者那份脚本确实不读数）都按判不动算：
/// 分母宁可偏小，也不虚高。
fn task_reads_status(task: &Task, reads_status: &std::collections::BTreeSet<String>) -> bool {
    task.actions.iter().any(|a| match a {
        Action::ObserveStatus => true,
        Action::Playbook { name, .. } => reads_status.contains(name),
        _ => false,
    })
}

/// expect 判定的汇总：今天 / 累计各达标几条，最近哪几条没达标。
///
/// 判定本身只写进单条任务的 `result.expectMet`，**不改任务状态**——「余额没涨」不是任务失败，
/// 把它改成 `failed` 会连带触发 G9 与空转停发，等于用一次没达到预期停掉整条工作流。
/// 但只记在单条任务里等于没记：面板的任务表把 `result` 截到 90 个字符，
/// `expectMet` 永远在后半截，于是一条「说成功了、其实什么都没发生」的任务，
/// 跟正常跑完的在面板上长得一模一样。
///
/// 所以这里数一遍，并把最近没达标的几条点名（带上没满足的那条子句）：
/// 数字进概览，点名进悬停——只记录的东西，得有人能看见才算记录。
fn expect_rollup(
    db: &Db,
    now: i64,
    reads_status: &std::collections::BTreeSet<String>,
    unmet_rows: &[UnmetWorkflow],
    missing_rows: &[MissingExpect],
) -> Value {
    let day_start = today_start(now);
    let mut today = ExpectTally::default();
    let mut total = ExpectTally::default();
    let mut unmet: Vec<Value> = vec![];
    // 今天已结束的任务总数：采纳率的分母。没带 expect 的也数——要看的正是「有多少没带」
    let mut ended = 0i64;
    // 其中「本来就判得动」的那些：跑完有余额/名望/进度可比（`task_reads_status`）。
    // monitor（只读数、没有前后可比）、keep-alive（成功标准是「没被踢」）这类结构上不可能带预期，
    // 把它们算进分母，那个比例天生偏低、永远够不到 10%。
    let mut judgeable = 0i64;

    for t in db.tasks.values() {
        if t.is_open() {
            continue;
        }
        let at = t.ended_at();
        if at >= day_start {
            ended += 1;
            if task_reads_status(&t.task, reads_status) {
                judgeable += 1;
            }
        }
        // 只有设了 expect 的任务才有这个字段。没设的不进分母，
        // 否则「达标率」会被一堆本来就没有预期的任务稀释掉。
        let Some(v) = t.result.get("expectMet") else {
            continue;
        };
        let met = v.get("met").and_then(Value::as_bool);
        total.add(met);
        if at >= day_start {
            today.add(met);
        }
        if met == Some(false) {
            let failed: Vec<Value> = v
                .get("details")
                .and_then(Value::as_array)
                .map(|ds| {
                    ds.iter()
                        .filter(|d| d.get("met").and_then(Value::as_bool) == Some(false))
                        .take(3)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            unmet.push(json!({
                "taskId": t.task.id,
                "account": t.task.account,
                "at": at,
                "failed": failed,
            }));
        }
    }

    unmet.sort_by_key(|v| std::cmp::Reverse(v["at"].as_i64().unwrap_or(0)));
    let unmet_count = unmet.len() as i64;
    unmet.truncate(3);

    // 「总管到底给多少任务带了 expect」。
    //
    // 上一轮留了个待办：加「连续未达标」告警之前先量一下采纳率——如果模型根本不给 expect，
    // 那条告警就是一段永远不触发的死代码，看着和「一切正常」一模一样。
    // 与其等人去数状态文件，不如把这两个数放进概览。
    //
    // 这里给**两个**分母，因为「采纳率低」有两件完全不同的事：
    // - `ended`：今天跑完的全部任务。这是最老实的口径，但里面九成是 monitor / keep-alive
    //   这类结构上不可能带预期的任务（一个自己就是读数那一步，一个的成功标准是「没被踢」），
    //   于是这个比例天生个位数，面板上「<10% 标黄」那条线永远亮着，亮得没意义。
    // - `judgeable`：其中跑完真有余额/名望/进度可比的（`task_reads_status`：顶层或脚本里
    //   有 `observe_status`），它们才是「本来就判得动」的。`judgeableRate` 才是提示词该被问责的那个数。
    // 两个都留着：只留后者会掩盖「一半任务压根不产生可比读数」这件事。
    let rate = |num: i64, den: i64| -> Value {
        if den == 0 {
            Value::Null
        } else {
            json!((num * 100 + den / 2) / den)
        }
    };

    let flagged: Vec<Value> = unmet_rows.iter().map(UnmetWorkflow::to_json).collect();
    let missing: Vec<Value> = missing_rows.iter().map(MissingExpect::to_json).collect();
    json!({
        "today": today.to_json(),
        "total": total.to_json(),
        "adoption": {
            "ended": ended,
            "checked": today.checked,
            "rate": rate(today.checked, ended),
            "judgeable": judgeable,
            "judgeableRate": rate(today.checked, judgeable),
        },
        "unmetCount": unmet_count,
        "unmet": unmet,
        "flaggedCount": flagged.len(),
        "flagged": flagged,
        "streak": UNMET_STREAK,
        // 「判得动却没带预期」：采纳率那个数的告警版本。它比 `flagged` 更靠前一步——
        // `flagged` 说「预期没达到」，这里说「压根没有预期可比」，后者才指向提示词。
        "missingCount": missing.len(),
        "missing": missing,
        "missingStreak": MISSING_STREAK,
    })
}

/// 连续几条「未达标」才算「这条工作流的预期一直是空的」。
///
/// 三条，和空转、跳过同一个阈值：一次没达到预期可能只是这一轮行情不好，
/// 连着三条同样的预期都没达到，要么这条工作流本身不产出，要么那个预期写错了。
pub const UNMET_STREAK: i64 = 3;

/// 一条连着几条都没达到预期的工作流（账号 × 工作流）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmetWorkflow {
    pub account: String,
    pub workflow: String,
    pub streak: i64,
    pub last_task: String,
    pub last_at: i64,
    /// 这一串连续的**第一条**是什么时候结束的。
    ///
    /// `last_at` 说「最近一次」，这个说「从什么时候开始」——面板的告警带子按它排序，
    /// 四条同时亮的时候先看拖得最久的那条。只看 streak 的话，三条一分钟前和三条
    /// 一整天前长得一模一样。
    pub since: i64,
    /// 最近这条任务里没满足的指标名（去重、最多三个）。
    pub metrics: Vec<String>,
}

impl UnmetWorkflow {
    fn to_json(&self) -> Value {
        json!({
            "account": self.account,
            "workflow": self.workflow,
            "streak": self.streak,
            "lastTask": self.last_task,
            "lastAt": self.last_at,
            "since": self.since,
            "metrics": self.metrics,
        })
    }
}

/// 算出所有「连着几条都没达到预期」的工作流。
///
/// 口径（与空转那套对齐，只有一处刻意不同）：
/// - 只数**判得出来**的任务：`met: false` 计数，`met: true` 立刻清零；
/// - `met: null`（结果里没这个指标、或没有前值）**既不计数也不清零**——
///   判不出来既不是达标也不是没达标，让它清零的话，一条忘了带 `observe_status`
///   的任务就能把连续洗白，等于这条告警永远指不到真问题；
/// - 没设 expect 的任务（结果里连 `expectMet` 都没有）不进这条时间线，
///   否则调度器每十分钟派的 monitor 会把「连续」冲得毫无意义。
fn unmet_locked(db: &Db) -> Vec<UnmetWorkflow> {
    // 先按账号 × 工作流分组，组内按结束时间排；同一时刻用 id 兜底，否则「连续」是随机的
    let mut per: HashMap<(String, String), Vec<&TaskRow>> = HashMap::new();
    for t in db.tasks.values() {
        if t.is_open() || !t.result.get("expectMet").is_some() {
            continue;
        }
        per.entry((t.task.account.clone(), workflow_of(&t.task)))
            .or_default()
            .push(t);
    }

    let mut out = vec![];
    for ((account, workflow), mut rows) in per {
        rows.sort_by_key(|t| (t.ended_at(), t.created_at, t.task.id.clone()));
        let mut streak = 0;
        let mut metrics: Vec<String> = vec![];
        let mut last_task = String::new();
        let mut last_at = 0;
        let mut since = 0;
        for t in rows.iter().rev() {
            let met = t.result["expectMet"].get("met").and_then(Value::as_bool);
            match met {
                Some(false) => {
                    streak += 1;
                    // 倒着走：每数一条就更新一次，走完留下的就是这一串里最早的那条
                    since = t.ended_at();
                    if last_task.is_empty() {
                        last_task = t.task.id.clone();
                        last_at = t.ended_at();
                        metrics = failed_metrics(&t.result["expectMet"]);
                    }
                }
                // 达标就把连续打断：修好了就该消失，不能挂一辈子
                Some(true) => break,
                // 判不出来：既不计数也不打断
                None => continue,
            }
        }
        if streak >= UNMET_STREAK {
            out.push(UnmetWorkflow {
                account,
                workflow,
                streak,
                last_task,
                last_at,
                since,
                metrics,
            });
        }
    }
    // 连续得最多的排最前，其次最近发生的
    out.sort_by(|a, b| {
        b.streak
            .cmp(&a.streak)
            .then_with(|| b.last_at.cmp(&a.last_at))
            .then_with(|| a.account.cmp(&b.account))
            .then_with(|| a.workflow.cmp(&b.workflow))
    });
    out
}

/// 连续几条「判得动却没带预期」才算「提示词退化了」。
///
/// 三条，和空转、跳过、未达标同一个阈值。一条没带可能只是模型这一轮偷懒，
/// 连着三条说明提示词第 7 条没被采纳——那时候 `expect` 判定整条链路就是空转的。
pub const MISSING_STREAK: i64 = 3;

/// 一条连着几条都没带预期、但明明判得动的工作流（账号 × 工作流）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingExpect {
    pub account: String,
    pub workflow: String,
    pub streak: i64,
    pub last_task: String,
    pub last_at: i64,
    /// 这一串连续的**第一条**是什么时候结束的（面板按它排告警顺序，见 `UnmetWorkflow::since`）。
    pub since: i64,
    /// 这几条任务靠什么读数（`observe_status` 或脚本名，去重、最多三个）。
    /// 面板上写出来，才好判断「它明明读得到数」。
    pub reads: Vec<String>,
}

impl MissingExpect {
    fn to_json(&self) -> Value {
        json!({
            "account": self.account,
            "workflow": self.workflow,
            "streak": self.streak,
            "lastTask": self.last_task,
            "lastAt": self.last_at,
            "since": self.since,
            "reads": self.reads,
        })
    }
}

/// 算出所有「连着几条都没带预期」的工作流。
///
/// 口径（和 `unmet_locked` 对齐，只有一处不同）：
/// - 只数**判得动**的任务：动作里（或它调的脚本展开后）有 `observe_status`。
///   读不到数的任务直接不进这条时间线——它既说明不了提示词退化，也说明不了它没退化；
/// - `no_expect_by_design` 里的工作流整条跳过：`monitor` / `keep-alive` 这些是
///   我们自己决定不写预期的（一个自己就是读数那一步，一个的成功标准是「没被踢」），
///   把它们算成「忘了写预期」，这条告警从上线第一天起就天天响；
/// - 带了 `expect` 的任务立刻清零——模型又开始写了，横幅就该自己消失；
/// - 没带 `expect` 的判得动任务 +1。
fn missing_locked(
    db: &Db,
    reads_status: &std::collections::BTreeSet<String>,
    no_expect_by_design: &std::collections::BTreeSet<String>,
) -> Vec<MissingExpect> {
    let mut per: HashMap<(String, String), Vec<&TaskRow>> = HashMap::new();
    for t in db.tasks.values() {
        if t.is_open() {
            continue;
        }
        let workflow = workflow_of(&t.task);
        if no_expect_by_design.contains(&workflow) {
            continue;
        }
        if !task_reads_status(&t.task, reads_status) {
            continue;
        }
        per.entry((t.task.account.clone(), workflow))
            .or_default()
            .push(t);
    }

    let mut out = vec![];
    for ((account, workflow), mut rows) in per {
        rows.sort_by_key(|t| (t.ended_at(), t.created_at, t.task.id.clone()));
        let mut streak = 0;
        let mut last_task = String::new();
        let mut last_at = 0;
        let mut since = 0;
        let mut reads: Vec<String> = vec![];
        for t in rows.iter().rev() {
            // 带了预期就打断：这里看的是**任务自己声明了没有**，不是判没判得出来。
            // 声明了却判不出来是另一件事（`unmet` 那边按 `met: null` 不计数），
            // 而「提示词到底有没有写」只有这一个来源。
            if t.task.expect.is_some() {
                break;
            }
            streak += 1;
            since = t.ended_at();
            if last_task.is_empty() {
                last_task = t.task.id.clone();
                last_at = t.ended_at();
                reads = read_sources(&t.task, reads_status);
            }
        }
        if streak >= MISSING_STREAK {
            out.push(MissingExpect {
                account,
                workflow,
                streak,
                last_task,
                last_at,
                since,
                reads,
            });
        }
    }
    // 连续得最多的排最前，其次最近发生的（和未达标同一套排序）
    out.sort_by(|a, b| {
        b.streak
            .cmp(&a.streak)
            .then_with(|| b.last_at.cmp(&a.last_at))
            .then_with(|| a.account.cmp(&b.account))
            .then_with(|| a.workflow.cmp(&b.workflow))
    });
    out
}

/// 一条任务靠什么读到数：顶层 `observe_status` 记成 `observe_status`，
/// 脚本动作记成脚本名。去重、最多三个——横幅上要能一眼看完。
fn read_sources(task: &Task, reads_status: &std::collections::BTreeSet<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for a in &task.actions {
        let name = match a {
            Action::ObserveStatus => "observe_status".to_string(),
            Action::Playbook { name, .. } if reads_status.contains(name) => name.clone(),
            _ => continue,
        };
        if !out.iter().any(|x| x == &name) {
            out.push(name);
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// 一条判定里没满足的指标名，去重、最多三个。面板横幅上写「credits」比写整条子句好读。
fn failed_metrics(verdict: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for d in verdict
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if d.get("met").and_then(Value::as_bool) != Some(false) {
            continue;
        }
        let Some(m) = d.get("metric").and_then(Value::as_str) else {
            continue;
        };
        if !out.iter().any(|x| x == m) {
            out.push(m.to_string());
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// 连续几条失败算「这条工作流卡住了」。
///
/// 三条是个折中：一条失败可能只是页面慢，两条还可能是运气，
/// 三条连着一条没成，按原间隔继续发就只是在烧浏览器了。
pub const STALL_STREAK: i64 = 3;

/// 一条卡住的工作流。只用于提示与调度器跳过，不改任何任务状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stalled {
    pub account: String,
    pub workflow: String,
    /// 最近连续失败的条数（撤销的不算，也不打断）。
    pub streak: i64,
    /// 这一串连续里**最近**那条任务的 id。
    ///
    /// 面板的告警行悬停时要能说出「是哪条任务把它拖成这样的」——没有它就得回任务表里翻。
    /// 另外三种告警（跳过 / 未达标 / 缺预期）早就有这个字段，空转是最后补上的一个。
    pub last_task: String,
    pub last_at: i64,
    /// 这一串连续的**第一条**是什么时候结束的（面板按它排告警顺序，见 `UnmetWorkflow::since`）。
    pub since: i64,
}

impl Stalled {
    fn to_json(&self) -> Value {
        json!({
            "account": self.account,
            "workflow": self.workflow,
            "streak": self.streak,
            "lastTask": self.last_task,
            "lastAt": self.last_at,
            "since": self.since,
        })
    }
}

/// 算出所有卡住的工作流。
///
/// 口径与 `workflow_rollup` 保持一致：`failed` / `unknown` / `blocked` 都算没成；
/// `cancelled` 从未下发，既不计数也不打断连续——否则一暂停就把所有工作流洗白。
/// 一条 `done` 就把连续清零。排序按连续条数倒序，面板从上往下就是最该修的那条。
fn stalled_locked(db: &Db, streak: i64) -> Vec<Stalled> {
    let mut per: HashMap<(String, String), Vec<&TaskRow>> = HashMap::new();
    for t in db.tasks.values() {
        if t.is_open() || t.state == TaskState::Cancelled.as_str() {
            continue;
        }
        per.entry((t.task.account.clone(), workflow_of(&t.task)))
            .or_default()
            .push(t);
    }

    let mut out = vec![];
    for ((account, workflow), mut rows) in per {
        rows.sort_by_key(|t| (t.ended_at(), t.created_at));
        let mut n = 0;
        let mut last_task = String::new();
        let mut last_at = 0;
        let mut since = 0;
        for t in rows.iter().rev() {
            if t.state == TaskState::Done.as_str() {
                break;
            }
            n += 1;
            // 倒着走：走完留下的就是这一串里最早的那条
            since = t.ended_at();
            if last_at == 0 {
                last_at = t.ended_at();
                last_task = t.task.id.clone();
            }
        }
        if n >= streak {
            out.push(Stalled {
                account,
                workflow,
                streak: n,
                last_task,
                last_at,
                since,
            });
        }
    }
    out.sort_by(|a, b| {
        b.streak
            .cmp(&a.streak)
            .then_with(|| a.account.cmp(&b.account))
            .then_with(|| a.workflow.cmp(&b.workflow))
    });
    out
}

/// 同一个脚本连着几条任务都在跳，才算「一直没给对参数」。
///
/// 两条不够：一份脚本本来就可能有一两个可选步骤（比如不给 `jobId` 就只刷新），
/// 连着两条跳过是常态。三条连着都在跳，就不是设计，是总管一直没把 `${参数}` 填上。
pub const SKIP_STREAK: i64 = 3;

/// 一个连续在跳的脚本。只用于告警与面板提示，不改任务状态——
/// 「跳过」本身不是失败（任务确实 `done` 了），它是「派了但没真跑」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippingBook {
    pub name: String,
    /// 最近连续几条任务都在跳（或一步没跑）。
    pub streak: i64,
    /// 这几条任务一共跳了几步。
    pub skipped: i64,
    /// 这几条任务真走了几步（用来算比例）。
    pub ran: i64,
    pub last_task: String,
    pub last_at: i64,
    /// 这一串连续的**第一轮**是什么时候跑的（面板按它排告警顺序，见 `UnmetWorkflow::since`）。
    pub since: i64,
    pub accounts: Vec<String>,
}

impl SkippingBook {
    /// 跳过比例。一步都没走（连跑都没跑起来）时没有比例可言。
    fn skip_rate(&self) -> Option<i64> {
        match self.ran + self.skipped {
            0 => None,
            n => Some((self.skipped * 100 + n / 2) / n),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "streak": self.streak,
            "skippedSteps": self.skipped,
            "ranSteps": self.ran,
            "skipRate": self.skip_rate(),
            // 0 走 0 跳：不是「跳过 0%」，是脚本加载完一步都没走就失败了
            "noSteps": self.ran + self.skipped == 0,
            "lastTask": self.last_task,
            "lastAt": self.last_at,
            "since": self.since,
            "accounts": self.accounts,
        })
    }
}

/// 一条任务里跑过某个脚本的痕迹。同一个脚本在一份任务里被调两次就合并成一条，
/// 免得「一条任务里跳两次」被算成「连着两条任务在跳」。
struct BookRun {
    at: i64,
    task_id: String,
    account: String,
    ran: i64,
    skipped: i64,
}

impl BookRun {
    /// 这一轮算不算「没真跑」：跳了步，或者一步都没走。
    fn bad(&self) -> bool {
        self.skipped > 0 || self.ran + self.skipped == 0
    }
}

/// 算出所有「连着几轮都在跳」的脚本。
///
/// 口径与 `playbook_rollup` 共用同一份数据（已结束任务的 `result.playbooks`），
/// 连的是**脚本**而不是账号 × 工作流：同一份脚本在不同号上跳，根子是同一个参数没给对。
/// 一条「干净跑完」（有步走过、一步没跳）就把连续清零。
fn skipping_locked(db: &Db) -> Vec<SkippingBook> {
    let mut tasks: Vec<&TaskRow> = db
        .tasks
        .values()
        .filter(|t| {
            !t.is_open()
                && t.result
                    .get("playbooks")
                    .and_then(Value::as_array)
                    .is_some()
        })
        .collect();
    // 按结束时间排（同刻按 id 兜底），否则同一份脚本的「连续」是随机的
    tasks.sort_by_key(|t| (t.ended_at(), t.created_at, t.task.id.clone()));

    let mut per: HashMap<String, Vec<BookRun>> = HashMap::new();
    for t in tasks {
        let at = t.ended_at();
        // 先按脚本名合并这一条任务里的多次调用，再记成「一轮」
        let mut agg: HashMap<&str, (i64, i64)> = HashMap::new();
        if let Some(books) = t.result.get("playbooks").and_then(Value::as_array) {
            for b in books {
                let Some(name) = b.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let e = agg.entry(name).or_insert((0, 0));
                e.0 += b.get("ran").and_then(Value::as_i64).unwrap_or(0);
                e.1 += b.get("skipped").and_then(Value::as_i64).unwrap_or(0);
            }
        }
        for (name, (ran, skipped)) in agg {
            per.entry(name.to_string()).or_default().push(BookRun {
                at,
                task_id: t.task.id.clone(),
                account: t.task.account.clone(),
                ran,
                skipped,
            });
        }
    }

    let mut out = vec![];
    for (name, runs) in per {
        let mut streak = 0;
        let mut skipped = 0;
        let mut ran = 0;
        let mut since = 0;
        let mut accounts: Vec<String> = vec![];
        for r in runs.iter().rev() {
            if !r.bad() {
                break;
            }
            streak += 1;
            since = r.at;
            skipped += r.skipped;
            ran += r.ran;
            if !accounts.iter().any(|a| a == &r.account) {
                accounts.push(r.account.clone());
            }
        }
        if streak < SKIP_STREAK {
            continue;
        }
        let last = runs.last().expect("runs 非空才有 streak");
        accounts.sort();
        out.push(SkippingBook {
            name,
            streak,
            skipped,
            ran,
            last_task: last.task_id.clone(),
            last_at: last.at,
            since,
            accounts,
        });
    }
    // 连着跳得最多的排最前，其次跳得多、比例高的
    out.sort_by(|a, b| {
        b.streak
            .cmp(&a.streak)
            .then_with(|| b.skipped.cmp(&a.skipped))
            .then_with(|| b.skip_rate().unwrap_or(0).cmp(&a.skip_rate().unwrap_or(0)))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// 告警的种类，也决定同一条 `since` 上谁排前面（同刻按这个顺序，别让顺序随哈希漂）。
fn alert_kind_rank(kind: &str) -> u8 {
    match kind {
        "stalled" => 0,
        "skipping" => 1,
        "unmet" => 2,
        "missing" => 3,
        _ => 9,
    }
}

/// 三种「账号 × 工作流」告警（空转 / 未达标 / 缺预期）共用的那几列。
///
/// 抽成 trait 只有一个目的：**合并规则只写一遍**。原来空转在 `alerts_from` 里自己摞了一组
/// `BTreeMap` 去合并，另两种各一条 `for` 循环原样塞进去——于是「六个号同一条工作流」
/// 在空转那里是一行，在未达标和缺预期那里是六行几乎一样的话，带子从横墙变成了竖墙。
trait WorkflowAlert {
    fn account(&self) -> &str;
    fn workflow(&self) -> &str;
    fn streak(&self) -> i64;
    fn since(&self) -> i64;
    fn last_at(&self) -> i64;
    fn to_json(&self) -> Value;
}

impl WorkflowAlert for Stalled {
    fn account(&self) -> &str {
        &self.account
    }
    fn workflow(&self) -> &str {
        &self.workflow
    }
    fn streak(&self) -> i64 {
        self.streak
    }
    fn since(&self) -> i64 {
        self.since
    }
    fn last_at(&self) -> i64 {
        self.last_at
    }
    fn to_json(&self) -> Value {
        Stalled::to_json(self)
    }
}

impl WorkflowAlert for UnmetWorkflow {
    fn account(&self) -> &str {
        &self.account
    }
    fn workflow(&self) -> &str {
        &self.workflow
    }
    fn streak(&self) -> i64 {
        self.streak
    }
    fn since(&self) -> i64 {
        self.since
    }
    fn last_at(&self) -> i64 {
        self.last_at
    }
    fn to_json(&self) -> Value {
        UnmetWorkflow::to_json(self)
    }
}

impl WorkflowAlert for MissingExpect {
    fn account(&self) -> &str {
        &self.account
    }
    fn workflow(&self) -> &str {
        &self.workflow
    }
    fn streak(&self) -> i64 {
        self.streak
    }
    fn since(&self) -> i64 {
        self.since
    }
    fn last_at(&self) -> i64 {
        self.last_at
    }
    fn to_json(&self) -> Value {
        MissingExpect::to_json(self)
    }
}

/// 合并后的「起点」取这些值里**最早的非零那个**。
///
/// 不能直接 `min()`：`since == 0` 是「老数据没记起点」，`min()` 会把一条
/// 「拖了 3 天」的告警因为同组里有个零而写成「起点未记录」，还沉到最后——
/// 合并本来是为了让最久的那条浮上来，结果一合并反而把它藏起来了。
fn earliest_since(values: impl Iterator<Item = i64>) -> i64 {
    let mut out = 0;
    for s in values {
        if s <= 0 {
            continue;
        }
        if out == 0 || s < out {
            out = s;
        }
    }
    out
}

/// 把同一条工作流上各账号的告警合成一条。
///
/// `streak` 取最严重的那个号（这件事有多坏），`since` 取最早的那个号（这件事拖了多久），
/// `lastAt` 取最近的那个号（最后一次发生是什么时候）——三个数回答三个不同的问题，
/// 各取自己那一头；一起取「最严重的那个号」会把「拖了多久」说小。
fn merge_by_workflow<T: WorkflowAlert>(rows: &[T], kind: &str) -> Vec<Value> {
    let mut by_wf: std::collections::BTreeMap<&str, Vec<&T>> = Default::default();
    for r in rows {
        by_wf.entry(r.workflow()).or_default().push(r);
    }
    by_wf
        .into_iter()
        .map(|(workflow, rows)| {
            let mut accounts: Vec<String> = rows.iter().map(|r| r.account().to_string()).collect();
            accounts.sort();
            accounts.dedup();
            json!({
                "kind": kind,
                // 合并后的告警不属于某一个号：空串会被面板写成「空号」，
                // 账号清单在 `accounts` 里，完整明细在 `entries` 里。
                "account": Value::Null,
                "accounts": accounts,
                "workflow": workflow,
                "script": Value::Null,
                "streak": rows.iter().map(|r| r.streak()).max().unwrap_or(0),
                "since": earliest_since(rows.iter().map(|r| r.since())),
                "lastAt": rows.iter().map(|r| r.last_at()).max().unwrap_or(0),
                "entries": rows.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// 四种告警合成一张清单：**按「拖了多久」升序**，最久的排最前。
///
/// 为什么要在服务器做：面板原来自己 merge 四个数组、自己排序，于是「现在有几条待处理」
/// 只有面板知道。换个地方数（一个脚本、一条通知、手机上看一眼）就得把这套规则再写一遍，
/// 而两份规则迟早会排得不一样——那时候「面板说有 3 条」和「接口说有 4 条」都算真话。
///
/// 只出结构、不出中文：`kind` 是枚举名，句子留在面板。以后加个通知渠道不用再翻译一遍。
/// `entries` 是这条告警底下的原始几行：三种「账号 × 工作流」告警合并后会有多行，
/// 跳过一个脚本只挂一行；面板要写「seq1 3 次、seq2 2 次」时不用回头去 `data.stalled`
/// 里捞——那样又把规则拆成两份了。
fn alerts_from(
    stalled: &[Stalled],
    skipping: &[SkippingBook],
    unmet: &[UnmetWorkflow],
    missing: &[MissingExpect],
) -> Vec<Value> {
    let mut alerts: Vec<Value> = vec![];

    // 三组都按**工作流**合并：同一份工作流在六个号上一起卡住/一起没达标/一起没带预期，
    // 是同一件事，拆成六条只会把带子撑满、把真正不同的那几个问题挤到看不见。
    alerts.extend(merge_by_workflow(stalled, "stalled"));

    // 跳过连的是**脚本**，不挂账号：同一份脚本在不同号上跳，根子是同一个参数没给对。
    for b in skipping {
        alerts.push(json!({
            "kind": "skipping",
            "account": Value::Null,
            "accounts": b.accounts,
            "workflow": Value::Null,
            "script": b.name,
            "streak": b.streak,
            "since": b.since,
            "lastAt": b.last_at,
            "entries": [b.to_json()],
        }));
    }

    alerts.extend(merge_by_workflow(unmet, "unmet"));
    alerts.extend(merge_by_workflow(missing, "missing"));

    // 排序：`since` 升序（拖得久的前面），同刻按种类、再按名字，
    // 保证同一份状态每次读出来顺序都一样（否则面板每 10 秒重排一次，看着在跳）。
    // `since == 0`（老数据没记起点）沉到最后，不冒充「刚发生」——和面板原来的
    // `Number.MAX_SAFE_INTEGER` 一个意思，只是现在只在服务器说一次。
    let sort_since = |v: &Value| match v["since"].as_i64().unwrap_or(0) {
        0 => i64::MAX,
        s => s,
    };
    alerts.sort_by(|a, b| {
        sort_since(a)
            .cmp(&sort_since(b))
            .then_with(|| {
                alert_kind_rank(a["kind"].as_str().unwrap_or(""))
                    .cmp(&alert_kind_rank(b["kind"].as_str().unwrap_or("")))
            })
            .then_with(|| {
                let label = |v: &Value| {
                    v["workflow"]
                        .as_str()
                        .or_else(|| v["script"].as_str())
                        .unwrap_or("")
                        .to_string()
                };
                label(a).cmp(&label(b))
            })
            .then_with(|| {
                let acc = |v: &Value| v["account"].as_str().unwrap_or("").to_string();
                acc(a).cmp(&acc(b))
            })
    });
    alerts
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
            "credits" => result
                .get("credits")
                .and_then(Value::as_i64)
                .map(|v| v as f64),
            "renown" => result.get("renown").and_then(Value::as_f64),
            // 面板右上角 `[已完成/总数]` 的分子，节点在 `observe_status` 时读出来。
            // 以前这里认的是 `dailyDone`，而回执里从来没有那个字段，等于写了个永远判不出来的指标。
            "progress" => result
                .get("progress")
                .and_then(Value::as_i64)
                .map(|v| v as f64),
            _ => None,
        };
        let Some(cur) = current else {
            details.push(json!({"metric": metric, "met": null, "reason": "结果里没有该指标"}));
            continue;
        };
        // eq 直接比较。三种指标都是数字，认不出来就记「判不出来」而不是判成没达标
        if let Some(eq) = c.get("eq") {
            let target = eq.as_f64();
            let met = target
                .map(|t| (cur - t).abs() < f64::EPSILON)
                .unwrap_or(false);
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

    /// 节点重连时（Hello）必须刷新版本号，不能只更新心跳。
    ///
    /// 2026-12-09 实测的坑：`register_node` 会写版本，但**节点有 token 文件时
    /// 根本不走注册**（`main.rs`：`token.is_none()` 才注册），直接 connect。
    /// 于是 B 机换了新二进制、日志里明明在跑新版（能收 `policy version=2`），
    /// 面板却一直显示注册那天的 `0.1.0`。
    ///
    /// 版本号是判断「换没换干净」唯一的抓手。它一旦撒谎，
    /// 后面所有排查都建在假前提上 —— 这次就白查了好几轮。
    #[test]
    fn hello_refreshes_node_version() {
        let s = tmp_store("hello-version");
        s.register_node("node-b", "hash", "0.1.0", vec![], 100);
        let ver = |s: &Store| -> String {
            s.overview()["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["nodeId"] == "node-b")
                .map(|n| n["version"].as_str().unwrap_or("").to_string())
                .unwrap_or_default()
        };
        assert_eq!(ver(&s), "0.1.0", "注册时版本应当写进去");

        // 换二进制后重连，Hello 带新版本
        s.touch_node_with_version("node-b", "0.2.0", 200);
        assert_eq!(ver(&s), "0.2.0", "Hello 必须把版本刷成新值");

        // 空版本不能把已有版本抹掉 —— Hello 万一没带版本，不该变成空串
        s.touch_node_with_version("node-b", "", 300);
        assert_eq!(ver(&s), "0.2.0", "空版本要忽略，不能把已知版本清掉");

        // 未知节点不 panic
        s.touch_node_with_version("node-zzz", "9.9.9", 400);
    }

    fn tmp_store(name: &str) -> Store {
        let p = std::env::temp_dir().join(format!("cor3-test-{name}.json"));
        let _ = std::fs::remove_file(&p);
        Store::open(p).unwrap()
    }

    /// 造一个已入队并跑完的任务，用来驱动 `finish_task` 落记忆。
    fn run_task(
        s: &Store,
        id: &str,
        account: &str,
        result: serde_json::Value,
        state: TaskState,
        now: i64,
    ) {
        let task = Task {
            id: id.to_string(),
            request_key: format!("{account}/{id}"),
            account: account.to_string(),
            kind: TaskKind::Mainline,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        s.enqueue(task, now);
        // 先置 running，否则 finish_task 可能因为状态机拒绝
        s.set_task_state(id, "running");
        s.finish_task(id, state, result, vec![], now);
    }

    /// **`blocked` 账号名下的排队任务必须能立刻回收。**
    ///
    /// 2026-12-11 修的第二层死锁。这里驱动真实的状态机，
    /// 不查源码字符串 —— 「任务到底能不能被领到」这个问题的答案
    /// 只能由 `claim_for_node` 自己回答。
    ///
    /// 复现的现场：`buy5` 在队列里躺了 1391 秒，seq1 一直 blocked。
    #[test]
    fn blocked_account_queued_tasks_are_purged() {
        let s = tmp_store("purge-blocked");
        s.upsert_account(account("seq1", "node-a", "automation"));
        let now = 1_700_000_000;

        // seq1 入队一条任务
        let task = Task {
            id: "dead-1".into(),
            request_key: "seq1/dead-1".into(),
            account: "seq1".into(),
            kind: TaskKind::Mainline,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        s.enqueue(task, now);

        // 把 seq1 打成 blocked（模拟 G9 连续无进展）
        s.set_account_flags("seq1", None, None, Some("blocked".into()));

        // 前提确认：这条任务确实领不到
        assert!(
            s.claim_for_node("node-a", now + 1, 60).is_none(),
            "前提不成立：blocked 账号的任务居然被领到了。\n\
             如果这个前提变了，cancel_queued_of_blocked 就该删掉。"
        );

        // 回收
        let purged = s.cancel_queued_of_blocked(now + 2);
        assert_eq!(purged, 1, "应该回收 1 条");

        let t = s
            .tasks()
            .into_iter()
            .find(|t| t.task.id == "dead-1")
            .expect("任务还在表里");
        assert_eq!(
            t.state, "cancelled",
            "回收后必须是 cancelled。\n\
             记成 failed 会把这个号的 no_progress 推高，越修越死。"
        );

        // 回收之后账号仍然是 blocked —— 解封是人的决定
        assert_eq!(
            s.account("seq1").unwrap().state,
            "blocked",
            "回收不许顺手解封。\n\
             自动解封会让账号立刻撞回同一堵墙，而 no_progress 已清零，\
             等于把 G9 护栏关掉。"
        );
    }

    /// 回收不许碰 `running` 的任务。
    ///
    /// 那条任务正在节点上执行。就地作废会让它执行完回执时找不到自己，
    /// 状态彻底乱掉 —— 比「队列堵着」严重得多。
    #[test]
    fn purge_leaves_running_tasks_alone() {
        let s = tmp_store("purge-running");
        s.upsert_account(account("seq1", "node-a", "automation"));
        let now = 1_700_000_000;

        let task = Task {
            id: "live-1".into(),
            request_key: "seq1/live-1".into(),
            account: "seq1".into(),
            kind: TaskKind::Mainline,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        s.enqueue(task, now);
        // 让它真的跑起来
        let claimed = s.claim_for_node("node-a", now + 1, 60);
        assert!(claimed.is_some(), "应该领得到");

        // 此刻账号是 running 不是 blocked，但为了确认回收逻辑
        // 只看任务状态、不看账号状态，这里再显式置 blocked
        s.set_account_flags("seq1", None, None, Some("blocked".into()));

        let purged = s.cancel_queued_of_blocked(now + 2);
        assert_eq!(purged, 0, "running 的任务不该被回收");
        let live = s
            .tasks()
            .into_iter()
            .find(|t| t.task.id == "live-1")
            .unwrap();
        assert_eq!(
            live.state, "running",
            "running 必须原样保留 —— 作废它等于制造孤儿回执。"
        );
    }

    /// **超大 result 必须被截断，但错误信息要留。**
    ///
    /// ## 这条守的是哪次磁盘拖垮（2026-12-11 实测）
    ///
    /// `cor3-state.json` 长到 **33MB**，而 `tasks` 表 3018 条占 32.9MB ——
    /// 平均每条 11KB，最大的几条 `mainline-status` 各 **208KB**。
    ///
    /// 原因：`mainline-status` 的 result 里塞了整份服务器拓扑
    /// （`COR3_WS_MAP_DATA` 十几个 server、几十条 connection，
    /// 每条都带完整的 color / icon / 描述）。
    ///
    /// 后果：33MB × 每 400ms 全量落盘 = 每秒 80MB 磁盘写入。
    /// 6 小时无人值守根本撑不住。
    ///
    /// ## 为什么截断后要留错误和键名
    ///
    /// 整个丢掉的话，事后查「那次任务到底读到了什么」就永远没有答案了。
    /// 而 `error` 是最小也最有用的一段 —— 它是排查的起点。
    #[test]
    fn oversized_results_are_truncated_but_keep_the_error() {
        let s = tmp_store("prune-truncate");
        let now = 1_700_000_000;
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 造一条 20KB 的 result（超过 8KB 上限）
        let blob = "x".repeat(20_000);
        let task = Task {
            id: "fat-1".into(),
            request_key: "seq1/fat-1".into(),
            account: "seq1".into(),
            kind: TaskKind::Mainline,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        s.enqueue(task, now);
        s.set_task_state("fat-1", "running");
        s.finish_task(
            "fat-1",
            TaskState::Failed,
            json!({
                "COR3_WS_MAP_DATA": {"blob": blob},
                "error": "sai-hack-impossible：算力不够",
            }),
            vec![],
            now,
        );

        let before = s
            .tasks()
            .into_iter()
            .find(|t| t.task.id == "fat-1")
            .expect("任务还在")
            .result
            .to_string()
            .len();
        assert!(
            before > 10_000,
            "前提：造出来的 result 确实很大（{before}）"
        );

        let r = s.prune(now + 1, 14, 3000);
        assert_eq!(r.truncated, 1, "应该截断 1 条");

        let after = s
            .tasks()
            .into_iter()
            .find(|t| t.task.id == "fat-1")
            .expect("任务还在")
            .result;

        assert_eq!(
            after.get("truncated").and_then(Value::as_bool),
            Some(true),
            "要明确标出被截断了。不标的话，看到空 result 会以为是任务没读到东西。"
        );
        assert_eq!(
            after.get("error").and_then(Value::as_str),
            Some("sai-hack-impossible：算力不够"),
            "**错误信息必须留下。**\n\
             它是最小也最有用的一段 —— 截断的目的是省空间，\n\
             不是让人事后查不出为什么失败。"
        );
        assert!(
            after.get("originalKeys").is_some(),
            "要留键名清单，让人知道原本有什么。\n\
             整个丢掉的话，事后查「那次到底读到了什么」永远没有答案。"
        );
        assert!(
            after.to_string().len() < 2_000,
            "截断后要真的小（实际 {} 字节）",
            after.to_string().len()
        );
    }

    /// 小的 result 不许动。
    #[test]
    fn small_results_are_left_alone() {
        let s = tmp_store("prune-keep-small");
        let now = 1_700_000_000;
        s.upsert_account(account("seq1", "node-a", "automation"));

        run_task(
            &s,
            "small-1",
            "seq1",
            json!({"progress": 183, "credits": 20774}),
            TaskState::Done,
            now,
        );

        let r = s.prune(now + 1, 14, 3000);
        assert_eq!(r.truncated, 0, "小 result 不该被截断");

        let after = s
            .tasks()
            .into_iter()
            .find(|t| t.task.id == "small-1")
            .expect("任务还在")
            .result;
        assert_eq!(
            after.get("progress").and_then(Value::as_i64),
            Some(183),
            "原内容要原样保留"
        );
    }

    /// **人工叫停要能立刻清空队列。**
    ///
    /// ## 这条守的是哪次「测不出来」（2026-12-13 实测）
    ///
    /// 调度器派出的固定工作流进队后只能等 1800 秒自然过期，
    /// 而它们的 slot id 按时间算 —— 关掉调度器不会让残留的几条消失。
    ///
    /// 实测现场：关掉调度器后队列里还有 5 条，
    /// 手动派的诊断任务因为「同一账号只能跑一个」而迟迟领不到。
    /// 我往队列里塞一条、它等前一条、前一条跑完又派新的 ——
    /// 一直测不出东西。
    ///
    /// 关键是**不看排队时长**：`cancel_queued` 按秒数筛，
    /// 而这里要的是「我说停就停」。
    #[test]
    fn cancel_now_empties_the_queue_immediately() {
        let s = tmp_store("cancel-now");
        let now = 1_700_000_000;
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.upsert_account(account("seq2", "node-a", "automation"));

        for (id, acc) in [("t1", "seq1"), ("t2", "seq1"), ("t3", "seq2")] {
            let task = Task {
                id: id.into(),
                request_key: format!("{acc}/{id}"),
                account: acc.into(),
                kind: TaskKind::Observe,
                actions: vec![Action::ObserveStatus],
                expect: None,
                max_actions: 60,
            };
            s.enqueue(task, now);
        }

        // 只清 seq1 的
        let n = s.cancel_queued_now(Some("seq1"));
        assert_eq!(n, 2, "应该只清 seq1 的两条");

        let left: Vec<String> = s
            .tasks()
            .into_iter()
            .filter(|t| t.state == "queued")
            .map(|t| t.task.account)
            .collect();
        assert_eq!(left, vec!["seq2"], "seq2 那条不该被动");

        // 清全部
        let n2 = s.cancel_queued_now(None);
        assert_eq!(n2, 1, "应该清掉剩下那条");
        assert!(
            s.tasks().into_iter().all(|t| t.state != "queued"),
            "清完之后队列必须是空的"
        );
    }

    /// **不许碰 running 的任务。**
    ///
    /// 那条正在节点上执行。就地作废会让它执行完回执时找不到自己，
    /// 状态彻底乱掉 —— 比「队列堵着」严重得多。
    #[test]
    fn cancel_now_leaves_running_alone() {
        let s = tmp_store("cancel-now-running");
        let now = 1_700_000_000;
        s.upsert_account(account("seq1", "node-a", "automation"));

        let task = Task {
            id: "live".into(),
            request_key: "seq1/live".into(),
            account: "seq1".into(),
            kind: TaskKind::Observe,
            actions: vec![Action::ObserveStatus],
            expect: None,
            max_actions: 60,
        };
        s.enqueue(task, now);
        assert!(
            s.claim_for_node("node-a", now + 1, 60).is_some(),
            "应该领得到"
        );

        let n = s.cancel_queued_now(None);
        assert_eq!(n, 0, "running 的不该被清");
        let live = s.tasks().into_iter().find(|t| t.task.id == "live").unwrap();
        assert_eq!(live.state, "running", "running 必须原样保留");
    }

    /// **操作记忆：同一节点跨账号聚合，失败的能跨账号看见。**
    ///
    /// 这是用户 2026-12-11 明确要的那个能力：
    ///
    /// > 防止一个号已经推过的成果其他号的 ai 还要重新推重复造轮子
    ///
    /// 场景复现：seq1 跑 `mainline-hack` 失败（`sai-no-hack-software`），
    /// 然后 seq5 也该看到「这条路 seq1 试过、失败了、原因是没装 hack 软件」——
    /// 而不是自己去撞一遍。
    ///
    /// 这里直接驱动真实的 `finish_task`，不 mock：「记没记住」这个问题的
    /// 答案只能在真实落库路径上验。
    #[test]
    fn lessons_aggregate_across_accounts_by_node() {
        let s = tmp_store("lessons-cross-account");
        let now = 1_700_000_000;

        // seq1 跑 mainline-hack，失败
        run_task(
            &s,
            "t1",
            "seq1",
            json!({
                "playbooks": [{"name": "mainline-hack", "ran": 6, "skipped": 0, "args": {}}],
                "error": "脚本 mainline-hack 第 6 步失败：调用后收到回执，但里面是错误：sai-no-hack-software"
            }),
            TaskState::Unknown,
            now,
        );
        // unknown 不记
        assert!(
            s.lesson_of("mainline-hack").is_none(),
            "unknown 不该进记忆，实际：{:?}",
            s.lesson_of("mainline-hack")
        );

        // 换成 failed（明确的失败）→ 要记
        run_task(
            &s,
            "t2",
            "seq1",
            json!({
                "playbooks": [{"name": "mainline-hack", "ran": 6, "skipped": 0, "args": {}}],
                "error": "脚本 mainline-hack 第 6 步失败：sai-no-hack-software"
            }),
            TaskState::Failed,
            now + 10,
        );
        let l = s.lesson_of("mainline-hack").expect("seq1 的失败应当被记住");
        assert!(!l.ok, "应当记成失败");
        assert_eq!(l.tried_by, vec!["seq1".to_string()]);
        assert!(
            l.why
                .as_deref()
                .unwrap_or("")
                .contains("sai-no-hack-software"),
            "失败原因要留住，实际：{:?}",
            l.why
        );

        // seq5 跑同一个脚本，成功 → **同一节点**，聚合而不是新建
        run_task(
            &s,
            "t3",
            "seq5",
            json!({
                "playbooks": [{"name": "mainline-hack", "ran": 9, "skipped": 0, "args": {}}],
            }),
            TaskState::Done,
            now + 20,
        );
        let l2 = s.lesson_of("mainline-hack").expect("节点还在");
        assert!(l2.ok, "最新一次成功，所以要记成通过");
        assert_eq!(l2.attempts, 2, "两次尝试要累计到同一条");
        assert_eq!(
            l2.tried_by,
            vec!["seq1".to_string(), "seq5".to_string()],
            "两个号都要记进去 —— 这正是「跨账号复用」的证据"
        );
        assert!(l2.why.is_none(), "成功时不留失败原因");
    }

    /// 节点名要带上服务器名，让「同脚本不同服」分开记。
    #[test]
    fn lesson_node_includes_server_when_error_mentions_it() {
        let s = tmp_store("lessons-server-node");
        let now = 1_700_000_000;
        run_task(
            &s,
            "t1",
            "seq1",
            json!({
                "playbooks": [{"name": "mainline-hack", "ran": 6}],
                "error": "点击失败 RM7-E1L2CT：被挡住"
            }),
            TaskState::Failed,
            now,
        );
        assert!(
            s.lesson_of("mainline-hack/RM7-E1L2CT").is_some(),
            "错误里带服务器名时，节点要细化成 `脚本/服务器`。\
             否则「对 A 服成功、对 B 服失败」会被混成一条。\
             实际记忆：{:?}",
            s.lessons_for_planner(10)
                .iter()
                .map(|l| l.node.clone())
                .collect::<Vec<_>>()
        );
    }

    /// 总管看到的记忆必须「失败优先」，且失败的排在成功前面。
    ///
    /// 提示词长度有限，最该看到的排前面。失败的比成功的更该被看到 ——
    /// 「这条路不通」比「这条路通」更能防止浪费时间。
    #[test]
    fn planner_lessons_put_failures_first() {
        let s = tmp_store("lessons-order");
        let now = 1_700_000_000;
        run_task(
            &s,
            "t1",
            "seq1",
            json!({"playbooks": [{"name": "ok-book"}], "error": null}),
            TaskState::Done,
            now,
        );
        for i in 0..3 {
            run_task(
                &s,
                &format!("bad{i}"),
                "seq3",
                json!({"playbooks": [{"name": "bad-book"}], "error": "炸了"}),
                TaskState::Failed,
                now + i as i64,
            );
        }
        let v = s.lessons_for_planner(10);
        assert!(!v.is_empty());
        assert!(!v[0].ok, "第一条必须是失败的 —— 那是最该被模型看到的");
        assert_eq!(v[0].node, "bad-book");
        assert_eq!(v[0].attempts, 3, "三次尝试要累计");
        assert!(v.last().map(|l| l.ok).unwrap_or(false), "成功的排在最后");
    }

    /// 记忆要能跨重启活着 —— 它必须在落盘的那份状态里。
    ///
    /// 注意：`with()` 只是把序列化结果放进 `pending`，
    /// 真正写盘由后台线程每 400ms 做一次（见 `Store::open` 里那个 spawn）。
    /// 所以测试不能立刻重开 —— 要等文件真的变了。
    ///
    /// 第一版没等，读到的还是空文件，于是这条测试红了，
    /// 而代码完全正确。那不是「记忆丢了」，是「测试没等落盘」。
    #[test]
    fn lessons_survive_a_restart() {
        let p = std::env::temp_dir().join("cor3-test-lessons-restart.json");
        let _ = std::fs::remove_file(&p);
        {
            let s = Store::open(&p).unwrap();
            run_task(
                &s,
                "t1",
                "seq1",
                json!({"playbooks": [{"name": "mainline-hack"}], "error": "sai-no-hack-software"}),
                TaskState::Failed,
                1_700_000_000,
            );
            // 等后台线程把它写下去。落盘间隔 400ms，给到 3 秒余量。
            //
            // ## 2026-12-13：3 秒在高负载下不够
            //
            // 全量并行跑 400+ 测试时，这个断言红过一次，而单独跑永远绿。
            // 差距不是逻辑问题 —— 是**这台机器在跑满 6 核时，
            // 后台落盘线程被抢得排不上**，3 秒内没写出来。
            //
            // 判据：把 deadline 从 3 秒提到 10 秒。
            // 正常情况仍然是毫秒级完成，只有机器被压满时才用得上余量。
            //
            // 不用「加 sleep」这种解法：那会让每次跑测试都白等 10 秒。
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let written = std::fs::read_to_string(&p)
                    .map(|t| t.contains("mainline-hack"))
                    .unwrap_or(false);
                if written || std::time::Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let s2 = Store::open(&p).unwrap();
        let l = s2
            .lesson_of("mainline-hack")
            .expect("重启后记忆应当还在。它存在落盘的状态文件里；如果丢了，说明没被序列化 —— 那记忆就只有当前进程有效，重启等于清零。");
        assert!(!l.ok);
        let _ = std::fs::remove_file(&p);
    }

    /// 「今天正午」的时间戳，给所有「今天是哪天」相关的测试当锚点。
    ///
    /// **为什么不用 `Utc::now()`**：`today_start` 按**本地**零点切分自然天。
    /// 测试若用「现在」当锚点，再偏移 ±10 分钟造数据，在本地午夜前后就会跨天——
    /// 2026-12-06 23:59 跑全量时，`skip_events_are_written_once_a_day`、
    /// `prune_never_touches_todays_ledger`、`playbook_rollup_counts_today_separately`
    /// 三条同时假红，看起来像功能坏了，其实只是测试自己踩在零点上。
    /// 正午离两侧零点各 12 小时，任何 ±几小时的偏移都不会跨天。
    fn today_noon() -> i64 {
        use chrono::TimeZone;
        let today = chrono::Local::now().date_naive();
        chrono::Local
            .from_local_datetime(&today.and_hms_opt(12, 0, 0).unwrap())
            .single()
            .expect("本地时间正午必然存在")
            .timestamp()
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

    /// **领取顺序必须主线优先。**
    ///
    /// 2026-12-09 实测的冲突：`claim_for_node` 原来是纯先进先出
    /// （`sort_by_key(|t| t.created_at)`）。而 `monitor` 每 10 分钟建一条、
    /// `keep-alive` 每 15 分钟一条，六个账号共用一个节点串行执行 ——
    /// 一条人工下发的主线任务排在它们后面，等了 12 轮（约 1 分钟一轮）还没轮到。
    ///
    /// 而主线是**推进剧情唯一的途径**，监控和保活只是维持。
    /// 让「维持」堵住「推进」，进度就永远不动。
    ///
    /// 这条测试造两条任务：先建的观察类、后建的主线类 ——
    /// 主线后建但要先被领走。
    #[test]
    fn mainline_is_claimed_before_older_observe_tasks() {
        let s = tmp_store("claim-priority");
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 先建的观察任务（更早的 created_at）
        let mut obs = task("old-monitor", "seq1");
        obs.kind = TaskKind::Observe;
        s.enqueue(obs, 1);

        // 后建的主线任务
        let mut ml = task("new-mainline", "seq1");
        ml.kind = TaskKind::Mainline;
        s.enqueue(ml, 2);

        let first = s
            .claim_for_node("node-a", 10, 60)
            .expect("应当领到一条任务");
        assert_eq!(
            first.id, "new-mainline",
            "主线必须比更早创建的观察任务先被领走 —— \
             否则监控/保活会一直堵住主线，进度永远不动"
        );

        // 主线跑完之后，观察任务才轮到
        s.finish_task("new-mainline", TaskState::Done, json!({}), vec![], 11);
        let second = s
            .claim_for_node("node-a", 12, 60)
            .expect("主线结束后应当领到观察任务");
        assert_eq!(second.id, "old-monitor");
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

    /// `blocked` 是个死锁：领任务要求 `state != "blocked"`，
    /// 而账号回 `idle` 又只能靠任务跑完。这条测试钉住那个死锁真的存在，
    /// 免得以后有人「顺手」把 `a.state != "blocked"` 那个条件删掉、
    /// 让护栏形同虚设。
    #[test]
    fn blocked_account_cannot_claim_its_own_way_out() {
        let s = tmp_store("blocked-deadlock");
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.set_account_flags("seq1", None, None, Some("blocked".into()));
        s.enqueue(task("t1", "seq1"), 1);

        assert!(
            s.claim_for_node("node-a", 10, 60).is_none(),
            "blocked 账号不该领到任务 —— 这是护栏，不是 bug"
        );
    }

    /// 解封必须同时做两件事：状态回 `idle`，`no_progress` 清零。
    ///
    /// 只改状态不清计数的话，下一条任务但凡不达标就立刻再撞 `max_no_progress`，
    /// 等于没解开。2026-12-07 实测 seq1/2/3 就卡在这里。
    #[test]
    fn unblock_resets_state_and_no_progress() {
        let s = tmp_store("unblock");
        let mut a = account("seq1", "node-a", "automation");
        a.state = "blocked".into();
        a.no_progress = 2;
        a.last_status = Some(StatusReading {
            credits: 12811,
            renown: 10.195,
            raw: "{}".into(),
            at: 100,
        });
        s.upsert_account(a);
        s.enqueue(task("t1", "seq1"), 1);

        assert!(s.claim_for_node("node-a", 10, 60).is_none(), "解封前领不到");

        assert!(s.unblock_account("seq1"), "账号存在，应当返回 true");

        let row = s.account("seq1").expect("刚解封的账号应当还在");
        assert_eq!(row.state, "idle", "状态要回到 idle");
        assert_eq!(row.no_progress, 0, "计数必须清零，否则立刻再次被拦");

        // 解封之后必须真的能领到任务 —— 只断言状态字段不够，
        // 那证明不了「路通了」。
        assert!(
            s.claim_for_node("node-a", 20, 60).is_some(),
            "解封后应当能领到排队中的任务"
        );
    }

    /// 解封不许丢历史读数。
    ///
    /// 这正是它不能复用 `upsert_account` 的原因：那个接口会把 `last_status`
    /// 写成 `None`，而 `last_status` 是 `expect` 里 `than: "before"` 的基准来源，
    /// 丢了它等于让下一条任务的收益判定失去参照。
    #[test]
    fn unblock_keeps_last_status() {
        let s = tmp_store("unblock-keeps-status");
        let mut a = account("seq1", "node-a", "automation");
        a.state = "blocked".into();
        a.last_status = Some(StatusReading {
            credits: 12811,
            renown: 10.195,
            raw: "{}".into(),
            at: 100,
        });
        s.upsert_account(a);

        s.unblock_account("seq1");

        let row = s.account("seq1").expect("账号应当还在");
        let st = row.last_status.expect("解封不该丢掉历史读数");
        assert_eq!(st.credits, 12811);
        assert_eq!(st.renown, 10.195);
    }

    /// 不存在的账号返回 false，不 panic、不顺手建一个。
    #[test]
    fn unblock_unknown_account_is_a_no_op() {
        let s = tmp_store("unblock-unknown");
        assert!(!s.unblock_account("nope"));
        assert!(s.account("nope").is_none(), "不该凭空造一个账号出来");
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

    /// 三种指标都必须是「节点真能读出来」的那些。
    ///
    /// 以前这里认 `dailyDone`，而回执里从来没有那个字段——写它的任务全部落在「无法判定」。
    /// 现在换成 `progress`（面板 `[24/200]` 的分子），节点在 `observe_status` 时会带进结果。
    #[test]
    fn expect_progress_and_unknown_metric() {
        let expect = json!({"anyOf":[{"metric":"progress","op":">=","than":25}]});
        assert_eq!(
            eval_expect(&expect, &json!({"progress": 30}), None)["met"],
            true
        );
        assert_eq!(
            eval_expect(&expect, &json!({"progress": 24}), None)["met"],
            false
        );
        // 这一轮没读到进度（面板没渲染出 [n/m]）→ 判不出来，不许当成没达标
        assert_eq!(
            eval_expect(&expect, &json!({"credits": 100}), None)["met"],
            Value::Null
        );

        let unknown = json!({"anyOf":[{"metric":"somethingElse","op":">","than":1}]});
        assert_eq!(eval_expect(&unknown, &json!({}), None)["met"], Value::Null);
        // 没有前值时不能猜
        let need_before = json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]});
        assert_eq!(
            eval_expect(&need_before, &json!({"credits":1}), None)["met"],
            Value::Null
        );
    }

    /// expect 的「前值」必须是这条任务**开始之前**的余额。
    ///
    /// 这个坑只有走 `finish_task` 才暴露：账本那一段会先把 `last_status` 换成这一轮的读数，
    /// 之后再取前值就成了「自己跟自己比」，余额一分没涨也会判成达标。
    /// 直接测 `eval_expect` 测不出来——它拿到的前值是外面给的。
    #[test]
    fn expect_compares_with_the_balance_before_the_task() {
        let s = tmp_store("expect-before");
        s.upsert_account(account("seqE", "node-a", "automation"));
        let expect = json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]});

        let mut t1 = task("t1", "seqE");
        t1.expect = Some(expect.clone());
        s.enqueue(t1, 100);
        s.finish_task("t1", TaskState::Done, json!({"credits": 5000}), vec![], 101);

        let mut t2 = task("t2", "seqE");
        t2.expect = Some(expect.clone());
        s.enqueue(t2, 200);
        s.finish_task("t2", TaskState::Done, json!({"credits": 5200}), vec![], 201);

        let mut t3 = task("t3", "seqE");
        t3.expect = Some(expect);
        s.enqueue(t3, 300);
        s.finish_task("t3", TaskState::Done, json!({"credits": 5100}), vec![], 301);

        let rows = s.tasks();
        let got = |id: &str| {
            rows.iter()
                .find(|r| r.task.id == id)
                .unwrap_or_else(|| panic!("找不到任务 {id}"))
                .result
                .clone()
        };
        assert_eq!(
            got("t1")["expectMet"]["met"],
            Value::Null,
            "第一次没有前值，不许猜"
        );
        assert_eq!(got("t2")["expectMet"]["met"], true, "5000 → 5200 是涨了");
        assert_eq!(got("t3")["expectMet"]["met"], false, "5200 → 5100 是跌了");
        // 前值不许被「这条任务自己写进去的余额」顶掉：涨的那条要能看到 5000 这个基数
        assert_eq!(got("t2")["expectMet"]["details"][0]["than"], json!(5000.0));
    }

    /// `than: "before"` 取的是**本任务开始那一刻**的余额，不是账号上一次任务的读数。
    ///
    /// 两者的差别是真的：`valuable-seller` 每 6 小时跑一次，跑之前 5 小时里
    /// `auto-jobs` 可能已经赚了 3000 CR。若拿「上一条任务的读数」当基准，
    /// 卖货这条会因为余额比 5 小时前高而判成达标——**涨的钱根本不是卖货赚的**，
    /// 但账面上看起来「卖货有效」。
    ///
    /// 这个 bug 之前没暴露，是因为生产快照里从来没有带 expect 的任务
    /// （节点一直没起，调度器派的任务没跑过）。但只要跑起来，第一条 `valuable-seller` 就会撞上。
    #[test]
    fn before_credits_is_snapshotted_when_the_task_starts() {
        let s = tmp_store("expect-snapshot");
        s.upsert_account(account("seqS", "node-a", "automation"));

        // 先跑一条 auto-jobs，把余额从 0 拉到 10000。
        // 注意必须走 claim_for_node：`last_status` 只在 finish_task 里写，
        // 而 finish_task 要求任务已经被领着跑过（否则 started_at 为空，
        // 账本那边的口径也不对）。
        let mut warm = task("seqS-auto-jobs-1", "seqS");
        warm.kind = TaskKind::Daily;
        s.enqueue(warm, 100);
        assert!(
            s.claim_for_node("node-a", 100, 60).is_some(),
            "预热任务要能领走"
        );
        s.finish_task(
            "seqS-auto-jobs-1",
            TaskState::Done,
            json!({"credits": 10000}),
            vec![],
            101,
        );
        assert_eq!(
            s.account("seqS")
                .and_then(|a| a.last_status)
                .map(|s| s.credits),
            Some(10000),
            "预热之后账号读数应当是 10000，否则下面的快照取不到东西"
        );

        // 再跑一条 valuable-seller：开始时余额已经是 10000
        let mut sell = task("seqS-valuable-seller-1", "seqS");
        sell.kind = TaskKind::Market;
        sell.expect = Some(json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]}));
        s.enqueue(sell, 200);
        let claimed = s.claim_for_node("node-a", 200, 60);
        assert!(claimed.is_some(), "第二条任务要能被领走");
        // 卖完只涨了 50（自己赚的），余额 10050
        s.finish_task(
            "seqS-valuable-seller-1",
            TaskState::Done,
            json!({"credits": 10050}),
            vec![],
            201,
        );

        let row = s
            .tasks()
            .into_iter()
            .find(|r| r.task.id == "seqS-valuable-seller-1")
            .expect("找不到卖货任务");
        // 基准必须是 10000（本任务开始时），而不是 0 或别的什么
        assert_eq!(
            row.before_credits,
            Some(10000),
            "开始时余额快照错了：应取 claim 那一刻账号的读数"
        );
        assert_eq!(
            row.result["expectMet"]["details"][0]["than"],
            json!(10000.0),
            "判定用的基准必须是 10000"
        );
        assert_eq!(
            row.result["expectMet"]["met"], true,
            "10000 → 10050 是自己赚的 50，应当达标"
        );

        // 反证：这条任务自己一分没赚（余额仍是 10000），基准若取错成 0 就会误判达标
        let mut idle = task("seqS-valuable-seller-2", "seqS");
        idle.kind = TaskKind::Market;
        idle.expect = Some(json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]}));
        s.enqueue(idle, 300);
        s.claim_for_node("node-a", 300, 60);
        s.finish_task(
            "seqS-valuable-seller-2",
            TaskState::Done,
            json!({"credits": 10050}),
            vec![],
            301,
        );
        let row2 = s
            .tasks()
            .into_iter()
            .find(|r| r.task.id == "seqS-valuable-seller-2")
            .expect("找不到第二条卖货任务");
        assert_eq!(row2.before_credits, Some(10050));
        assert_eq!(
            row2.result["expectMet"]["met"], false,
            "余额没动就是没达标，不许因为「比很久以前高」而误判"
        );
    }

    /// 判定结果以前只躺在单条任务的 result 里，面板把 result 截到 90 字符就看不见了。
    /// 汇总口径：只数设了 expect 的任务；达标 / 未达标 / 判不出来分开数；
    /// 没达标的那几条点名，并带上没满足的子句。
    #[test]
    fn expect_rollup_counts_met_unmet_and_unknown() {
        let s = tmp_store("expect-rollup");
        s.upsert_account(account("seqF", "node-a", "automation"));
        let now = chrono::Local::now().timestamp();
        let day = today_start(now) + 60;

        let cases = [
            (
                json!({"anyOf":[{"metric":"progress","op":">=","than":25}]}),
                json!({"progress": 30}),
            ),
            (
                json!({"anyOf":[{"metric":"credits","op":">","than":9000}]}),
                json!({"credits": 100}),
            ),
            (
                json!({"anyOf":[{"metric":"somethingElse","eq":1}]}),
                json!({}),
            ),
        ];
        for (i, (expect, result)) in cases.iter().enumerate() {
            let id = format!("e{i}");
            let mut t = task(&id, "seqF");
            t.expect = Some(expect.clone());
            s.enqueue(t, day + i as i64);
            s.finish_task(
                &id,
                TaskState::Done,
                result.clone(),
                vec![],
                day + i as i64 + 1,
            );
        }
        // 没设 expect 的任务不进分母
        s.enqueue(task("plain", "seqF"), day + 10);
        s.finish_task(
            "plain",
            TaskState::Done,
            json!({"credits": 1}),
            vec![],
            day + 11,
        );

        let ex = s.overview()["expects"].clone();
        assert_eq!(ex["today"]["checked"], 3, "没设 expect 的不该进分母：{ex}");
        assert_eq!(ex["today"]["met"], 1);
        assert_eq!(ex["today"]["unmet"], 1);
        assert_eq!(ex["today"]["unknown"], 1);
        assert_eq!(ex["total"]["checked"], 3);
        assert_eq!(ex["unmetCount"], 1);
        assert_eq!(ex["unmet"][0]["taskId"], "e1");
        assert_eq!(ex["unmet"][0]["account"], "seqF");
        assert_eq!(ex["unmet"][0]["failed"][0]["metric"], "credits");
        assert_eq!(ex["unmet"][0]["failed"][0]["than"], json!(9000.0));
    }

    /// 判定结果不改任务状态：余额跌了也还是 `done`，账号不进 blocked。
    /// 这条是「只记录」的底线——改了状态就会连带 G9 与空转停发。
    #[test]
    fn unmet_expect_leaves_the_task_done() {
        let s = tmp_store("expect-no-state-change");
        s.upsert_account(account("seqG", "node-a", "automation"));
        let mut t = task("u1", "seqG");
        t.expect = Some(json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]}));
        s.enqueue(t, 10);
        s.finish_task("u1", TaskState::Done, json!({"credits": 5000}), vec![], 11);
        let mut u2 = task("u2", "seqG");
        u2.expect = Some(json!({"anyOf":[{"metric":"credits","op":">","than":"before"}]}));
        s.enqueue(u2, 20);
        // 第二条余额没涨
        s.finish_task("u2", TaskState::Done, json!({"credits": 5000}), vec![], 21);

        let rows = s.tasks();
        let u2 = rows.iter().find(|r| r.task.id == "u2").unwrap();
        assert_eq!(u2.result["expectMet"]["met"], false);
        assert_eq!(u2.state, "done", "未达标只记录，不许把任务改成失败");
        assert_eq!(s.account("seqG").unwrap().state, "idle");
        assert_eq!(s.account("seqG").unwrap().no_progress, 0);
    }

    /// 一条带 expect 的任务：`id` 决定工作流（`账号-工作流-时间槽`），余额低于 10000 就是未达标。
    fn expect_task(s: &Store, id: &str, alias: &str, credits: i64, at: i64) {
        let mut t = task(id, alias);
        t.expect = Some(json!({"anyOf":[{"metric":"credits","op":">","than":10000}]}));
        s.enqueue(t, at);
        s.finish_task(
            id,
            TaskState::Done,
            json!({"credits": credits}),
            vec![],
            at + 1,
        );
    }

    /// 「未达标」以前只躺在单条任务的 `result` 里：任务绿的、收益照记，
    /// 空转（任务失败）与跳过（脚本没执行）两条告警都不会报它。
    /// 连着三条同样的预期没达到，就得有人看一眼。
    #[test]
    fn expect_unmet_streak_needs_three_tasks() {
        let s = tmp_store("expect-unmet-streak");
        s.upsert_account(account("seqU", "node-a", "automation"));
        expect_task(&s, "seqU-refresh-markets-1", "seqU", 9000, 100);
        expect_task(&s, "seqU-refresh-markets-2", "seqU", 9000, 200);
        assert!(
            s.unmet_workflows().is_empty(),
            "两条不够：一次没达到可能是这一轮行情不好"
        );

        expect_task(&s, "seqU-refresh-markets-3", "seqU", 9000, 300);
        let u = s.unmet_workflows();
        assert_eq!(u.len(), 1, "{u:?}");
        assert_eq!(u[0].account, "seqU");
        assert_eq!(u[0].workflow, "refresh-markets");
        assert_eq!(u[0].streak, 3);
        assert_eq!(u[0].metrics, vec!["credits".to_string()]);
        assert_eq!(u[0].last_task, "seqU-refresh-markets-3");
        // 「从什么时候开始」看的是这一串的第一条，不是最近那条——
        // 面板靠它排告警顺序，写成 last_at 的话三条一分钟前和三条一整天前还是分不出来
        assert_eq!(u[0].last_at, 301);
        assert_eq!(u[0].since, 101);
    }

    /// 达标一条就清零：修好之后横幅要能自己消失，不能挂一辈子。
    /// 而且数的只是**最近**那一段，中间成过一次就算翻篇。
    #[test]
    fn a_met_expect_clears_the_unmet_streak() {
        let s = tmp_store("expect-unmet-cleared");
        s.upsert_account(account("seqU", "node-a", "automation"));
        expect_task(&s, "seqU-collect-all-1", "seqU", 9000, 100);
        expect_task(&s, "seqU-collect-all-2", "seqU", 9000, 200);
        expect_task(&s, "seqU-collect-all-3", "seqU", 12000, 300); // 达标
        expect_task(&s, "seqU-collect-all-4", "seqU", 9000, 400);
        expect_task(&s, "seqU-collect-all-5", "seqU", 9000, 500);
        assert!(
            s.unmet_workflows().is_empty(),
            "中间成过一次，后面才两条，不该报"
        );

        expect_task(&s, "seqU-collect-all-6", "seqU", 9000, 600);
        let u = s.unmet_workflows();
        assert_eq!(u[0].streak, 3, "清零之后重新数，只数最近这三条");
        assert_eq!(u[0].last_task, "seqU-collect-all-6");
        assert_eq!(
            u[0].since, 401,
            "切断了，since 也跟着往后挪，不能还指着第 1 条"
        );
    }

    /// 判不出来（`met: null`）既不算数也不清零。
    ///
    /// 让它清零的话，一条忘了带 `observe_status` 的任务就能把连续洗白——
    /// 而「结果里没有该指标」恰恰是最常见的情形。它也不算「未达标」：
    /// 没读到不等于没达到，这正是 `expect` 一直坚持「不猜」的地方。
    #[test]
    fn unknown_verdict_neither_counts_nor_clears() {
        let s = tmp_store("expect-unmet-unknown");
        s.upsert_account(account("seqU", "node-a", "automation"));
        expect_task(&s, "seqU-valuable-seller-1", "seqU", 9000, 100);
        expect_task(&s, "seqU-valuable-seller-2", "seqU", 9000, 200);
        // 这条回执里没有 credits：判定是 null
        let mut t = task("seqU-valuable-seller-3", "seqU");
        t.expect = Some(json!({"anyOf":[{"metric":"credits","op":">","than":10000}]}));
        s.enqueue(t, 300);
        s.finish_task(
            "seqU-valuable-seller-3",
            TaskState::Done,
            json!({}),
            vec![],
            301,
        );
        expect_task(&s, "seqU-valuable-seller-4", "seqU", 9000, 400);

        let u = s.unmet_workflows();
        assert_eq!(u.len(), 1, "中间那条判不出来的不该打断连续：{u:?}");
        assert_eq!(u[0].streak, 3);

        // 反过来也不能把 null 当未达标数：三条判不出来 + 两条未达标，还是只有两条
        let s2 = tmp_store("expect-unmet-unknown-only");
        s2.upsert_account(account("seqV", "node-a", "automation"));
        for i in 0..3 {
            let id = format!("seqV-market-{}", i + 1);
            let mut t = task(&id, "seqV");
            t.expect = Some(json!({"anyOf":[{"metric":"renown","op":">=","than":20}]}));
            s2.enqueue(t, 100 + i);
            s2.finish_task(&id, TaskState::Done, json!({"credits": 1}), vec![], 101 + i);
        }
        expect_task(&s2, "seqV-market-4", "seqV", 9000, 200);
        expect_task(&s2, "seqV-market-5", "seqV", 9000, 300);
        assert!(
            s2.unmet_workflows().is_empty(),
            "判不出来的那三条不许被算成未达标"
        );
    }

    /// 连的是「账号 × 工作流」，不是账号：两个号各两条、或者一个号两条工作流各两条，都不算。
    /// 按工作流分开数，才能指着一条说「这条不产出」。
    #[test]
    fn expect_unmet_groups_by_account_and_workflow() {
        let s = tmp_store("expect-unmet-groups");
        s.upsert_account(account("seqU", "node-a", "automation"));
        s.upsert_account(account("seqV", "node-a", "automation"));
        expect_task(&s, "seqU-refresh-markets-1", "seqU", 9000, 100);
        expect_task(&s, "seqV-refresh-markets-2", "seqV", 9000, 200);
        expect_task(&s, "seqU-collect-all-3", "seqU", 9000, 300);
        expect_task(&s, "seqV-collect-all-4", "seqV", 9000, 400);
        assert!(
            s.unmet_workflows().is_empty(),
            "换个号、换条工作流都不该被串成一条"
        );
    }

    /// 事件每账号 × 每工作流每天一条，去重照空转那套回查事件表；
    /// **而且不许动任务状态**——未达标不是失败，改状态会连带 G9 与空转停发。
    #[test]
    fn expect_unmet_event_is_written_once_a_day() {
        let s = tmp_store("expect-unmet-event");
        s.upsert_account(account("seqU", "node-a", "automation"));
        let now = chrono::Local::now().timestamp();
        let base = today_start(now) + 60;
        expect_task(&s, "seqU-refresh-markets-1", "seqU", 9000, base);
        expect_task(&s, "seqU-refresh-markets-2", "seqU", 9000, base + 10);
        expect_task(&s, "seqU-refresh-markets-3", "seqU", 9000, base + 20);

        let u = s.unmet_workflows().remove(0);
        assert!(s.report_unmet_once(&u, now), "第一次要写");
        assert!(
            !s.report_unmet_once(&u, now + 60),
            "同一账号 × 同一工作流每天一条"
        );

        let events = s.overview()["events"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ev = events
            .iter()
            .find(|e| e["kind"] == "expect.unmet")
            .cloned()
            .expect("应当有一条 expect.unmet");
        assert_eq!(ev["details"]["workflow"], "refresh-markets");
        assert_eq!(ev["details"]["streak"], 3);
        assert_eq!(ev["details"]["metrics"], json!(["credits"]));
        assert_eq!(ev["account"], "seqU");

        // 三条任务仍然是 done、账号仍然 idle：告警不改任何状态
        assert_eq!(s.tasks().iter().filter(|t| t.state == "done").count(), 3);
        assert_eq!(s.account("seqU").unwrap().state, "idle");
        assert_eq!(s.account("seqU").unwrap().no_progress, 0);
    }

    /// 「判得动却没带预期」：连着三条就得吭声。
    ///
    /// 采纳率那个百分比只在面板上看得见；没人盯面板时，「这一批任务全都没带 expect」
    /// 不留任何痕迹——判定不触发、事件不落，面板上「未达标 0」和「一切正常」一样。
    #[test]
    fn expect_missing_needs_three_judgeable_tasks() {
        let s = tmp_store("expect-missing-streak");
        s.upsert_account(account("seqM", "node-a", "automation"));
        let empty = std::collections::BTreeSet::new();

        for i in 0..2 {
            let id = format!("seqM-daily-{}", i + 1);
            s.enqueue(task(&id, "seqM"), 100 + i);
            s.finish_task(&id, TaskState::Done, json!({"credits": 1}), vec![], 101 + i);
        }
        assert!(
            s.missing_expects(&empty, &empty).is_empty(),
            "两条不够：模型偶尔漏一次不等于提示词退化"
        );

        // 判不动的任务既不计数也不打断：它既说明不了提示词退化，也说明不了它没退化
        let mut t = task("seqM-daily-3", "seqM");
        t.actions = vec![Action::Wait { ms: 100 }];
        s.enqueue(t, 200);
        s.finish_task("seqM-daily-3", TaskState::Done, json!({}), vec![], 201);
        assert!(s.missing_expects(&empty, &empty).is_empty());

        s.enqueue(task("seqM-daily-4", "seqM"), 300);
        s.finish_task(
            "seqM-daily-4",
            TaskState::Done,
            json!({"credits": 1}),
            vec![],
            301,
        );

        let m = s.missing_expects(&empty, &empty);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].account, "seqM");
        assert_eq!(m[0].workflow, "daily");
        assert_eq!(m[0].streak, 3);
        assert_eq!(m[0].last_task, "seqM-daily-4");
        assert_eq!(
            m[0].since, 101,
            "三条连续的起点是 -1，中间那条判不动的既不算也不打断"
        );
        assert_eq!(
            m[0].reads,
            vec!["observe_status".to_string()],
            "面板要写清它读得到数"
        );

        // 概览里也得看得见，否则只有日志知道
        let ex = s.overview_with(&empty, &empty)["expects"].clone();
        assert_eq!(ex["missingCount"], 1, "{ex}");
        assert_eq!(ex["missing"][0]["workflow"], "daily");
        assert_eq!(ex["missing"][0]["since"], 101, "面板按它排告警顺序");
        assert_eq!(ex["missingStreak"], 3);
        // 缺预期 ≠ 未达标：这几条连判定都没做过
        assert_eq!(ex["today"]["checked"], 0, "没带 expect 的不进达标率分母");
    }

    /// 「按设计就不带预期」的工作流不许报——`monitor` 每十分钟一条、自己就是读数那一步，
    /// 把它算成「忘了写预期」，这条告警从上线第一天起就天天响，响到没人再看。
    /// 名单来自调度器的 `expect: None`，所以这里两半都要验：给了名单不报、不给名单会报。
    #[test]
    fn expect_missing_skips_workflows_that_never_carry_expect() {
        let s = tmp_store("expect-missing-silent");
        s.upsert_account(account("seqN", "node-a", "automation"));
        for i in 0..4 {
            let id = format!("seqN-monitor-{}", i + 1);
            s.enqueue(task(&id, "seqN"), 100 + i);
            s.finish_task(&id, TaskState::Done, json!({"credits": 5}), vec![], 101 + i);
        }
        let empty = std::collections::BTreeSet::new();
        let mut silent = std::collections::BTreeSet::new();
        silent.insert("monitor".to_string());

        assert!(
            s.missing_expects(&empty, &silent).is_empty(),
            "monitor 按设计就不带预期，不该报"
        );
        // 反证：名单漏了它就会报——这正是名单必须从计划推导、不能手抄的理由
        assert_eq!(
            s.missing_expects(&empty, &empty).len(),
            1,
            "没有排除名单时它确实会被算成「忘了写预期」"
        );
    }

    /// 带了预期就清零：模型又开始写了，横幅得能自己消失，不能挂一辈子。
    #[test]
    fn a_task_with_expect_clears_the_missing_streak() {
        let s = tmp_store("expect-missing-cleared");
        s.upsert_account(account("seqO", "node-a", "automation"));
        let empty = std::collections::BTreeSet::new();

        for i in 0..2 {
            let id = format!("seqO-daily-{}", i + 1);
            s.enqueue(task(&id, "seqO"), 100 + i);
            s.finish_task(&id, TaskState::Done, json!({"credits": 1}), vec![], 101 + i);
        }
        expect_task(&s, "seqO-daily-3", "seqO", 20000, 200);
        for i in 0..2 {
            let id = format!("seqO-daily-{}", i + 4);
            s.enqueue(task(&id, "seqO"), 300 + i);
            s.finish_task(&id, TaskState::Done, json!({"credits": 1}), vec![], 301 + i);
        }
        assert!(
            s.missing_expects(&empty, &empty).is_empty(),
            "中间带过一条，后面才两条，不该报"
        );

        s.enqueue(task("seqO-daily-6", "seqO"), 400);
        s.finish_task(
            "seqO-daily-6",
            TaskState::Done,
            json!({"credits": 1}),
            vec![],
            401,
        );
        let m = s.missing_expects(&empty, &empty);
        assert_eq!(m[0].streak, 3, "清零之后重新数，只数最近这三条");
        assert_eq!(m[0].last_task, "seqO-daily-6");
    }

    /// 事件每账号 × 每工作流每天一条，去重照未达标那套回查事件表；
    /// 而且**不许动任务状态**——缺预期不是失败，改状态会连带 G9 与空转停发。
    #[test]
    fn expect_missing_event_is_written_once_a_day() {
        let s = tmp_store("expect-missing-event");
        s.upsert_account(account("seqQ", "node-a", "automation"));
        let now = chrono::Local::now().timestamp();
        let base = today_start(now) + 60;
        for i in 0..3 {
            let id = format!("seqQ-daily-{}", i + 1);
            s.enqueue(task(&id, "seqQ"), base + i);
            s.finish_task(
                &id,
                TaskState::Done,
                json!({"credits": 1}),
                vec![],
                base + 1 + i,
            );
        }
        let empty = std::collections::BTreeSet::new();

        let m = s.missing_expects(&empty, &empty).remove(0);
        assert!(s.report_missing_once(&m, now), "第一次要写");
        assert!(
            !s.report_missing_once(&m, now + 60),
            "同一账号 × 同一工作流每天一条"
        );

        let events = s.overview()["events"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ev = events
            .iter()
            .find(|e| e["kind"] == "expect.missing")
            .cloned()
            .expect("应当有一条 expect.missing");
        assert_eq!(ev["details"]["workflow"], "daily");
        assert_eq!(ev["details"]["streak"], 3);
        assert_eq!(ev["details"]["reads"], json!(["observe_status"]));
        assert_eq!(ev["account"], "seqQ");

        assert_eq!(s.tasks().iter().filter(|t| t.state == "done").count(), 3);
        assert_eq!(s.account("seqQ").unwrap().state, "idle");
    }

    /// 采纳率：分母是今天跑完的**全部**任务（含调度器派的那一堆），分子是带 expect 的。
    /// 这条回答的就是上一轮留下的那句话——「总管到底给了多少 expect」。
    #[test]
    fn expect_adoption_counts_all_finished_tasks() {
        let s = tmp_store("expect-adoption");
        s.upsert_account(account("seqH", "node-a", "automation"));
        let now = chrono::Local::now().timestamp();
        let base = today_start(now) + 60;

        expect_task(&s, "seqH-refresh-markets-1", "seqH", 9000, base);
        for i in 0..2 {
            let id = format!("seqH-monitor-{}", i + 1);
            s.enqueue(task(&id, "seqH"), base + 10 + i);
            s.finish_task(
                &id,
                TaskState::Done,
                json!({"credits": 1}),
                vec![],
                base + 11 + i,
            );
        }

        let ex = s.overview()["expects"].clone();
        assert_eq!(ex["adoption"]["ended"], 3, "三条都跑完了：{ex}");
        assert_eq!(ex["adoption"]["checked"], 1);
        assert_eq!(ex["adoption"]["rate"], 33, "1/3 四舍五入成 33%");
        // 采纳率是分子分母，不是第二个「未达标」：这条任务确实未达标
        assert_eq!(ex["today"]["unmet"], 1);
    }

    /// 采纳率得有两个分母。全量那个被 monitor / keep-alive 稀释到永远个位数，
    /// 「判得动」的那个（动作里有 `observe_status`，回执里才有余额可比）才是提示词该被问责的数。
    #[test]
    fn expect_adoption_also_counts_the_judgeable_denominator() {
        let s = tmp_store("expect-adoption-judgeable");
        s.upsert_account(account("seqJ", "node-a", "automation"));
        let now = chrono::Local::now().timestamp();
        let base = today_start(now) + 60;

        // 判得动、也带了 expect：进两个分母，也进分子
        expect_task(&s, "seqJ-auto-jobs-1", "seqJ", 9000, base);
        // 判得动、但没带 expect：进 judgeable 分母，不进分子
        s.enqueue(task("seqJ-auto-jobs-2", "seqJ"), base + 10);
        s.finish_task(
            "seqJ-auto-jobs-2",
            TaskState::Done,
            json!({"credits": 2}),
            vec![],
            base + 11,
        );
        // 结构上判不动（只等一等，回执里没有余额）：只进全量分母
        for i in 0..2 {
            let id = format!("seqJ-keep-alive-{}", i + 1);
            let mut t = task(&id, "seqJ");
            t.actions = vec![Action::Wait { ms: 1000 }];
            s.enqueue(t, base + 20 + i);
            s.finish_task(&id, TaskState::Done, json!({}), vec![], base + 21 + i);
        }

        let ex = s.overview()["expects"].clone();
        let ad = &ex["adoption"];
        assert_eq!(ad["ended"], 4, "四条都跑完了：{ex}");
        assert_eq!(ad["judgeable"], 2, "两条动作里有 observe_status：{ex}");
        assert_eq!(ad["checked"], 1);
        assert_eq!(ad["rate"], 25, "1/4——被保活稀释后的那个数");
        assert_eq!(
            ad["judgeableRate"], 50,
            "1/2——判得动的任务里一半带了 expect"
        );
    }

    /// `judgeable` 不许只看顶层动作。`{"do":"playbook","name":"market-refresh"}` 跑起来
    /// 确实读了一次余额，只是那一步藏在脚本文件里，服务器看不见——以前一律算判不动，
    /// 分母偏小，比例就没法用来问责提示词。
    #[test]
    fn judgeable_follows_playbook_steps_not_just_top_level_actions() {
        let s = tmp_store("judgeable-playbook-steps");
        s.upsert_account(account("seqP", "node-a", "automation"));
        let now = chrono::Local::now().timestamp();
        let base = today_start(now) + 60;

        fn book(name: &str) -> Vec<Action> {
            vec![Action::Playbook {
                name: name.into(),
                args: json!({}),
            }]
        }

        // 1) 顶层读数（老口径就认得）
        s.enqueue(task("seqP-monitor-1", "seqP"), base);
        s.finish_task(
            "seqP-monitor-1",
            TaskState::Done,
            json!({"credits": 1}),
            vec![],
            base + 1,
        );
        // 2) 脚本里读数：名字在集合里
        let mut t = task("seqP-market-refresh-1", "seqP");
        t.actions = book("market-refresh");
        s.enqueue(t, base + 2);
        s.finish_task(
            "seqP-market-refresh-1",
            TaskState::Done,
            json!({"credits": 2}),
            vec![],
            base + 3,
        );
        // 3) 脚本不读数：keep-alive 只触发保活
        let mut t = task("seqP-keep-alive-1", "seqP");
        t.actions = book("keep-alive");
        s.enqueue(t, base + 4);
        s.finish_task(
            "seqP-keep-alive-1",
            TaskState::Done,
            json!({}),
            vec![],
            base + 5,
        );

        let mut reads = std::collections::BTreeSet::new();
        reads.insert("market-refresh".to_string());

        let ex = s.overview_with(&reads, &std::collections::BTreeSet::new())["expects"].clone();
        let ad = &ex["adoption"];
        assert_eq!(ad["ended"], 3);
        assert_eq!(ad["judgeable"], 2, "顶层一条 + 脚本里读数一条：{ex}");
        // 不带脚本信息时退回只看顶层：宁可低估，也不按名字猜
        assert_eq!(
            s.overview()["expects"]["adoption"]["judgeable"],
            1,
            "没有脚本信息时只能数得清顶层那些"
        );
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
        assert_eq!(
            bytes.len(),
            base64::engine::general_purpose::STANDARD
                .decode(b64)
                .unwrap()
                .len()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_cancels_queued_tasks() {
        let s = tmp_store("pause-cancel");
        s.upsert_account(account("seq8", "node-a", "automation"));
        s.enqueue(task("t1", "seq8"), 1);

        s.set_paused(true, "测试");

        let rows = s.tasks();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, "cancelled");
        assert!(rows[0].result["reason"].is_string());

        // 撤销不是失败：账号不进 blocked，也不累计无进展
        let acc = s.account("seq8").unwrap();
        assert_eq!(acc.state, "idle");
        assert_eq!(acc.no_progress, 0);

        // 恢复后这条不会被补跑
        s.set_paused(false, "恢复");
        assert!(s.claim_for_node("node-a", 2, 60).is_none());
    }

    #[test]
    fn cancel_queued_respects_age() {
        let s = tmp_store("cancel-age");
        s.upsert_account(account("seq9", "node-a", "automation"));
        s.enqueue(task("t1", "seq9"), 100);
        s.enqueue(task("t2", "seq9"), 100);

        // 只撤销 60 秒以前的；新排的不动
        s.enqueue(task("t3", "seq9"), 1_000);
        let n = s.cancel_queued(1_010, 60, "测试");
        assert_eq!(n, 2);
        let by_id = |id: &str| {
            s.tasks()
                .into_iter()
                .find(|t| t.task.id == id)
                .unwrap()
                .state
        };
        assert_eq!(by_id("t1"), "cancelled");
        assert_eq!(by_id("t2"), "cancelled");
        assert_eq!(by_id("t3"), "queued");
        // 再撤一次没有可撤的
        assert_eq!(s.cancel_queued(1_010, 60, "测试"), 0);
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

    #[test]
    fn prune_keeps_open_tasks_and_latest_result() {
        let s = tmp_store("prune-tasks");
        s.upsert_account(account("seqA", "node-a", "automation"));

        // 三条已结束（时间从早到晚），再排一条没跑的
        for (i, at) in [(0, 1_000), (1, 2_000), (2, 3_000)] {
            let t = task(&format!("t{i}"), "seqA");
            s.enqueue(t.clone(), at);
            s.finish_task(&t.id, TaskState::Done, json!({"ok": true}), vec![], at + 10);
        }
        s.enqueue(task("t9", "seqA"), 4_000);

        let now = 3_000 + 30 * 86_400;
        let r = s.prune(now, 7, 100);

        let rows = s.tasks();
        let ids: Vec<&str> = rows.iter().map(|t| t.task.id.as_str()).collect();
        assert_eq!(r.tasks, 2, "只该删两条过期的");
        assert_eq!(ids, vec!["t2", "t9"], "最新那条已结束任务要留着给面板");
        // 排队中的任务一条都不能动
        assert_eq!(
            rows.iter().find(|t| t.task.id == "t9").unwrap().state,
            "queued"
        );
        // 裁剪本身要留痕
        let ev = s.overview()["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "state.pruned")
            .cloned()
            .expect("应当有裁剪事件");
        assert_eq!(ev["details"]["tasks"], 2);
    }

    #[test]
    fn prune_never_touches_todays_ledger() {
        let s = tmp_store("prune-ledger");
        // 用今天正午当锚点：`now - 60` 与 `now` 必须都在「今天」，
        // 否则午夜前后跑这条会把两笔都算成昨天，`todayDelta` 变成 0。
        let now = today_noon();
        let old = now - 40 * 86_400;

        // 老账号：40 天前的读数，早该被裁掉
        s.upsert_account(account("old", "node-a", "automation"));
        let t = task("old1", "old");
        s.enqueue(t.clone(), old);
        s.finish_task(&t.id, TaskState::Done, json!({"credits": 100}), vec![], old);

        // 今天的账号：两次读数，凑出一笔真实增量
        s.upsert_account(account("today", "node-a", "automation"));
        for (id, at, credits) in [("n1", now - 60, 100), ("n2", now, 250)] {
            let t = task(id, "today");
            s.enqueue(t.clone(), at);
            s.finish_task(
                &t.id,
                TaskState::Done,
                json!({"credits": credits}),
                vec![],
                at,
            );
        }

        let r = s.prune(now, 7, 100);
        assert_eq!(r.ledger, 1, "只该删 40 天前那一笔");

        let ov = s.overview();
        let accs = ov["accounts"].as_array().unwrap();
        let today_delta = |alias: &str| {
            accs.iter().find(|a| a["alias"] == alias).unwrap()["todayDelta"]
                .as_i64()
                .unwrap()
        };
        // 裁剪不能把今天的收益算丢
        assert_eq!(today_delta("today"), 150);
        assert_eq!(today_delta("old"), 0);
    }

    #[test]
    fn prune_caps_task_count_from_the_oldest() {
        let s = tmp_store("prune-cap");
        s.upsert_account(account("seqB", "node-a", "automation"));
        for i in 0..10 {
            let t = task(&format!("c{i}"), "seqB");
            let at = 1_000 + i as i64;
            s.enqueue(t.clone(), at);
            s.finish_task(&t.id, TaskState::Done, json!({}), vec![], at);
        }

        // 天数给足，只按条数收口
        let r = s.prune(1_100, 3_650, 4);
        assert_eq!(r.tasks, 6);
        let ids: Vec<String> = s.tasks().into_iter().map(|t| t.task.id).collect();
        assert_eq!(ids, vec!["c6", "c7", "c8", "c9"], "该留最新的四条");
        // 没有可裁的时候是空操作，不刷事件
        assert!(s.prune(1_100, 3_650, 4).is_empty());
    }

    #[test]
    fn workflow_stats_group_by_account_and_name() {
        let s = tmp_store("wf-stats");
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.upsert_account(account("seq2", "node-a", "automation"));

        // seq1：monitor 两次成功（40 秒、20 秒），auto-jobs 一次失败（5 秒）
        for (id, at, len, state) in [
            ("seq1-monitor-1", 1_000, 40, TaskState::Done),
            ("seq1-monitor-2", 2_000, 20, TaskState::Done),
            ("seq1-auto-jobs-1", 3_000, 5, TaskState::Failed),
        ] {
            s.enqueue(task(id, "seq1"), at);
            s.claim_for_node("node-a", at, 20);
            s.finish_task(id, state, json!({}), vec![], at + len);
        }
        // seq2：monitor 一次失败（10 秒）
        s.enqueue(task("seq2-monitor-1", "seq2"), 4_000);
        s.claim_for_node("node-a", 4_000, 20);
        s.finish_task(
            "seq2-monitor-1",
            TaskState::Failed,
            json!({}),
            vec![],
            4_010,
        );
        // seq2：keep-alive 没经过领取就结束（没有 started_at），平均耗时要跳过它
        s.enqueue(task("seq2-keep-alive-1", "seq2"), 5_000);
        s.finish_task(
            "seq2-keep-alive-1",
            TaskState::Done,
            json!({}),
            vec![],
            5_000,
        );

        let ov = s.overview();
        let wfs = ov["workflows"].as_array().unwrap();
        let get = |name: &str| wfs.iter().find(|w| w["workflow"] == name).unwrap();

        let monitor = get("monitor");
        assert_eq!(monitor["total"], 3);
        assert_eq!(monitor["done"], 2);
        assert_eq!(monitor["failed"], 1);
        assert_eq!(monitor["successRate"], 67, "2/3 四舍五入到 67");
        assert_eq!(monitor["avgSecs"], 23, "(40+20+10)/3 四舍五入到 23");
        assert_eq!(monitor["spinning"], false);

        let jobs = get("auto-jobs");
        assert_eq!(jobs["successRate"], 0);
        assert_eq!(jobs["spinning"], false, "只跑过一次还不能叫空转");

        let ka = get("keep-alive");
        assert_eq!(ka["successRate"], 100);
        assert_eq!(ka["avgSecs"], Value::Null, "没有 started_at 就不算平均");

        // 每个账号单独一行，别把 seq1 的成绩算到 seq2 头上
        let per = monitor["accounts"].as_array().unwrap();
        assert_eq!(per.len(), 2);
        assert_eq!(per[0]["account"], "seq1");
        assert_eq!(per[0]["total"], 2);
        assert_eq!(per[0]["successRate"], 100);
        assert_eq!(per[1]["account"], "seq2");
        assert_eq!(per[1]["successRate"], 0);
    }

    #[test]
    fn workflow_stats_ignore_cancelled_and_open_tasks() {
        let s = tmp_store("wf-cancel");
        s.upsert_account(account("seq1", "node-a", "automation"));

        s.enqueue(task("seq1-monitor-1", "seq1"), 1_000);
        s.claim_for_node("node-a", 1_000, 20);
        s.finish_task("seq1-monitor-1", TaskState::Done, json!({}), vec![], 1_005);

        // 暂停会把排队中的两条就地撤销
        s.enqueue(task("seq1-monitor-2", "seq1"), 2_000);
        s.enqueue(task("seq1-monitor-3", "seq1"), 2_100);
        s.set_paused(true, "测试");

        // 暂停期间排进来、还没跑的那条同样不该进统计
        s.enqueue(task("seq1-monitor-4", "seq1"), 3_000);

        let ov = s.overview();
        let wfs = ov["workflows"].as_array().unwrap();
        let m = wfs.iter().find(|w| w["workflow"] == "monitor").unwrap();
        assert_eq!(m["total"], 3, "成功一条 + 撤销两条，排队那条不算");
        assert_eq!(m["cancelled"], 2);
        assert_eq!(m["done"], 1);
        assert_eq!(m["successRate"], 100, "撤销不是失败，不该把成功率拉下来");
        assert_eq!(m["failed"], 0);
    }

    #[test]
    fn workflow_stats_flag_spinning() {
        let s = tmp_store("wf-spin");
        s.upsert_account(account("seq1", "node-a", "automation"));
        for i in 0..3 {
            let id = format!("seq1-valuable-seller-{i}");
            s.enqueue(task(&id, "seq1"), 1_000 + i);
            s.claim_for_node("node-a", 1_000 + i, 20);
            s.finish_task(
                &id,
                TaskState::Failed,
                json!({"error":"x"}),
                vec![],
                1_002 + i,
            );
        }
        let ov = s.overview();
        let wfs = ov["workflows"].as_array().unwrap();
        assert_eq!(wfs[0]["workflow"], "valuable-seller", "空转的排第一");
        assert_eq!(wfs[0]["spinning"], true);
        assert_eq!(wfs[0]["successRate"], 0);
    }

    #[test]
    fn workflow_name_comes_from_task_id_or_falls_back_to_kind() {
        assert_eq!(workflow_of(&task("seq1-monitor-12", "seq1")), "monitor");
        // 别名的横杠不能把工作流名截错
        assert_eq!(
            workflow_of(&task("seq-1-keep-alive-42", "seq-1")),
            "keep-alive"
        );
        // 手工任务（id 不合规）退回任务类型
        assert_eq!(workflow_of(&task("t1", "seq1")), "daily");
        assert_eq!(workflow_of(&task("seq1-monitor", "seq1")), "daily");
    }

    // ---- 脚本跳过汇总 ----

    /// 落一条带脚本统计的已结束任务。`books` 形如 `[("market-refresh", 3, 2)]`。
    fn settle_books(s: &Store, id: &str, alias: &str, at: i64, books: &[(&str, i64, i64)]) {
        s.enqueue(task(id, alias), at);
        s.claim_for_node("node-a", at, 20);
        let rows: Vec<Value> = books
            .iter()
            .map(|(name, ran, skipped)| json!({"name": name, "ran": ran, "skipped": skipped}))
            .collect();
        let skipped: i64 = books.iter().map(|b| b.2).sum();
        let result = json!({"playbooks": rows, "skippedSteps": skipped});
        s.finish_task(id, TaskState::Done, result, vec![], at + 1);
    }

    #[test]
    fn playbook_skips_aggregate_by_name() {
        let s = tmp_store("book-agg");
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.upsert_account(account("seq2", "node-a", "automation"));

        settle_books(
            &s,
            "seq1-auto-jobs-1",
            "seq1",
            1_000,
            &[("market-refresh", 3, 0)],
        );
        settle_books(
            &s,
            "seq1-auto-jobs-2",
            "seq1",
            2_000,
            &[("market-refresh", 1, 2)],
        );
        settle_books(
            &s,
            "seq2-auto-jobs-1",
            "seq2",
            3_000,
            &[("valuable-seller", 2, 1)],
        );
        // 没跑脚本的任务不该凭空多出一行
        settle(&s, "seq1-monitor-9", "seq1", TaskState::Done, 3_500);

        let pb = s.overview()["playbooks"].clone();
        assert_eq!(pb["totalSkipped"], 3);
        assert_eq!(pb["skipping"], 2);
        let books = pb["books"].as_array().unwrap();
        assert_eq!(books.len(), 2, "只有真正出现过的脚本才有行");

        let get = |name: &str| books.iter().find(|b| b["name"] == name).unwrap();
        let mr = get("market-refresh");
        assert_eq!(mr["runs"], 2);
        assert_eq!(mr["ranSteps"], 4);
        assert_eq!(mr["skippedSteps"], 2);
        assert_eq!(mr["skipRate"], 33, "2 / (4+2)");
        assert_eq!(mr["skipping"], true);
        assert_eq!(mr["noSteps"], false);
        assert_eq!(mr["lastTask"], "seq1-auto-jobs-2");
        assert_eq!(mr["accounts"], json!(["seq1"]));
        assert_eq!(mr["recentSkips"][0]["taskId"], "seq1-auto-jobs-2");
        assert_eq!(mr["recentSkips"][0]["skipped"], 2);

        let vs = get("valuable-seller");
        assert_eq!(vs["runs"], 1);
        assert_eq!(vs["skipRate"], 33);
        assert_eq!(vs["accounts"], json!(["seq2"]));
    }

    #[test]
    fn playbook_rollup_puts_the_worst_skip_rate_first() {
        let s = tmp_store("book-order");
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 半跳：2 走 2 跳 = 50%
        settle_books(&s, "seq1-a-1", "seq1", 1_000, &[("half", 2, 2)]);
        // 全跳：0 走 3 跳 = 100%
        settle_books(&s, "seq1-b-1", "seq1", 2_000, &[("all", 0, 3)]);
        // 从不跳过：排在跳过之后
        settle_books(&s, "seq1-c-1", "seq1", 3_000, &[("clean", 5, 0)]);

        let books = s.overview()["playbooks"]["books"].clone();
        let names: Vec<&str> = books
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["all", "half", "clean"], "跳过比例高的在前");
        assert_eq!(books[0]["skipRate"], 100);
        assert_eq!(books[2]["skipping"], false);
    }

    #[test]
    fn playbook_rollup_flags_scripts_that_never_ran_a_step() {
        let s = tmp_store("book-nosteps");
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 加载成功但第一步就失败：0 走 0 跳。这不是「跳过 0%」，是压根没跑起来。
        settle_books(
            &s,
            "seq1-market-refresh-1",
            "seq1",
            1_000,
            &[("expedition-collect", 0, 0)],
        );
        settle_books(
            &s,
            "seq1-market-refresh-2",
            "seq1",
            2_000,
            &[("market-refresh", 2, 1)],
        );
        settle_books(
            &s,
            "seq1-market-refresh-3",
            "seq1",
            3_000,
            &[("daily-ops", 4, 0)],
        );

        let ov = s.overview();
        let books = ov["playbooks"]["books"].as_array().unwrap();
        let names: Vec<&str> = books.iter().map(|b| b["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            vec!["market-refresh", "expedition-collect", "daily-ops"],
            "在跳的最前，一步没跑的排第二，正常跑完的最后"
        );
        let dead = books
            .iter()
            .find(|b| b["name"] == "expedition-collect")
            .unwrap();
        assert_eq!(dead["noSteps"], true);
        assert_eq!(dead["skipRate"], Value::Null, "一步没走时比例没有意义");
        let clean = books.iter().find(|b| b["name"] == "daily-ops").unwrap();
        assert_eq!(clean["noSteps"], false);
        assert_eq!(clean["skipRate"], 0);
    }

    /// 「跳过 N 步」只是结果，不是原因。回执里那份参数快照要一路带到 `recentSkips`，
    /// 面板点开就是「这一轮脚本到底收到了什么」——没给、给了空串、键名写错，一眼就分得开。
    #[test]
    fn recent_skips_carry_the_args_the_script_actually_got() {
        let s = tmp_store("book-args");
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 一条带参数快照的任务：jobId 是空串（最典型的一种「参数没对上」）
        s.enqueue(task("seq1-auto-jobs-1", "seq1"), 1_000);
        s.claim_for_node("node-a", 1_000, 20);
        s.finish_task(
            "seq1-auto-jobs-1",
            TaskState::Done,
            json!({
                "playbooks":[{
                    "name":"market-refresh","ran":1,"skipped":2,
                    "args":{"jobId":"","market":"ore","limit":3}
                }],
                "skippedSteps":2
            }),
            vec![],
            1_001,
        );
        // 老回执（这一轮之前的节点）不带 args，不能伪造成「参数是空的」
        settle_books(
            &s,
            "seq1-auto-jobs-2",
            "seq1",
            2_000,
            &[("market-refresh", 1, 1)],
        );

        let books = s.overview()["playbooks"]["books"].clone();
        let recent = books[0]["recentSkips"].as_array().unwrap();
        assert_eq!(recent.len(), 2);

        let newest = recent
            .iter()
            .find(|r| r["taskId"] == "seq1-auto-jobs-2")
            .unwrap();
        assert!(
            newest.get("args").is_none(),
            "回执里没带参数时不该凭空补一个空对象"
        );

        let with_args = recent
            .iter()
            .find(|r| r["taskId"] == "seq1-auto-jobs-1")
            .unwrap();
        assert_eq!(with_args["args"]["jobId"], "", "空串原样留着，那才是证据");
        assert_eq!(with_args["args"]["market"], "ore");
        assert_eq!(with_args["args"]["limit"], 3);
    }

    /// 参数快照落库前服务器侧再过一遍：节点漏打码时，令牌也不能进 `overview`。
    #[test]
    fn recent_skips_scrub_tokens_even_if_the_node_forgot() {
        let s = tmp_store("book-args-token");
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.enqueue(task("seq1-auto-jobs-1", "seq1"), 1_000);
        s.claim_for_node("node-a", 1_000, 20);
        s.finish_task(
            "seq1-auto-jobs-1",
            TaskState::Done,
            json!({
                "playbooks":[{
                    "name":"daily-ops","ran":1,"skipped":1,
                    "args":{"token":"live-token-value","jobId":"FREEL_7"}
                }],
                "skippedSteps":1
            }),
            vec![],
            1_001,
        );

        let ov = s.overview();
        let text = serde_json::to_string(&ov["playbooks"]).unwrap();
        assert!(!text.contains("live-token-value"), "令牌漏进 overview 了");
        let args = ov["playbooks"]["books"][0]["recentSkips"][0]["args"].clone();
        assert_eq!(args["token"], "***");
        assert_eq!(args["jobId"], "FREEL_7", "正常值不能被误杀");
    }

    #[test]
    fn playbook_rollup_counts_today_separately() {
        let s = tmp_store("book-today");
        s.upsert_account(account("seq1", "node-a", "automation"));
        // 正午锚点：`now - 30` 仍是今天，`now - 3 天` 明确是过去。
        // 用 `Utc::now()` 时这条在本地 00:00–00:00:30 会假红——那 2 步会掉进昨天。
        let now = today_noon();
        let old = now - 3 * 86_400;

        settle_books(&s, "seq1-a-1", "seq1", old, &[("market-refresh", 1, 1)]);
        settle_books(
            &s,
            "seq1-a-2",
            "seq1",
            now - 30,
            &[("market-refresh", 1, 2)],
        );

        let pb = s.overview()["playbooks"].clone();
        assert_eq!(pb["totalSkipped"], 3);
        assert_eq!(pb["todaySkipped"], 2, "三天前那一步不记进今天");
    }

    // ---- 脚本连续跳过 ----

    #[test]
    fn skipping_needs_three_runs_in_a_row() {
        let s = tmp_store("skip-three");
        s.upsert_account(account("seq1", "node-a", "automation"));

        settle_books(
            &s,
            "seq1-auto-jobs-1",
            "seq1",
            1_000,
            &[("market-refresh", 2, 1)],
        );
        settle_books(
            &s,
            "seq1-auto-jobs-2",
            "seq1",
            1_100,
            &[("market-refresh", 2, 1)],
        );
        assert!(
            s.skipping_books().is_empty(),
            "两条跳过还可能只是脚本本来就这么设计"
        );

        settle_books(
            &s,
            "seq1-auto-jobs-3",
            "seq1",
            1_200,
            &[("market-refresh", 1, 2)],
        );
        let hot = s.skipping_books();
        assert_eq!(hot.len(), 1);
        assert_eq!(hot[0].name, "market-refresh");
        assert_eq!(hot[0].streak, 3);
        assert_eq!(hot[0].skipped, 4, "连着三条一共跳了 4 步");
        assert_eq!(hot[0].ran, 5);
        assert_eq!(hot[0].last_task, "seq1-auto-jobs-3");
        assert_eq!(
            hot[0].since, 1_001,
            "这一串从第一条任务（-1）结束时就开始了"
        );
        assert_eq!(hot[0].accounts, vec!["seq1".to_string()]);
    }

    #[test]
    fn a_clean_run_resets_the_skip_streak() {
        let s = tmp_store("skip-reset");
        s.upsert_account(account("seq1", "node-a", "automation"));

        settle_books(&s, "seq1-a-1", "seq1", 1_000, &[("market-refresh", 2, 1)]);
        settle_books(&s, "seq1-a-2", "seq1", 1_100, &[("market-refresh", 2, 1)]);
        // 中间真跑完一条：前面的连续作废，否则这条脚本永远洗不白
        settle_books(&s, "seq1-a-3", "seq1", 1_200, &[("market-refresh", 3, 0)]);
        settle_books(&s, "seq1-a-4", "seq1", 1_300, &[("market-refresh", 2, 1)]);
        settle_books(&s, "seq1-a-5", "seq1", 1_400, &[("market-refresh", 2, 1)]);
        assert!(s.skipping_books().is_empty(), "成一次就清零");

        settle_books(&s, "seq1-a-6", "seq1", 1_500, &[("market-refresh", 2, 1)]);
        let hot = s.skipping_books();
        assert_eq!(hot[0].streak, 3, "只数最近这三条，不把前面那两条也算上");
        assert_eq!(hot[0].since, 1_301, "-4 干净跑完后重新起算");
    }

    #[test]
    fn a_script_that_never_ran_a_step_is_flagged_too() {
        let s = tmp_store("skip-nosteps");
        s.upsert_account(account("seq1", "node-a", "automation"));

        for i in 1..=3 {
            settle_books(
                &s,
                &format!("seq1-collect-all-{i}"),
                "seq1",
                1_000 + i,
                &[("expedition-collect", 0, 0)],
            );
        }

        let hot = s.skipping_books();
        assert_eq!(hot.len(), 1);
        assert_eq!(hot[0].streak, 3, "0 走 0 跳也是「没真跑」，要一起算");
        let ov = s.overview();
        let flagged = ov["playbooks"]["flagged"].as_array().unwrap();
        assert_eq!(flagged.len(), 1);
        assert_eq!(ov["playbooks"]["flaggedCount"], 1);
        assert_eq!(flagged[0]["name"], "expedition-collect");
        assert_eq!(flagged[0]["noSteps"], true);
        assert_eq!(
            flagged[0]["skipRate"],
            Value::Null,
            "一步没走时比例没有意义"
        );
    }

    #[test]
    fn one_task_calling_a_script_twice_is_still_one_run() {
        let s = tmp_store("skip-twice");
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 同一份脚本在一份任务里被调两次：这是「一轮」跳了两步，不是「两轮在跳」
        settle_books(
            &s,
            "seq1-a-1",
            "seq1",
            1_000,
            &[("market-refresh", 0, 1), ("market-refresh", 0, 1)],
        );
        settle_books(&s, "seq1-a-2", "seq1", 1_100, &[("market-refresh", 0, 1)]);
        assert!(
            s.skipping_books().is_empty(),
            "只有两条任务，算不上连续三条"
        );

        settle_books(&s, "seq1-a-3", "seq1", 1_200, &[("market-refresh", 0, 1)]);
        let hot = s.skipping_books();
        assert_eq!(hot.len(), 1);
        assert_eq!(hot[0].skipped, 4, "第一条任务那两步也要算进总数");
    }

    #[test]
    fn skip_events_are_written_once_a_day() {
        let s = tmp_store("skip-event");
        s.upsert_account(account("seq1", "node-a", "automation"));
        for i in 1..=3 {
            settle_books(
                &s,
                &format!("seq1-auto-jobs-{i}"),
                "seq1",
                1_000 + i,
                &[("market-refresh", 2, 1)],
            );
        }
        let hot = s.skipping_books();
        // 用「今天正午」当锚点，不用 `Utc::now()`：原来写实时时钟时，
        // 这条测试会在本地午夜前 10 分钟随机变红——`now + 600` 跨过零点，
        // `today_start` 换了一天，于是「同一天只落一条」的第二次调用合法地返回 true。
        let now = today_noon();

        assert!(s.report_skipping_once(&hot[0], now));
        assert!(
            !s.report_skipping_once(&hot[0], now + 600),
            "同一脚本一天只落一条，别把事件表刷满"
        );
        // 换个脚本不受影响
        let mut other = hot[0].clone();
        other.name = "valuable-seller".into();
        assert!(s.report_skipping_once(&other, now));

        let ev = s.overview()["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "playbook.skipping")
            .cloned()
            .expect("事件要能看见");
        assert_eq!(ev["details"]["streak"], 3);
        assert_eq!(ev["details"]["lastTask"], "seq1-auto-jobs-3");

        assert!(
            s.report_skipping_once(&hot[0], now + 90_000),
            "第二天还想再提一次"
        );
    }

    // ---- 空转告警 ----

    /// 落一条已结束的任务，省得每个用例都写三行。
    fn settle(s: &Store, id: &str, alias: &str, state: TaskState, at: i64) {
        s.enqueue(task(id, alias), at);
        s.claim_for_node("node-a", at, 20);
        s.finish_task(id, state, json!({"error": "x"}), vec![], at + 1);
    }

    #[test]
    fn stalled_needs_three_failures_in_a_row() {
        let s = tmp_store("stall-three");
        s.upsert_account(account("seq1", "node-a", "automation"));
        settle(&s, "seq1-monitor-1", "seq1", TaskState::Failed, 1_000);
        settle(&s, "seq1-monitor-2", "seq1", TaskState::Failed, 1_100);
        assert!(s.stalled_workflows().is_empty(), "两条失败还可能只是运气");

        settle(&s, "seq1-monitor-3", "seq1", TaskState::Failed, 1_200);
        let stalled = s.stalled_workflows();
        assert_eq!(stalled.len(), 1);
        assert_eq!(stalled[0].account, "seq1");
        assert_eq!(stalled[0].workflow, "monitor");
        assert_eq!(stalled[0].streak, 3);
        assert_eq!(stalled[0].last_at, 1_201);
        assert_eq!(stalled[0].since, 1_001, "从第一条失败结束时就开始了");

        // 同样的口径进 overview，面板直接用，不另算一遍
        let ov = s.overview();
        assert_eq!(ov["stalled"][0]["workflow"], "monitor");
        assert_eq!(ov["stalled"][0]["streak"], 3);
    }

    #[test]
    fn one_success_resets_the_stall_streak() {
        let s = tmp_store("stall-reset");
        s.upsert_account(account("seq1", "node-a", "automation"));
        settle(&s, "seq1-monitor-1", "seq1", TaskState::Failed, 1_000);
        settle(&s, "seq1-monitor-2", "seq1", TaskState::Failed, 1_100);
        settle(&s, "seq1-monitor-3", "seq1", TaskState::Done, 1_200);
        settle(&s, "seq1-monitor-4", "seq1", TaskState::Failed, 1_300);
        settle(&s, "seq1-monitor-5", "seq1", TaskState::Failed, 1_400);
        assert!(
            s.stalled_workflows().is_empty(),
            "中间成过一次，连续就断了，不能算卡住"
        );
    }

    #[test]
    fn cancelled_tasks_neither_count_nor_break_the_streak() {
        let s = tmp_store("stall-cancel");
        s.upsert_account(account("seq1", "node-a", "automation"));
        settle(&s, "seq1-monitor-1", "seq1", TaskState::Failed, 1_000);
        settle(&s, "seq1-monitor-2", "seq1", TaskState::Failed, 1_100);
        // 暂停时排队被撤销的那条从未下发，不该把连续打断
        s.enqueue(task("seq1-monitor-3", "seq1"), 1_200);
        s.finish_task(
            "seq1-monitor-3",
            TaskState::Cancelled,
            Value::Null,
            vec![],
            1_201,
        );
        settle(&s, "seq1-monitor-4", "seq1", TaskState::Failed, 1_300);

        let stalled = s.stalled_workflows();
        assert_eq!(stalled.len(), 1);
        assert_eq!(stalled[0].streak, 3, "撤销不算，三条失败照样连起来");
    }

    #[test]
    fn stall_event_is_written_once_per_day_per_workflow() {
        let s = tmp_store("stall-event");
        let now = 1_700_000_000;
        let st = |account: &str, workflow: &str, streak: i64| Stalled {
            account: account.into(),
            workflow: workflow.into(),
            streak,
            last_task: format!("{account}-{workflow}-9"),
            last_at: now - 1,
            since: now - 1_800,
        };
        assert!(s.report_stall_once(&st("seq1", "monitor", 3), now));
        assert!(
            !s.report_stall_once(&st("seq1", "monitor", 4), now + 600),
            "同一天同一工作流只报一次，别刷满事件表"
        );
        assert!(
            s.report_stall_once(&st("seq2", "monitor", 3), now),
            "别的账号另算一条"
        );
        assert!(
            s.report_stall_once(&st("seq1", "collect-all", 3), now),
            "同一账号的别的工作流另算"
        );
        assert!(
            s.report_stall_once(&st("seq1", "monitor", 3), now + 90_000),
            "第二天可以再报"
        );

        // 事件里要留下「从什么时候开始」，否则事后回看只知道连着几条、不知道拖了多久
        let ev = s.overview()["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "workflow.stalled")
            .cloned()
            .expect("应当有一条 workflow.stalled");
        assert_eq!(ev["details"]["since"], 1_700_000_000 - 1_800);
        assert_eq!(ev["details"]["lastAt"], 1_700_000_000 - 1);
    }

    /// 四种告警条目都要带 `since`（这一串连续从什么时候开始），面板靠它排「先看哪条」。
    ///
    /// 只给 `streak` 的话，「三条一分钟前」和「三条一整天前」在面板上长得一模一样，
    /// 四条同时亮就是一面墙。这里四种一起量一遍：既要对，也要 `since <= lastAt`。
    #[test]
    fn every_flagged_item_says_when_its_run_started() {
        let s = tmp_store("flagged-since");
        s.upsert_account(account("seq1", "node-a", "automation"));

        // 空转：三条失败
        for i in 1..=3 {
            settle(
                &s,
                &format!("seq1-monitor-{i}"),
                "seq1",
                TaskState::Failed,
                1_000 + i * 100,
            );
        }
        // 脚本跳过：三条都在跳
        for i in 1..=3 {
            settle_books(
                &s,
                &format!("seq1-auto-jobs-{i}"),
                "seq1",
                2_000 + i * 100,
                &[("market-refresh", 2, 1)],
            );
        }
        // 未达标：三条都没到线
        for i in 1..=3 {
            expect_task(
                &s,
                &format!("seq1-refresh-markets-{i}"),
                "seq1",
                9_000,
                3_000 + i * 100,
            );
        }
        // 缺预期：三条判得动却没带
        for i in 1..=3 {
            let id = format!("seq1-daily-{i}");
            s.enqueue(task(&id, "seq1"), 4_000 + i * 100);
            s.finish_task(
                &id,
                TaskState::Done,
                json!({"credits": 1}),
                vec![],
                4_001 + i * 100,
            );
        }

        let ov = s.overview();
        let check = |what: &str, item: &Value, since: i64| {
            assert_eq!(item["since"], since, "{what} 的 since 不对：{item}");
            assert!(
                item["since"].as_i64().unwrap_or(i64::MAX) <= item["lastAt"].as_i64().unwrap_or(0),
                "{what} 的起点不能晚于最近一次：{item}"
            );
            assert!(
                item["since"].as_i64().unwrap_or(0) > 0,
                "{what} 竟没有起点：{item}"
            );
        };

        let stalled = ov["stalled"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["workflow"] == "monitor")
            .expect("空转要报 monitor");
        check("空转", stalled, 1_101);

        let skip = ov["playbooks"]["flagged"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == "market-refresh")
            .expect("跳过要报 market-refresh");
        check("跳过", skip, 2_101);

        let unmet = ov["expects"]["flagged"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["workflow"] == "refresh-markets")
            .expect("未达标要报 refresh-markets");
        check("未达标", unmet, 3_101);

        let missing = ov["expects"]["missing"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["workflow"] == "daily")
            .expect("缺预期要报 daily");
        check("缺预期", missing, 4_101);
    }

    /// 服务器把四种告警合成一张 `alerts` 清单，面板不再自己拼。
    ///
    /// 这一条钉三件事：①**四组加总正好等于它**——空转（按工作流去重后的条数）+ 跳过 +
    /// 未达标 + 缺预期，一条不多一条不少；②按 `since` 升序，拖得久的排前面；
    /// ③每条底下的 `entries` 就是原来那几行原样，面板写「哪个号几次」时不用回头再捞一遍。
    /// 少任何一条，面板上的「待处理 N 条」就和接口对不上了，而两边都觉得自己是对的。
    #[test]
    fn alerts_are_exactly_the_four_groups_sorted_by_since() {
        let s = tmp_store("alerts-merge");
        s.upsert_account(account("seq1", "node-a", "automation"));

        for i in 1..=3 {
            settle(
                &s,
                &format!("seq1-monitor-{i}"),
                "seq1",
                TaskState::Failed,
                1_000 + i * 100,
            );
        }
        for i in 1..=3 {
            settle_books(
                &s,
                &format!("seq1-auto-jobs-{i}"),
                "seq1",
                2_000 + i * 100,
                &[("market-refresh", 2, 1)],
            );
        }
        for i in 1..=3 {
            expect_task(
                &s,
                &format!("seq1-refresh-markets-{i}"),
                "seq1",
                9_000,
                3_000 + i * 100,
            );
        }
        for i in 1..=3 {
            let id = format!("seq1-daily-{i}");
            s.enqueue(task(&id, "seq1"), 4_000 + i * 100);
            s.finish_task(
                &id,
                TaskState::Done,
                json!({"credits": 1}),
                vec![],
                4_001 + i * 100,
            );
        }

        let ov = s.overview();
        let alerts = ov["alerts"].as_array().unwrap();
        assert_eq!(
            ov["alertsCount"].as_i64().unwrap(),
            alerts.len() as i64,
            "计数和清单必须是同一个数，不能一个算分组前的、一个算分组后的"
        );

        // ① 四组加总：三种「账号 × 工作流」告警先按工作流去重（那是合并规则），跳过一条对一条
        let distinct = |rows: &Value, field: &str| -> usize {
            rows.as_array()
                .unwrap()
                .iter()
                .map(|x| x[field].as_str().unwrap_or("").to_string())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        };
        let want = distinct(&ov["stalled"], "workflow")
            + ov["playbooks"]["flagged"].as_array().unwrap().len()
            + distinct(&ov["expects"]["flagged"], "workflow")
            + distinct(&ov["expects"]["missing"], "workflow");
        assert_eq!(alerts.len(), want, "四组合起来不等于 alerts：{alerts:?}");

        // 四类都得在，种类名是给外面数数用的，不能写中文句子
        for kind in ["stalled", "skipping", "unmet", "missing"] {
            assert!(
                alerts.iter().any(|a| a["kind"] == kind),
                "少了 {kind} 这一类：{alerts:?}"
            );
        }
        for a in alerts {
            let kind = a["kind"].as_str().unwrap();
            assert!(
                ["stalled", "skipping", "unmet", "missing"].contains(&kind),
                "生造的种类 {kind}"
            );
            assert!(
                !a["entries"].as_array().map(Vec::is_empty).unwrap_or(true),
                "告警底下没有原始行：{a}"
            );
            assert!(
                a["since"].as_i64().unwrap_or(0) > 0,
                "没有起点就排不了先后：{a}"
            );
            // 悬停时要能说出「是哪条任务把它拖成这样的」。四种都得有——
            // 空转是最后补上的那个（它原来只有账号和工作流，没有任务 id）。
            for e in a["entries"].as_array().unwrap() {
                assert!(
                    e["lastTask"]
                        .as_str()
                        .map(|s| !s.is_empty())
                        .unwrap_or(false),
                    "{} 的 entries 没有 lastTask，悬停就说不清是哪条任务：{e}",
                    a["kind"]
                );
            }
        }

        // ② 升序：拖得最久的在最前
        let times: Vec<i64> = alerts
            .iter()
            .map(|a| a["since"].as_i64().unwrap())
            .collect();
        assert!(
            times.windows(2).all(|w| w[0] <= w[1]),
            "没按 since 升序：{times:?}"
        );

        // ③ 空转那条：一个号一行 entries，streak 取最严重、since 取最早
        let mon = alerts
            .iter()
            .find(|a| a["kind"] == "stalled" && a["workflow"] == "monitor")
            .expect("空转要报 monitor");
        assert_eq!(mon["accounts"], json!(["seq1"]));
        assert_eq!(mon["streak"], 3);
        assert_eq!(mon["entries"][0]["account"], "seq1");
        assert_eq!(mon["entries"][0]["streak"], 3);
        assert_eq!(mon["since"], 1_101);
        // 最近那条失败任务（1100/1200/1300 里的最后一条）
        assert_eq!(mon["entries"][0]["lastTask"], "seq1-monitor-3");

        // 跳过连的是脚本、不挂账号：`account` 是 null 而不是空串
        // （空串会被面板写成「空号在跳」，null 才说得清「这是脚本级的」）
        let skip = alerts
            .iter()
            .find(|a| a["kind"] == "skipping")
            .expect("跳过要报 market-refresh");
        assert_eq!(skip["script"], "market-refresh");
        assert_eq!(skip["account"], Value::Null);
        assert_eq!(skip["accounts"], json!(["seq1"]));
    }

    /// 同一份脚本在两个号上一起卡住，是同一件事——一条告警，不是两条。
    ///
    /// 六个号同时卡住时，六条一模一样的带子会把真正不同的问题挤出视野。
    /// 合并时 `streak` 取最严重的那个号，`since` 取最早的那个号：
    /// 带子要回答「这件事拖了多久」，不是「最勤快的那个号拖了多久」。
    #[test]
    fn a_stalled_workflow_is_one_alert_for_all_its_accounts() {
        let s = tmp_store("alerts-stall-merge");
        s.upsert_account(account("seq1", "node-a", "automation"));
        s.upsert_account(account("seq2", "node-a", "automation"));
        // seq2 先卡住（拖得更久），seq1 连着四条。
        // 注意 `i` 从 0 起：写成 `1..=3` 再 `900 + i*50` 是 950/1000/1050，
        // 起点就成了 951，跟注释里的「900 开始」差一截（这个坑上几轮踩过两次）。
        for i in 0..3 {
            settle(
                &s,
                &format!("seq2-monitor-{}", i + 1),
                "seq2",
                TaskState::Failed,
                900 + i * 50,
            );
        }
        for i in 1..=4 {
            settle(
                &s,
                &format!("seq1-monitor-{i}"),
                "seq1",
                TaskState::Failed,
                1_000 + i * 100,
            );
        }

        let ov = s.overview();
        let mon: Vec<&Value> = ov["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["kind"] == "stalled" && a["workflow"] == "monitor")
            .collect();
        assert_eq!(mon.len(), 1, "同一条工作流只该有一条告警：{mon:?}");
        assert_eq!(mon[0]["accounts"], json!(["seq1", "seq2"]));
        assert_eq!(mon[0]["streak"], 4, "连着几次取最严重的那个号");
        assert_eq!(mon[0]["since"], 901, "起点取最早的那个号");
        assert_eq!(mon[0]["lastAt"], 1_401);
    }

    /// 「未达标」也按工作流合并：六个号同一条工作流全都没达到预期，就是**一行**。
    ///
    /// 上一轮只把空转按工作流合并过，未达标与缺预期仍是「账号 × 工作流」一条，
    /// 于是六个号一起退化时带子变成六行几乎一样的话——横墙换成了竖墙。
    /// 合并规则必须与空转完全一致：`accounts` 排好序、`streak` 取最严重的号、
    /// `since` 取最早的号；底下 `entries` 一行一个号，明细不丢。
    #[test]
    fn unmet_is_one_alert_per_workflow_and_lists_every_account() {
        let s = tmp_store("alerts-unmet-merge");
        let accounts = ["seq1", "seq2", "seq3", "seq4", "seq5", "seq6"];
        for a in accounts {
            s.upsert_account(account(a, "node-a", "automation"));
        }
        // 每个号连着三条未达标；seq6 四条（最严重），seq2 起点最早（100 结束 → 101）
        for (i, a) in accounts.iter().enumerate() {
            let base = if *a == "seq2" {
                100
            } else {
                1_000 + i as i64 * 100
            };
            for n in 1..=3 {
                expect_task(&s, &format!("{a}-daily-{n}"), a, 9_000, base + n * 10);
            }
        }
        expect_task(&s, "seq6-daily-4", "seq6", 9_000, 2_000);

        let ov = s.overview();
        let daily: Vec<&Value> = ov["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["kind"] == "unmet" && a["workflow"] == "daily")
            .collect();
        assert_eq!(
            daily.len(),
            1,
            "六个号同一条工作流只该有一条告警：{daily:?}"
        );
        assert_eq!(
            daily[0]["accounts"],
            json!(["seq1", "seq2", "seq3", "seq4", "seq5", "seq6"]),
            "账号清单要排好序、一个都不能少"
        );
        assert_eq!(daily[0]["streak"], 4, "连着几条取最严重的那个号");
        assert_eq!(
            daily[0]["since"], 111,
            "起点取最早的那个号（seq2 的第一条结束于 111）"
        );
        assert_eq!(daily[0]["lastAt"], 2_001, "最近一次取最晚的那个号");
        assert_eq!(
            daily[0]["entries"].as_array().unwrap().len(),
            6,
            "明细一行一个号"
        );
        // 六行原样留着，面板要写「哪个号几次」时不用回头捞
        assert!(daily[0]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["account"] == "seq6" && e["streak"] == 4));
        // 合并后的告警不属于某一个号
        assert_eq!(daily[0]["account"], Value::Null);
        // 原来的四组数组照旧逐号一行（合并不动它们，只动 `alerts`）
        assert_eq!(ov["expects"]["flagged"].as_array().unwrap().len(), 6);
    }

    /// 「缺预期」同上：六个号都没带 expect，是一件事，不是六件。
    ///
    /// 这一条同时钉住「合并之后 `since` 不许被 0 拖走」：其中一条老数据没记起点，
    /// 合并后的起点仍取那条**最早的真起点**，否则拖了三天的告警会被写成「起点未记录」
    /// 并沉到带子最末——合并反而把它藏起来了。
    #[test]
    fn missing_expect_is_one_alert_per_workflow_too() {
        let s = tmp_store("alerts-missing-merge");
        let accounts = ["seq1", "seq2", "seq3", "seq4", "seq5", "seq6"];
        for a in accounts {
            s.upsert_account(account(a, "node-a", "automation"));
        }
        for (i, a) in accounts.iter().enumerate() {
            let base = if *a == "seq4" {
                100
            } else {
                1_000 + i as i64 * 100
            };
            for n in 1..=3 {
                // 故意不带 expect：`task()` 的动作里有 `observe_status`，所以判得动
                let id = format!("{a}-daily-{n}");
                s.enqueue(task(&id, a), base + n * 10);
                s.finish_task(
                    &id,
                    TaskState::Done,
                    json!({"credits": 1}),
                    vec![],
                    base + n * 10 + 1,
                );
            }
        }

        let ov = s.overview();
        let daily: Vec<&Value> = ov["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["kind"] == "missing" && a["workflow"] == "daily")
            .collect();
        assert_eq!(
            daily.len(),
            1,
            "六个号同一条工作流只该有一条告警：{daily:?}"
        );
        assert_eq!(
            daily[0]["accounts"],
            json!(["seq1", "seq2", "seq3", "seq4", "seq5", "seq6"])
        );
        assert_eq!(daily[0]["streak"], 3);
        // seq4 的 base 是 100，三条结束于 111 / 121 / 131；`since` 是这一串的**第一条**，
        // 所以是 111——不是最近那条 131。写成 131 就把「拖了多久」说小了 20 秒。
        assert_eq!(
            daily[0]["since"], 111,
            "起点取最早的那个号的第一条（seq4 结束于 111）"
        );
        assert_eq!(daily[0]["entries"].as_array().unwrap().len(), 6);
        assert_eq!(daily[0]["account"], Value::Null);

        // 起点兜底：其中一个号没有起点时，合并结果仍要有真起点，不许变成 0
        assert_eq!(
            earliest_since([0, 50, 0, 70].into_iter()),
            50,
            "零是「没记起点」，不能把同组里真正的起点一起拖成零"
        );
        assert_eq!(earliest_since([0, 0].into_iter()), 0, "全都没记起点才给零");
    }

    /// 新装的第一份状态必须拿到默认额度（48），不能是 0。
    ///
    /// `Db::default()` 是 derive 出来的，绕过了 serde 的 `default = "default_planner_limit"`，
    /// 于是 0 被 `max(1)` 变成「每天只调一次」——总管看起来在工作，其实开盘一次就停了。
    #[test]
    fn fresh_store_gets_the_default_planner_budget() {
        let s = tmp_store("planner-budget-fresh");
        let (_, used, limit) = s.planner_budget();
        assert_eq!(used, 0);
        assert_eq!(limit, 48, "新装的状态文件也要有完整额度");

        // 老状态文件里写着 0 的，打开时就地修好
        let p = std::env::temp_dir().join("cor3-test-planner-budget-zero.json");
        std::fs::write(&p, r#"{"plannerDailyLimit":0,"paused":false}"#).unwrap();
        let s2 = Store::open(&p).unwrap();
        assert_eq!(s2.planner_budget().2, 48, "0 是历史遗留，不是「一天一次」");
        let _ = std::fs::remove_file(&p);
    }

    // ---- 状态文件损坏 ----

    /// 同一目录下某个状态文件的全部 `.bad-*` 备份。
    fn state_backups(path: &std::path::Path) -> Vec<std::path::PathBuf> {
        let prefix = format!("{}.bad-", path.file_name().unwrap().to_string_lossy());
        let mut found: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().starts_with(&prefix))
                    .unwrap_or(false)
            })
            .collect();
        found.sort();
        found
    }

    fn state_recovered(s: &Store) -> Vec<Value> {
        s.with(|db| {
            db.events
                .iter()
                .filter(|e| e.kind == "state.recovered")
                .map(|e| e.details.clone())
                .collect()
        })
    }

    /// 坏掉的状态文件要先备份、再空启动，不能像以前那样 `unwrap_or_default()` 一抹了之。
    ///
    /// 空启动本身是对的（总比起不来强），但必须留证据：原件挪到 `<原名>.bad-<时间>`、
    /// 日志打一行 error、事件表落一条 `state.recovered`、面板上看得见。
    /// 否则「六个号全没了」在现场只会表现为「节点全掉线、令牌全失效」，
    /// 而下一轮落盘还会把坏文件覆盖掉，连原始证据都没了。
    #[test]
    fn corrupt_state_is_backed_up_and_reported() {
        let p = std::env::temp_dir().join("cor3-test-corrupt-state.json");
        let _ = std::fs::remove_file(&p);
        for old in state_backups(&p) {
            let _ = std::fs::remove_file(old);
        }
        let original = "{\"accounts\": { 这不是 JSON";
        std::fs::write(&p, original).unwrap();

        let s = Store::open(&p).unwrap();
        assert!(!p.exists(), "坏文件要挪走，否则每次启动都拿它再报一遍");

        let backups = state_backups(&p);
        assert_eq!(backups.len(), 1, "备份应当只有一份：{backups:?}");
        assert_eq!(
            std::fs::read_to_string(&backups[0]).unwrap(),
            original,
            "备份必须原样保留，排查全靠它"
        );

        let events = state_recovered(&s);
        assert_eq!(events.len(), 1, "空启动必须留下一条 state.recovered");
        assert_eq!(events[0]["file"], p.display().to_string());
        assert_eq!(events[0]["emptyStart"], Value::Bool(true));
        assert!(
            events[0]["backup"]
                .as_str()
                .unwrap()
                .contains("cor3-test-corrupt-state.json.bad-"),
            "事件里要写清备份在哪：{}",
            events[0]["backup"]
        );
        assert!(
            events[0]["error"].as_str().unwrap().len() > 5,
            "错误原因不能是空的，否则等于没说"
        );
        assert_eq!(s.with(|db| db.accounts.len()), 0);

        for f in state_backups(&p) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// 好文件不能被误伤：不备份、不落事件、数据照读。
    ///
    /// 这条是上一条的反证——只按「有没有报错」判，容易写成「凡是打开都备份一份」。
    /// 顺便守住「字段不全不等于坏了」：`Db` 加了 `#[serde(default)]`，
    /// 老版本写下的、少了新字段的状态文件照样能读；
    /// 否则每加一个字段，升级一次就等于把账号和令牌全清一次。
    #[test]
    fn healthy_state_reopens_quietly() {
        let p = std::env::temp_dir().join("cor3-test-healthy-state.json");
        let _ = std::fs::remove_file(&p);
        for old in state_backups(&p) {
            let _ = std::fs::remove_file(old);
        }
        std::fs::write(
            &p,
            r#"{"plannerDailyLimit":5,"paused":false,
                "accounts":{"seq1":{"alias":"seq1","nodeId":"node-a","envId":"env-seq1","mode":"automation"}}}"#,
        )
        .unwrap();

        let s = Store::open(&p).unwrap();
        assert!(p.exists(), "好文件必须留在原地");
        assert!(state_backups(&p).is_empty(), "不该凭空多出备份");
        assert!(
            state_recovered(&s).is_empty(),
            "正常启动不该报 state.recovered"
        );
        assert_eq!(s.with(|db| db.accounts.len()), 1, "账号要读回来");
        assert_eq!(s.planner_budget().2, 5, "文件里写的额度照用，别套默认值");

        let _ = std::fs::remove_file(&p);
    }

    /// `cor3-state.json` → `cor3-state.prev.json`，同目录、还能被同一个工具打开。
    #[test]
    fn rollback_copy_sits_next_to_the_state_file() {
        let dir = std::env::temp_dir().join("cor3-test-prev-naming");
        assert_eq!(
            prev_state_path(&dir.join("cor3-state.json")),
            dir.join("cor3-state.prev.json")
        );
        assert_eq!(
            prev_state_path(&dir.join("state.JSON")),
            dir.join("state.prev.json"),
            "扩展名大小写不该变出第二个名字"
        );
        assert_eq!(
            prev_state_path(&dir.join("noext")),
            dir.join("noext.prev.json")
        );
    }

    fn prev_of(path: &std::path::Path) -> std::path::PathBuf {
        prev_state_path(path)
    }

    /// 每次读得动都留一份 `.prev.json`：`.bad-*` 是证据，这个才是退路。
    #[test]
    fn healthy_state_keeps_a_rollback_copy() {
        let p = std::env::temp_dir().join("cor3-test-prev-good.json");
        let prev = prev_of(&p);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&prev);

        let first = r#"{"plannerDailyLimit":7,"accounts":{"seq1":{"alias":"seq1","nodeId":"node-a","envId":"env-seq1","mode":"automation"}}}"#;
        std::fs::write(&p, first).unwrap();
        {
            let _s = Store::open(&p).unwrap();
        }
        assert!(prev.exists(), "读得动就要留一份可回退的副本");
        assert_eq!(
            std::fs::read_to_string(&prev).unwrap(),
            first,
            "副本必须逐字一致，回退才有意义"
        );

        // 第二次启动覆盖上一份：留着最早那版等于留着一份过期的账号表
        let second = r#"{"plannerDailyLimit":9,"accounts":{}}"#;
        std::fs::write(&p, second).unwrap();
        {
            let _s = Store::open(&p).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&prev).unwrap(),
            second,
            "每次成功启动覆盖上一份，只留最近一次读得动的"
        );

        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&prev);
    }

    /// 坏文件现场要能直接看出「退回哪个文件、什么时候的、怎么退」。
    ///
    /// 光有 `.bad-*` 不够：那份本身解析不了，一坏还是从零开始。
    #[test]
    fn corrupt_state_points_at_the_rollback_copy() {
        let p = std::env::temp_dir().join("cor3-test-prev-corrupt.json");
        let prev = prev_of(&p);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&prev);
        for old in state_backups(&p) {
            let _ = std::fs::remove_file(old);
        }

        let good = r#"{"plannerDailyLimit":6,"accounts":{"seq1":{"alias":"seq1","nodeId":"node-a","envId":"env-seq1","mode":"automation"}}}"#;
        std::fs::write(&p, good).unwrap();
        {
            let _s = Store::open(&p).unwrap();
        }
        std::fs::write(&p, "{\"accounts\": { 半个文件").unwrap();

        let s = Store::open(&p).unwrap();
        assert!(!p.exists(), "坏文件照旧挪走");
        let events = state_recovered(&s);
        assert_eq!(events.len(), 1);
        let r = &events[0]["rollback"];
        assert_eq!(
            r["file"],
            prev.display().to_string(),
            "事件里必须点名可回退的那份在哪"
        );
        assert!(
            r["at"].as_i64().unwrap_or(0) > 0,
            "要说清那份是什么时候的：{r}"
        );
        assert!(
            r["atLocal"].as_str().unwrap().contains('-'),
            "给人看的是本地时间"
        );
        assert!(r["bytes"].as_u64().unwrap() > 0);
        assert!(
            r["howTo"].as_str().unwrap().contains("重启"),
            "退回去之后还得重启，这一步最容易漏：{r}"
        );

        // 真按它说的回退一遍，账号得回来
        std::fs::copy(&prev, &p).unwrap();
        let back = Store::open(&p).unwrap();
        assert!(
            back.with(|db| db.accounts.contains_key("seq1")),
            "回退之后账号必须还在，否则这条提示等于骗人"
        );
        assert!(
            state_recovered(&back).is_empty(),
            "退回到好文件后不该再报损坏"
        );

        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&prev);
        for f in state_backups(&p) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// 首次启动没有状态文件，也就没有「上一份」——别凭空造一个空副本。
    #[test]
    fn first_start_makes_no_rollback_copy() {
        let p = std::env::temp_dir().join("cor3-test-prev-first.json");
        let prev = prev_of(&p);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&prev);

        let s = Store::open(&p).unwrap();
        assert!(state_recovered(&s).is_empty());
        assert!(
            !prev.exists(),
            "没读过任何状态，说「可回退」就是假的，回退等于清空"
        );
        let _ = std::fs::remove_file(&p);
    }

    fn planner_failed_events(s: &Store) -> Vec<Value> {
        s.with(|db| {
            db.events
                .iter()
                .filter(|e| e.kind == "planner.failed")
                .map(|e| e.details.clone())
                .collect()
        })
    }

    /// 一次失败算抖动（网关会换上游重试），连着两轮才挂横幅。
    #[test]
    fn planner_alert_needs_two_failures_in_a_row() {
        let s = tmp_store("planner-streak");
        let now = 1_700_000_000;
        assert_eq!(s.note_planner_failure(now, "connect refused"), 1);
        assert!(!s.planner_health().alert(), "一次失败先当抖动，别叫人起床");

        assert_eq!(s.note_planner_failure(now + 600, "connect refused"), 2);
        let h = s.planner_health();
        assert!(h.alert(), "连着两轮还失败，网关大概真挂了");
        assert_eq!(h.consecutive_failures, 2);
        assert_eq!(h.last_error.as_deref(), Some("connect refused"));
        assert_eq!(h.last_error_at, Some(now + 600));
    }

    #[test]
    fn planner_success_resets_streak_but_keeps_last_error() {
        let s = tmp_store("planner-reset");
        s.note_planner_failure(1_000, "timeout");
        s.note_planner_failure(1_600, "timeout");
        s.note_planner_success(2_200);

        let h = s.planner_health();
        assert_eq!(h.consecutive_failures, 0, "成功一次就清零");
        assert!(!h.alert());
        assert_eq!(h.last_ok_at, Some(2_200));
        assert_eq!(
            h.last_error.as_deref(),
            Some("timeout"),
            "上次报什么错要留着，比「现在正常」有用"
        );
    }

    /// 连败三天不能把 500 条的事件表刷满，否则护栏事件会被挤出去。
    #[test]
    fn planner_failure_events_are_throttled_after_three() {
        let s = tmp_store("planner-throttle");
        for i in 0..9 {
            s.note_planner_failure(1_000 + i * 600, "gateway down");
        }
        let details = planner_failed_events(&s);
        let streaks: Vec<i64> = details
            .iter()
            .map(|d| d["streak"].as_i64().unwrap())
            .collect();
        assert_eq!(streaks, vec![1, 2, 3, 6], "头三次每轮一条，之后每小时一条");
        assert_eq!(details.last().unwrap()["throttled"], true);
        assert_eq!(
            s.planner_health().consecutive_failures,
            9,
            "事件少了，计数不能丢"
        );
    }

    #[test]
    fn overview_reports_planner_health_and_budget() {
        let s = tmp_store("planner-overview");
        s.set_planner_limit(2);
        s.note_planner_call();
        s.note_planner_failure(1_000, "502 bad gateway");

        let ov = s.overview();
        assert_eq!(ov["planner"]["consecutiveFailures"], 1);
        assert_eq!(ov["planner"]["alert"], false);
        assert_eq!(ov["planner"]["lastError"], "502 bad gateway");
        assert_eq!(ov["planner"]["budget"]["used"], 1);
        assert_eq!(ov["planner"]["budget"]["limit"], 2);
        assert_eq!(ov["planner"]["budget"]["exhausted"], false);

        s.note_planner_call();
        s.note_planner_failure(1_600, "502 bad gateway");
        let ov = s.overview();
        assert_eq!(ov["planner"]["alert"], true);
        assert_eq!(
            ov["planner"]["budget"]["exhausted"], true,
            "额度用完了也要看得见，别让人以为总管在跑"
        );
    }
}
