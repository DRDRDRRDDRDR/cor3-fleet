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
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{Local, NaiveDate};

/// 默认保留 7 天。
pub const DEFAULT_KEEP_DAYS: usize = 7;

/// 读尾巴时最多读这么多字节。
///
/// 一天跑满也就几 MB，但真出循环刷日志时可能是几百 MB——
/// 面板上点一下「看日志」不该把内存和 CPU 一起拖下水，所以只读最后 256 KiB。
pub const MAX_TAIL_BYTES: u64 = 256 * 1024;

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
        // 空串等同于「没给」：两者都该回落到默认目录。
        // 写成 `Some("")` 单独一支是多余的守卫，clippy 的 redundant_guards 会指出来。
        Some("") | None => LogTarget::Dir(PathBuf::from(default_dir)),
        Some(v) => {
            let low = v.to_ascii_lowercase();
            if matches!(low.as_str(), "off" | "none" | "0" | "false" | "no") {
                LogTarget::Off
            } else {
                LogTarget::Dir(PathBuf::from(v))
            }
        }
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

/// 目录里现成的一份日志。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    pub date: NaiveDate,
    /// 文件名（不含目录）。面板显示这个，也省得它自己拼。
    pub name: String,
    pub bytes: u64,
}

/// 列出 `{dir}` 下现成的 `{prefix}-YYYYMMDD.log`，**按日期倒序**（最新的在最前）。
///
/// 只看名字、不读内容：查昨天那次事故时，面板要先知道「有哪几天」，
/// 而不是让人手抄 `YYYYMMDD` 再猜一个。
///
/// 目录不存在、条目读不了都当空列表——列不出来不是错误，页面上「一天都没有」是正常状态。
/// 目录里别的东西（`node-*.log`、`notes.txt`、子目录）一个都不算。
pub fn list(dir: &Path, prefix: &str) -> Vec<LogFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(date) = date_of(prefix, name) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        out.push(LogFile {
            date,
            name: name.to_string(),
            bytes: meta.len(),
        });
    }
    // 日期相同不可能（文件名里带着日期），顺序只为「最新的一天在最上面」。
    // 用 sort_by_key + Reverse 而不是 `sort_by(|a,b| b.date.cmp(&a.date))`：
    // 后者 clippy 的 unnecessary_sort_by 会报，前者也更直白。
    out.sort_by_key(|r| std::cmp::Reverse(r.date));
    out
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

/// 一段日志尾巴。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tail {
    /// 文件名（不含目录），面板上显示这个就够。
    pub file: String,
    pub lines: Vec<String>,
    /// 前面还有内容没给：要么超过 `max_lines`，要么文件大到只读了尾段。
    pub truncated: bool,
}

/// 读 `{dir}/{prefix}-YYYYMMDD.log` 的最后 `max_lines` 行。
///
/// **文件名由这里自己拼**，调用方只能给日期——这样「读哪一个文件」不是用户输入，
/// 目录穿越从一开始就不存在（`../` 拼不进 `server-20261203.log` 这个名字里）。
///
/// 文件不存在返回 `NotFound`：今天的日志还没写过，或者 `COR3_LOG_DIR=off`。
pub fn tail(dir: &Path, prefix: &str, date: NaiveDate, max_lines: usize) -> io::Result<Tail> {
    let name = file_name(prefix, date);
    let path = dir.join(&name);
    let mut file = File::open(&path)?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let cut = len > MAX_TAIL_BYTES;
    if cut {
        file.seek(SeekFrom::Start(len - MAX_TAIL_BYTES))?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    // 日志是 UTF-8，但断电时最后一行可能只写了半个汉字——lossy 比报错有用
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if cut {
        // 从中间切进去的第一个「行」是残的，扔掉
        if let Some(pos) = text.find('\n') {
            text.drain(..=pos);
        } else {
            text.clear();
        }
    }
    // 过滤是这一轮才加到写入端的，7 天内的老文件里还留着颜色码；
    // 读的时候也去一遍，免得看面板的人以为日志坏了。
    let plain = AnsiFilter::default().feed(text.as_bytes());
    let text = String::from_utf8_lossy(&plain).into_owned();
    let all: Vec<&str> = text.lines().collect();
    let over_lines = all.len() > max_lines;
    let start = all.len().saturating_sub(max_lines);
    Ok(Tail {
        file: name,
        lines: all[start..].iter().map(|s| s.to_string()).collect(),
        truncated: cut || over_lines,
    })
}

type Clock = Box<dyn Fn() -> NaiveDate + Send + Sync>;

/// 只去掉 SGR 颜色转义（`ESC [ … 终止字节`）的过滤器。
///
/// stdout 是给人盯着的终端，颜色有用；文件是给 `tail` / `grep` / 面板看的，
/// `\x1b[2m` 在那里只是噪音——面板上会显示成一串看着像日志坏了的字符。
///
/// 转义序列可能被拆在两次 `write` 里（一次事件一般一口气写完，但不保证），
/// 所以状态跨写入保留。只认 `ESC [` 这一种：别的字节原样放行，
/// 日志里真出现别的东西也不会被吞掉。
#[derive(Default)]
pub struct AnsiFilter {
    state: AnsiState,
    /// 已经咽下去、还没判定完的那几个字节（转义不像转义时要原样吐回来）
    held: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum AnsiState {
    #[default]
    Text,
    SawEsc,
    InCsi,
}

impl AnsiFilter {
    pub fn feed(&mut self, buf: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(buf.len());
        for &b in buf {
            match self.state {
                AnsiState::Text => {
                    if b == 0x1b {
                        self.state = AnsiState::SawEsc;
                        self.held.clear();
                        self.held.push(b);
                    } else {
                        out.push(b);
                    }
                }
                AnsiState::SawEsc => {
                    self.held.push(b);
                    if b == b'[' {
                        self.state = AnsiState::InCsi;
                    } else {
                        // 不是 CSI：把 ESC 与这个字节原样还回去
                        out.extend_from_slice(&self.held);
                        self.held.clear();
                        self.state = AnsiState::Text;
                    }
                }
                AnsiState::InCsi => {
                    self.held.push(b);
                    if (0x40..=0x7e).contains(&b) {
                        // 终止字节：整条丢掉（颜色、光标移动都在这一类里）
                        self.held.clear();
                        self.state = AnsiState::Text;
                    } else if self.held.len() > 32 {
                        // 长得不像转义了，别再咽下去，原样吐出来
                        out.extend_from_slice(&self.held);
                        self.held.clear();
                        self.state = AnsiState::Text;
                    }
                }
            }
        }
        out
    }
}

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
    /// 文件那一份不带颜色：`ESC` 序列可能跨写入，状态得留着
    ansi: AnsiFilter,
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
        // stdout 那一份原样带颜色（终端看得舒服），文件这一份去掉：
        // `tail` / `grep` / 面板都不需要 `\x1b[2m`，面板上那还会显示成乱码。
        let plain = st.ansi.feed(buf);
        if plain.is_empty() {
            return;
        }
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
            let _ = file.write_all(&plain);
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
        assert!(
            !is_expired(p, "server-20261201.log", today, 7),
            "7 天含今天"
        );
        assert!(is_expired(p, "server-20261130.log", today, 7));
        // keep_days = 1 只留今天
        assert!(is_expired(p, "server-20261206.log", today, 1));
        assert!(!is_expired(p, "server-20261207.log", today, 1));
        // 0 天等于一个都不留
        assert!(is_expired(p, "server-20261207.log", today, 0));
        // 不是我们的文件永远不过期
        assert!(!is_expired(p, "node-20200101.log", today, 7));
    }

    /// 列目录：只认自己那一种名字，最新的排最前，带大小；别的东西一个都不算。
    #[test]
    fn list_returns_only_our_files_newest_first() {
        let dir = tmp("list");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("server-20261201.log"), b"aaa").unwrap();
        fs::write(dir.join("server-20261203.log"), b"bbbbb").unwrap();
        fs::write(dir.join("server-20261202.log"), b"bb").unwrap();
        fs::write(dir.join("node-20261203.log"), b"n").unwrap();
        fs::write(dir.join("server-notes.txt"), b"t").unwrap();
        fs::write(dir.join("server-2026120a.log"), b"x").unwrap();
        fs::create_dir_all(dir.join("server-20261204.log")).unwrap(); // 同名目录不算文件

        let files = list(&dir, "server");
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "server-20261203.log",
                "server-20261202.log",
                "server-20261201.log"
            ],
            "倒序、只认 server-YYYYMMDD.log"
        );
        assert_eq!(files[0].date, day("2026-12-03"));
        assert_eq!(files[0].bytes, 5);
        let _ = fs::remove_dir_all(&dir);
    }

    /// 目录不存在不该是错误：面板上「一天都没有」是正常状态。
    #[test]
    fn list_of_a_missing_dir_is_empty() {
        assert!(list(Path::new("no-such-dir-cor3"), "server").is_empty());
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
        assert_eq!(
            target(None, "./logs"),
            LogTarget::Dir(PathBuf::from("./logs"))
        );
        assert_eq!(
            target(Some("  "), "./logs"),
            LogTarget::Dir(PathBuf::from("./logs"))
        );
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
        assert!(
            !dir.join("server-20260101.log").exists(),
            "换文件时顺手清旧"
        );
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

    #[test]
    fn tail_gives_the_last_lines_in_order() {
        let dir = tmp("tail");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("server-20261203.log"),
            b"one\ntwo\nthree\nfour\nfive\n",
        )
        .unwrap();
        let t = tail(&dir, "server", day("2026-12-03"), 2).unwrap();
        assert_eq!(t.file, "server-20261203.log");
        assert_eq!(t.lines, vec!["four", "five"]);
        assert!(t.truncated, "截掉前面的行要说出来");

        // 要得比文件还多：全给，不标截断
        let t = tail(&dir, "server", day("2026-12-03"), 50).unwrap();
        assert_eq!(t.lines.len(), 5);
        assert_eq!(t.lines[0], "one");
        assert!(!t.truncated);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_of_missing_file_is_not_found() {
        let dir = tmp("tail-missing");
        let err = tail(&dir, "server", day("2026-12-03"), 10).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    /// 文件很大时只读尾段，且**第一行必须是完整的一行**——
    /// 从字节中间切进去会得到半个时间戳，看着像日志坏了。
    #[test]
    fn tail_of_a_huge_file_keeps_whole_lines() {
        let dir = tmp("tail-huge");
        fs::create_dir_all(&dir).unwrap();
        let mut body = String::new();
        let mut n = 0;
        while (body.len() as u64) < MAX_TAIL_BYTES * 2 {
            body.push_str(&format!("{n:06} 报文 END\n"));
            n += 1;
        }
        fs::write(dir.join("server-20261203.log"), &body).unwrap();
        let t = tail(&dir, "server", day("2026-12-03"), 100_000).unwrap();
        assert!(t.truncated, "大文件只读了尾段");
        for line in &t.lines {
            assert!(
                line.len() == "000000 报文 END".len() && line.ends_with("END"),
                "切出了半行：{line:?}"
            );
        }
        assert_eq!(
            t.lines.last().unwrap(),
            format!("{:06} 报文 END", n - 1).as_str()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 「读哪一个文件」不是用户输入：名字由 `file_name` 拼，日期再怪也出不了目录。
    #[test]
    fn tail_cannot_leave_the_log_dir() {
        let dir = tmp("tail-escape");
        fs::create_dir_all(&dir).unwrap();
        // 日期来自解析成功的 NaiveDate，构造不出 ../ 这种值；
        // 这里直接确认拼出来的路径永远落在 dir 下。
        for d in ["2026-12-03", "1999-01-01", "2999-12-31"] {
            let p = dir.join(file_name("server", day(d)));
            assert!(p.starts_with(&dir));
            assert_eq!(p.parent().unwrap(), dir);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ansi_filter_drops_color_and_keeps_text() {
        let mut f = AnsiFilter::default();
        let out = f.feed(
            "\x1b[2m2026-12-03T21:09:47Z\x1b[0m \x1b[32m INFO\x1b[0m 服务器已启动\n".as_bytes(),
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "2026-12-03T21:09:47Z  INFO 服务器已启动\n"
        );
    }

    /// tracing 一次事件一般一口气写完，但不保证：序列被切开也得照样去掉，
    /// 而且不许把第二段当正文留下（那会变成 `2m2026-…` 这种半截）。
    #[test]
    fn ansi_filter_survives_a_sequence_split_across_writes() {
        let mut f = AnsiFilter::default();
        let a = f.feed(b"pre\x1b[");
        assert_eq!(String::from_utf8(a).unwrap(), "pre");
        let b = f.feed(b"2m");
        assert!(b.is_empty(), "还没到正文，不该吐任何字节");
        let c = f.feed(b"post");
        assert_eq!(String::from_utf8(c).unwrap(), "post");
    }

    /// 只去掉 CSI：别的字节（含中文、单独的 ESC、不是 `ESC [` 的转义）一个都不能吞。
    #[test]
    fn ansi_filter_leaves_everything_else_alone() {
        let mut f = AnsiFilter::default();
        // ESC 后面不是 `[`：原样还回来
        let out = f.feed(b"a\x1bXb");
        assert_eq!(out, b"a\x1bXb");
        // 中文按字节走，不能被切坏
        let mut f = AnsiFilter::default();
        let out = f.feed("日志正常\n".as_bytes());
        assert_eq!(String::from_utf8(out).unwrap(), "日志正常\n");
        // 长得不像转义的长串不吞：到这里应当已经原样吐回来了
        let mut f = AnsiFilter::default();
        let long = b"\x1b[1234567890123456789012345678901234567890";
        let out = f.feed(long);
        assert!(!out.is_empty(), "超长的假转义要原样吐出来，不能凭空消失");
    }

    /// 端到端：真的走一遍 writer，文件里不许有 `\x1b`。
    #[test]
    fn file_copy_has_no_color_codes() {
        let dir = tmp("ansi-file");
        let log = DailyLog::new(&dir, "server").with_clock(|| day("2026-12-03"));
        log.write_to_file(
            b"\x1b[2m2026-12-03T10:00:00Z\x1b[0m \x1b[32m INFO\x1b[0m \xe5\xa5\xbd\n",
        );
        let body = fs::read(dir.join("server-20261203.log")).unwrap();
        assert!(
            !body.contains(&0x1b),
            "文件里不该有 ESC：{:?}",
            String::from_utf8_lossy(&body)
        );
        assert_eq!(
            String::from_utf8_lossy(&body),
            "2026-12-03T10:00:00Z  INFO 好\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 老文件（过滤上到写入端之前写的）里还有颜色码：读尾巴时也要去掉。
    #[test]
    fn tail_strips_color_from_old_files() {
        let dir = tmp("tail-ansi");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("server-20261203.log"),
            b"\x1b[2mone\x1b[0m\n\x1b[31mtwo\x1b[0m\n",
        )
        .unwrap();
        let t = tail(&dir, "server", day("2026-12-03"), 10).unwrap();
        assert_eq!(t.lines, vec!["one", "two"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
