//! 日志落文件：每天一个文件，只留最近 N 天。
//!
//! 服务器与节点共用这一份实现。以前两边都只往 stdout 写，出事之后：
//! Windows 服务没有主机终端，`nssm` 之外的安装方式 stdout 直接丢；
//! 从面板能看见「事件」，但「节点为什么没起来」只会出现在启动那几行里，
//! 人一回忆就是「当时好像报了个错」。
//!
//! 这里写 `{dir}/{prefix}-YYYYMMDD.log`，本地日期跨天自动换文件，
//! 换文件时顺手把过期的同级文件删掉。**只删自己这种名字的文件**——
//! 目录是用户给的，`server-*.log` 以外的任何东西一个都不碰。
//!
//! 写文件失败一律吞掉：日志系统自己报错没地方报，而且不能因为磁盘满
//! 把整个进程拖垮（那时 stdout 还有一份）。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{Local, NaiveDate};

/// 默认保留 7 天。
pub const DEFAULT_KEEP_DAYS: usize = 7;

/// 写日志的落脚点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogTarget {
    /// 只写 stdout（`COR3_LOG_DIR=off`）。
    Off,
    /// stdout 与文件各写一份。
    Dir(PathBuf),
}

/// 把 `COR3_LOG_DIR` / `logDir` 的取值翻成落脚点。
///
/// - 没设或设成空串 → `default_dir`（空串当成没设，免得一个手滑的
///   `export COR3_LOG_DIR=` 把日志静默关掉，而人还以为在记）；
/// - `off` / `none` / `0` / `false` / `no`（大小写不敏感）→ 关掉；
/// - 其余按目录名，两边空格去掉。
pub fn target(value: Option<&str>, default_dir: &str) -> LogTarget {
    match value.map(str::trim) {
        Some(v) if v.is_empty() => LogTarget::Dir(PathBuf::from(default_dir)),
        Some(v) => {
            let low = v.to_ascii_lowercase();
            if matches!(low.as_str(), "off" | "none" | "0" | "false" | "no") {
                LogTarget::Off
            } else {
                LogTarget::Dir(PathBuf::from(v))
            }
        }
        None => LogTarget::Dir(PathBuf::from(default_dir)),
    }
}

/// `server` + 2026-12-03 → `server-20261203.log`。
///
/// 用紧凑日期而不是 `-` 分隔：文件名排序就是时间排序，`prune` 与
/// 「按名字看是哪天」都省事。
pub fn file_name(prefix: &str, date: NaiveDate) -> String {
    format!("{prefix}-{}.log", date.format("%Y%m%d"))
}

/// `server-20261203.log` → 2026-12-03。名字不合规（不是这个前缀、
/// 不是 8 位数字、后缀不对）就是 `None`，调用方据此「不认识的别删」。
pub fn date_of(prefix: &str, name: &str) -> Option<NaiveDate> {
    let rest = name.strip_prefix(prefix)?;
    let mid = rest.strip_prefix('-')?.strip_suffix(".log")?;
    if mid.len() != 8 || !mid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveDate::parse_from_str(mid, "%Y%m%d").ok()
}

/// 这个文件该不该删。`keep_days = 7` 且今天是 12-07 时，
/// 保留 12-01 到 12-07（7 个文件），12-01 之前才算过期。
pub fn is_expired(prefix: &str, name: &str, today: NaiveDate, keep_days: usize) -> bool {
    let Some(day) = date_of(prefix, name) else {
        return false;
    };
    if keep_days == 0 {
        return true;
    }
    let cutoff = today - chrono::Duration::days((keep_days - 1) as i64);
    day < cutoff
}

/// 删掉 `{dir}` 下过期的 `{prefix}-YYYYMMDD.log`，返回删了几个。
///
/// 目录不存在、条目读不了都当「没东西可删」——清理失败不该影响启动。
/// 目录里别的东西（`node-*.log`、`notes.txt`）一个都不动。
pub fn prune(dir: &Path, prefix: &str, today: NaiveDate, keep_days: usize) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_expired(prefix, name, today, keep_days) {
            continue;
        }
        if entry.path().is_file() && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 目录能不能写：建目录 + 落一个探针文件再删掉。
/// `--check` 用它，别等真出事那天才发现日志目录是只读的。
pub fn probe_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write-check");
    let ok = fs::write(&probe, b"1").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

type Clock = Box<dyn Fn() -> NaiveDate + Send + Sync>;

/// 每天一个文件的 writer：stdout 照旧，同时写文件。
///
/// 直接实现 `tracing_subscriber::fmt::MakeWriter`，所以接线只要一行
/// `fmt().with_writer(DailyLog::new(...))`，两台程序的日志格式也不会分叉。
pub struct DailyLog {
    dir: PathBuf,
    prefix: String,
    keep_days: usize,
    clock: Clock,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// 当前打开的文件与它属于哪一天。日期一变就换文件。
    open: Option<(NaiveDate, File)>,
}

impl DailyLog {
    pub fn new(dir: impl Into<PathBuf>, prefix: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            prefix: prefix.into(),
            keep_days: DEFAULT_KEEP_DAYS,
            clock: Box::new(|| Local::now().date_naive()),
            state: Mutex::new(State::default()),
        }
    }

    pub fn keep_days(mut self, days: usize) -> Self {
        self.keep_days = days;
        self
    }

    /// 换掉「今天」的来源。测试用；生产里就是本地日期。
    pub fn with_clock(mut self, f: impl Fn() -> NaiveDate + Send + Sync + 'static) -> Self {
        self.clock = Box::new(f);
        self
    }

    /// 今天该写的那个文件的完整路径（启动时打一行，人知道去哪找）。
    pub fn path_for_today(&self) -> PathBuf {
        self.dir.join(file_name(&self.prefix, (self.clock)()))
    }

    fn write_to_file(&self, buf: &[u8]) {
        let today = (self.clock)();
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let rotated = match &st.open {
            Some((day, _)) => *day != today,
            None => true,
        };
        if rotated {
            let _ = fs::create_dir_all(&self.dir);
            let path = self.dir.join(file_name(&self.prefix, today));
            match OpenOptions::new().create(true).append(true).open(&path) {
                Ok(f) => st.open = Some((today, f)),
                Err(_) => {
                    // 文件打不开就只留 stdout，别让日志本身成为故障源
                    st.open = None;
                    return;
                }
            }
            // 一天最多扫一次目录
            prune(&self.dir, &self.prefix, today, self.keep_days);
        }
        if let Some((_, file)) = st.open.as_mut() {
            let _ = file.write_all(buf);
            let _ = file.flush();
        }
    }
}

/// 一次写入把同一段字节送到 stdout 与文件。
pub struct Tee<'a> {
    log: &'a DailyLog,
}

impl Write for Tee<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut out = io::stdout();
        let _ = out.write_all(buf);
        let _ = out.flush();
        self.log.write_to_file(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for DailyLog {
    type Writer = Tee<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        Tee { log: self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cor3-log-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn file_name_is_date_ordered_and_parses_back() {
        let d = day("2026-12-03");
        assert_eq!(file_name("server", d), "server-20261203.log");
        assert_eq!(date_of("server", "server-20261203.log"), Some(d));
        // 排序即时间序
        assert!(file_name("server", day("2026-12-03")) > file_name("server", day("2026-11-30")));
    }

    #[test]
    fn foreign_names_are_not_ours() {
        let p = "server";
        assert_eq!(date_of(p, "node-20261203.log"), None);
        assert_eq!(date_of(p, "server2-20261203.log"), None);
        assert_eq!(date_of(p, "server-2026123.log"), None);
        assert_eq!(date_of(p, "server-2026120a.log"), None);
        assert_eq!(date_of(p, "server-20261203.txt"), None);
        assert_eq!(date_of(p, "server-20261232.log"), None, "32 号不是日期");
        assert_eq!(date_of(p, "server-20261203.log.bak"), None);
    }

    #[test]
    fn keep_days_keeps_n_files_ending_today() {
        let p = "server";
        let today = day("2026-12-07");
        assert!(!is_expired(p, "server-20261207.log", today, 7));
        assert!(!is_expired(p, "server-20261201.log", today, 7), "7 天含今天");
        assert!(is_expired(p, "server-20261130.log", today, 7));
        // keep_days = 1 只留今天
        assert!(is_expired(p, "server-20261206.log", today, 1));
        assert!(!is_expired(p, "server-20261207.log", today, 1));
        // 0 天等于一个都不留
        assert!(is_expired(p, "server-20261207.log", today, 0));
        // 不是我们的文件永远不过期
        assert!(!is_expired(p, "node-20200101.log", today, 7));
    }

    #[test]
    fn prune_deletes_only_its_own_expired_files() {
        let dir = tmp("prune");
        fs::create_dir_all(&dir).unwrap();
        for name in [
            "server-20261120.log", // 过期
            "server-20261130.log", // 过期
            "server-20261201.log", // 刚好在窗口内
            "server-20261207.log", // 今天
            "node-20200101.log",   // 别的前缀，一个都不动
            "server-notes.txt",    // 别的东西
            "server-20261119.log.bak",
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let removed = prune(&dir, "server", day("2026-12-07"), 7);
        assert_eq!(removed, 2);
        let left: Vec<String> = {
            let mut v: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            v.sort();
            v
        };
        assert_eq!(
            left,
            vec![
                "node-20200101.log",
                "server-20261119.log.bak",
                "server-20261201.log",
                "server-20261207.log",
                "server-notes.txt",
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_on_missing_dir_is_not_an_error() {
        let dir = tmp("prune-missing");
        assert_eq!(prune(&dir, "server", day("2026-12-07"), 7), 0);
    }

    #[test]
    fn target_parses_off_and_paths() {
        assert_eq!(target(None, "./logs"), LogTarget::Dir(PathBuf::from("./logs")));
        assert_eq!(target(Some("  "), "./logs"), LogTarget::Dir(PathBuf::from("./logs")));
        assert_eq!(target(Some("off"), "./logs"), LogTarget::Off);
        assert_eq!(target(Some(" OFF "), "./logs"), LogTarget::Off);
        assert_eq!(target(Some("none"), "./logs"), LogTarget::Off);
        assert_eq!(target(Some("0"), "./logs"), LogTarget::Off);
        assert_eq!(target(Some("false"), "./logs"), LogTarget::Off);
        assert_eq!(
            target(Some(" D:/cor3/logs "), "./logs"),
            LogTarget::Dir(PathBuf::from("D:/cor3/logs"))
        );
    }

    #[test]
    fn probe_writable_tells_the_truth() {
        let dir = tmp("probe").join("nested");
        assert!(probe_writable(&dir), "不存在的目录应当就地建出来");
        assert!(dir.is_dir());
        // 把一个普通文件当目录用，写不进去
        let file = tmp("probe-file");
        fs::write(&file, b"x").unwrap();
        assert!(!probe_writable(&file.join("sub")));
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn writes_one_file_per_day_and_rotates_at_midnight() {
        let dir = tmp("rotate");
        let now = Arc::new(Mutex::new(day("2026-12-03")));
        let clock = {
            let now = now.clone();
            move || *now.lock().unwrap()
        };
        let log = DailyLog::new(&dir, "server").keep_days(7).with_clock(clock);
        log.write_to_file(b"day one\n");
        assert_eq!(log.path_for_today(), dir.join("server-20261203.log"));

        // 同一天再写一段：还是同一个文件，追加而不是覆盖
        log.write_to_file(b"day one again\n");
        let first = fs::read_to_string(dir.join("server-20261203.log")).unwrap();
        assert!(first.contains("day one\n") && first.contains("day one again\n"));

        // 跨天：新文件，旧文件不动
        *now.lock().unwrap() = day("2026-12-04");
        log.write_to_file(b"day two\n");
        assert!(fs::read_to_string(dir.join("server-20261204.log"))
            .unwrap()
            .contains("day two"));
        assert_eq!(
            fs::read_to_string(dir.join("server-20261203.log")).unwrap(),
            "day one\nday one again\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_also_sweeps_expired_files() {
        let dir = tmp("rotate-prune");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("server-20260101.log"), b"old").unwrap();
        let now = Arc::new(Mutex::new(day("2026-12-03")));
        let clock = {
            let now = now.clone();
            move || *now.lock().unwrap()
        };
        let log = DailyLog::new(&dir, "server").keep_days(7).with_clock(clock);
        log.write_to_file(b"start\n");
        assert!(!dir.join("server-20260101.log").exists(), "换文件时顺手清旧");
        assert!(dir.join("server-20261203.log").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unwritable_dir_still_writes_stdout_and_does_not_panic() {
        // 拿一个普通文件当目录名：建目录必然失败，写入路径只能吞掉错误
        let file = tmp("unwritable");
        fs::write(&file, b"x").unwrap();
        let log = DailyLog::new(file.join("logs"), "server");
        log.write_to_file(b"no file for this\n");
        assert!(file.is_file());
        let _ = fs::remove_file(&file);
    }
}
