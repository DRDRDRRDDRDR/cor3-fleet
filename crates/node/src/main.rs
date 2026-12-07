//! COR3 节点：连接服务器，操作本机的指纹浏览器。
//!
//! 启动：cor3-node [配置文件路径]，默认 ./node.json

mod bitbrowser;
mod cdp;
mod executor;
mod guard;
mod link;
mod playbooks;
mod spool;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::bitbrowser::BitBrowser;
use crate::executor::Executor;
use crate::link::{AccountEnv, NodeConfig};
use cor3_log::{DailyLog, LogTarget};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileConfig {
    node_id: String,
    server: String,
    #[serde(default)]
    register_code: String,
    #[serde(default = "default_token_file")]
    token_file: String,
    #[serde(default = "default_bb_url")]
    bitbrowser_url: String,
    bitbrowser_key_file: String,
    #[serde(default)]
    extension_dir: String,
    #[serde(default = "default_evidence")]
    evidence_dir: String,
    #[serde(default = "default_playbooks")]
    playbook_dir: String,
    #[serde(default = "default_spool")]
    spool_dir: String,
    /// 日志目录。空 = 用默认 `./logs`，`off` = 只写 stdout。
    #[serde(default)]
    log_dir: Option<String>,
    /// 默认 false：绝不在没人看着的时候打开或重开环境。
    #[serde(default)]
    allow_open: bool,
    #[serde(default)]
    accounts: Vec<AccountCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountCfg {
    alias: String,
    env_id: String,
}

fn default_token_file() -> String {
    "./node-token.txt".into()
}
fn default_bb_url() -> String {
    "http://127.0.0.1:54345".into()
}
fn default_evidence() -> String {
    "./evidence".into()
}
fn default_playbooks() -> String {
    "./playbooks".into()
}
fn default_spool() -> String {
    "./spool".into()
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let check_mode = args.iter().any(|a| a == "--check");
    let cfg_path = args
        .iter()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "node.json".to_string());
    let raw =
        std::fs::read_to_string(&cfg_path).with_context(|| format!("读不到配置文件 {cfg_path}"))?;
    let mut fc: FileConfig = serde_json::from_str(&raw).context("配置文件格式不对")?;

    // 允许用环境变量覆盖几个最常变的值。**这条是为运维留的**：
    // 配置文件是分发到各台机器上的（`dist/node-x/node.json`），
    // 服务器换了地址、或者同一台机器要临时连另一台服务器，
    // 不值得为改一行地址去修改那台机器上的文件并重启。
    //
    // 只覆盖**确实会变**的几个：服务器地址、注册码、指纹浏览器地址。
    // 不覆盖 `nodeId`/`accounts`：那些换了就等于换了个节点，应当改配置。
    //
    // 优先级：环境变量 > 配置文件。空了当作没设（避免 `export X=` 把配置清掉）。
    let mut overridden: Vec<(&str, String)> = vec![];
    apply_env_overrides(&mut fc, &|k| std::env::var(k).ok(), &mut overridden);

    // 日志在读到配置之后才接线：目录是配置里的（`logDir`，默认 ./logs），
    // `COR3_LOG_DIR` 可以临时改道或设成 off。配置读不出来时还没日志，
    // 但那种错会由 main 返回、打到 stderr 上，本来就看得见。
    let log_target = cor3_log::target(
        std::env::var("COR3_LOG_DIR").ok().as_deref(),
        fc.log_dir.as_deref().unwrap_or("./logs"),
    );
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "cor3_node=info".into())
    };
    match &log_target {
        LogTarget::Dir(dir) => {
            let log = DailyLog::new(dir, "node");
            let path = log.path_for_today();
            tracing_subscriber::fmt()
                .with_env_filter(filter())
                .with_writer(log)
                .init();
            tracing::info!(
                file = %path.display(),
                keep_days = cor3_log::DEFAULT_KEEP_DAYS,
                "日志同时写文件（每天一个，过期的自动清）"
            );
        }
        LogTarget::Off => {
            tracing_subscriber::fmt().with_env_filter(filter()).init();
            tracing::info!("日志只写 stdout（COR3_LOG_DIR=off）");
        }
    }

    if fc.accounts.is_empty() {
        tracing::warn!("配置里没有任何账号");
    }

    // 覆盖生效时要打出来：运维改完环境变量看不到效果，最常见的原因就是
    // 拼错变量名或值被引号包住，日志里没有痕迹就只能靠猜。
    for (field, change) in &overridden {
        tracing::info!(field = %field, change = %change, "配置被环境变量覆盖");
    }

    let bb_key = std::fs::read_to_string(&fc.bitbrowser_key_file)
        .with_context(|| format!("读不到指纹浏览器密钥 {}", fc.bitbrowser_key_file))?
        .trim()
        .to_string();

    let executor = Arc::new(Executor::new(
        BitBrowser::new(&fc.bitbrowser_url, bb_key),
        fc.extension_dir.clone(),
        &fc.evidence_dir,
        &fc.playbook_dir,
        fc.allow_open,
    ));

    if check_mode {
        return self_check(&fc, &executor, &log_target, &overridden).await;
    }

    let node_cfg = NodeConfig {
        node_id: fc.node_id.clone(),
        server: fc.server.clone(),
        version: VERSION.to_string(),
        accounts: fc
            .accounts
            .iter()
            .map(|a| AccountEnv {
                alias: a.alias.clone(),
                env_id: a.env_id.clone(),
            })
            .collect(),
    };

    let spool = std::sync::Arc::new(spool::Spool::new(&fc.spool_dir));

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;

    // 令牌：没有就注册一次并写下
    let mut token = std::fs::read_to_string(&fc.token_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    loop {
        if token.is_none() {
            match link::register(&http, &node_cfg, &fc.register_code).await {
                Ok(t) => {
                    if let Some(dir) = Path::new(&fc.token_file).parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    std::fs::write(&fc.token_file, &t)?;
                    tracing::info!("注册成功，令牌已保存");
                    token = Some(t);
                }
                Err(e) => {
                    tracing::error!(error = %e, "注册失败，5 秒后重试");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            }
        }

        let tok = token.clone().unwrap();
        match link::connect(&fc.server, &tok).await {
            Ok(ws) => {
                tracing::info!(node = %fc.node_id, server = %fc.server, "已连接服务器");
                let policy = cor3_common::GuardPolicy::default();
                if let Err(e) = link::run(
                    ws,
                    node_cfg.clone(),
                    executor.clone(),
                    policy,
                    spool.clone(),
                )
                .await
                {
                    tracing::warn!(error = %e, "连接结束");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "连接失败");
                // 令牌可能失效：清掉重注册
                let _ = std::fs::remove_file(&fc.token_file);
                token = None;
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// 只做 TCP 连通性检查，避免为一个自检再引入阻塞版 HTTP 客户端。
fn tcp_reachable(server: &str) -> bool {
    use std::net::ToSocketAddrs;
    let host_port = server
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let host_port = if host_port.contains(':') {
        host_port.to_string()
    } else if server.starts_with("https://") {
        format!("{host_port}:443")
    } else {
        format!("{host_port}:80")
    };
    match host_port.to_socket_addrs() {
        Ok(mut addrs) => addrs
            .next()
            .map(|a| {
                std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(5)).is_ok()
            })
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// 自检：不开浏览器，只验证配置、密钥、目录与服务器连通性。
/// 环境变量覆盖的清单：`(环境变量名, 配置字段名)`。
///
/// 只覆盖**确实会变**的三项。`nodeId` 与 `accounts` 不在里面——
/// 那些换了就等于换了台节点，应该改配置文件，不该用环境变量偷偷改。
const ENV_OVERRIDES: [(&str, &str); 3] = [
    ("COR3_SERVER", "server"),
    ("COR3_REGISTER_CODE", "registerCode"),
    ("COR3_BITBROWSER_URL", "bitbrowserUrl"),
];

/// 用环境变量覆盖配置里会变的那几项。
///
/// `get` 传进来而不是直接读 `std::env`：测试要能造各种组合（未设置 / 空串 /
/// 只有空格 / 值相同），真实环境变量没法在同一个进程里安全地反复改。
///
/// 规则：
/// - 变量不存在 → 用配置里的值；
/// - 变量存在但去空格后为空 → **也**用配置里的值。
///   这是为了防 `export COR3_SERVER=`（在 shell 里打错的常见形态）把地址清成空的，
///   那样节点连不上还看不出原因；
/// - 值相同 → 不算「覆盖」，不打日志（否则每次启动都刷三条无用记录）。
fn apply_env_overrides(
    fc: &mut FileConfig,
    get: &dyn Fn(&str) -> Option<String>,
    out: &mut Vec<(&'static str, String)>,
) {
    for (env_key, field) in ENV_OVERRIDES {
        let Some(raw) = get(env_key) else { continue };
        let v = raw.trim().to_string();
        if v.is_empty() {
            continue;
        }
        let old = match field {
            "server" => std::mem::replace(&mut fc.server, v.clone()),
            "registerCode" => std::mem::replace(&mut fc.register_code, v.clone()),
            _ => std::mem::replace(&mut fc.bitbrowser_url, v.clone()),
        };
        if old != v {
            out.push((field, format!("{old} -> {v}")));
        }
    }
}

/// 问服务器「这个注册码对不对」，不产生任何状态。
///
/// **必须是 async**：`main` 本身是 `async fn`，`self_check` 在 tokio 上下文里跑。
/// 早先版本在这里现建了一个 runtime 再 `block_on`，直接 panic：
/// `Cannot start a runtime from within a runtime`——那条错误只有在真机上跑才会看到，
/// `cargo test` 里因为没有外层 runtime 反而是绿的。
///
/// 三种结果要区分清楚，否则又变成「报错但看不出为什么」：
/// - 2xx：注册码对；
/// - 403：注册码错（这是本函数存在的意义）；
/// - 404：服务器是旧版本，没有这个接口——提示一并升级，但不说成「注册码错」；
/// - 其他：原样报出来。
async fn verify_register_code(server: &str, code: &str) -> Result<(), String> {
    let url = format!("{}/api/node/verify-code", server.trim_end_matches('/'));
    let body = serde_json::json!({ "registerCode": code });

    let resp = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|e| format!("建 HTTP 客户端失败：{e}"))?
        .post(&url)
        .json(&body)
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) if r.status() == reqwest::StatusCode::FORBIDDEN => Err(
            "服务器拒绝：注册码不对。核对服务器上的 COR3_REGISTER_CODE 与 node.json 的 registerCode"
                .to_string(),
        ),
        Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => Err(format!(
            "服务器没有 /api/node/verify-code（{} 可能是旧版本，请一并升级）",
            server
        )),
        Ok(r) => Err(format!("服务器返回 {}", r.status())),
        Err(e) => Err(format!("请求失败：{e}")),
    }
}

/// 检查扩展目录能不能被 Chrome `--load-extension` 加载。
///
/// 把一份脚本的 `pending` 拆成「界面流程待验证」与「函数名待核实」两类。
///
/// 返回 `(界面项, 函数名)`，界面项已剥掉 `ui:` 前缀（它给人读，不该带机器前缀）。
///
/// 抽成独立函数是为了能单测：这段逻辑第一版写错——`partition` 返回
/// `(匹配的, 不匹配的)`，我按 `(fns, uis)` 收，两类整个写反，
/// 输出变成「3 处界面流程待现场验证：__cor3RequestExpeditions…」。
/// 名字与类别错位比不分类更糟：读的人会去找一个根本不存在的函数。
fn split_pending(items: &[String]) -> (Vec<String>, Vec<String>) {
    let mut uis = vec![];
    let mut fns = vec![];
    for it in items {
        match it.strip_prefix("ui:") {
            Some(rest) => uis.push(rest.to_string()),
            None => fns.push(it.clone()),
        }
    }
    (uis, fns)
}

/// 返回 `(是否通过, 给自检看的说明)`。
///
/// 判据是目录里有没有 `manifest.json`——那是 Chrome 加载解包扩展的必要条件。
/// 只看"目录存在"不够：一个空目录、或者把 `src/` 而不是扩展根目录填进来，
/// 都会让浏览器静默不加载，而 `--check` 一路绿。
fn check_extension_dir(dir_str: &str) -> (bool, String) {
    let dir = std::path::Path::new(dir_str);
    let manifest = dir.join("manifest.json");
    if !dir.is_dir() {
        return (false, format!("{dir_str} 不是目录"));
    }
    if !manifest.is_file() {
        return (
            false,
            format!("{dir_str} 里没有 manifest.json（Chrome 加载扩展必须有它）"),
        );
    }
    (true, dir_str.to_string())
}

/// 把指纹浏览器接口的原始错误分类成给人看的话。
///
/// 抽成纯函数是因为分类逻辑要单测：`probe_bitbrowser` 本身要真连网络，
/// 在 CI 上没法跑。分类错了的后果很实在——把「key 不对」说成「连不上」，
/// 人会去查防火墙；把「没启动」说成「key 不对」，人会去重新粘贴密钥。
fn classify_bitbrowser_error(base: &str, raw: &str) -> String {
    if raw.contains("401") || raw.contains("403") || raw.contains("x-api-key") {
        format!("密钥被拒（{raw}）。核对 bitbrowserKeyFile 里的值与 BitBrowser 设置页上的一致")
    } else if raw.contains("请求指纹浏览器本地接口失败")
        || raw.contains("error sending request")
        || raw.contains("Connection refused")
        || raw.contains("connect")
    {
        format!("连不上 {base}。BitBrowser 开了吗？端口对吗？（{raw}）")
    } else {
        raw.to_string()
    }
}

/// 探一下指纹浏览器本地接口是否可用，返回运行中的环境数。
///
/// 只调 `ports`（查有哪些环境在跑），**不打开、不关闭任何环境**。
/// `--check` 可能在生产机上跑，自检绝不能改变任何状态。
async fn probe_bitbrowser(base: &str, key_file: &str) -> Result<usize, String> {
    let key = std::fs::read_to_string(key_file)
        .map_err(|e| format!("读不到密钥文件：{e}"))?
        .trim()
        .to_string();
    let bb = crate::bitbrowser::BitBrowser::new(base, key);
    bb.ports()
        .await
        .map(|m| m.len())
        .map_err(|e| classify_bitbrowser_error(base, &e.to_string()))
}

async fn self_check(
    fc: &FileConfig,
    executor: &Executor,
    log_target: &LogTarget,
    overridden: &[(&str, String)],
) -> Result<()> {
    let mut ok = true;
    let line = |name: &str, pass: bool, detail: String| {
        println!(
            "{} {:<28} {}",
            if pass { "[ok]  " } else { "[fail]" },
            name,
            detail
        );
    };

    line("配置文件", true, format!("{} 个账号", fc.accounts.len()));
    line("节点编号", !fc.node_id.is_empty(), fc.node_id.clone());
    line("服务器地址", !fc.server.is_empty(), fc.server.clone());

    // 覆盖生效时点明来源：`--check` 是运维用来确认配置的，
    // 只说「服务器地址 = X」而不说「X 来自环境变量」，改完不知道该信谁。
    if !overridden.is_empty() {
        let names: Vec<&str> = overridden.iter().map(|(f, _)| *f).collect();
        println!(
            "       （其中 {} 来自环境变量，优先于配置文件）",
            names.join(" / ")
        );
    }

    let key_ok = std::fs::read_to_string(&fc.bitbrowser_key_file)
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    line("指纹浏览器密钥", key_ok, fc.bitbrowser_key_file.clone());
    ok &= key_ok;

    // **API 真的应答吗？** 这一项以前只验「key 文件在不在」，不验能不能连上。
    // 实测过：`bitbrowserUrl` 指向一个没人监听的端口，自检照样 `[ok] 指纹浏览器密钥`，
    // 真跑任务才报「请求指纹浏览器本地接口失败」——而那句话看着像网络问题，
    // 实际可能是 BitBrowser 没启动、或端口填错了、或 key 与这个实例不匹配。
    //
    // 用 `ports` 做探针：它只查「有哪些环境在跑」，**不打开、不关闭任何环境**，
    // 是这套接口里最轻的只读调用。key 错了会 401，端口不通会连接失败，
    // 两种情况都说清楚是哪一种。
    //
    // 只读这一点很重要：`--check` 可能在生产机上跑，绝不能因为自检而开出浏览器。
    if key_ok {
        match probe_bitbrowser(&fc.bitbrowser_url, &fc.bitbrowser_key_file).await {
            Ok(n) => {
                line("指纹浏览器接口", true, fc.bitbrowser_url.clone());
                if n > 0 {
                    println!(
                        "[info] {:<28} {} 个环境在运行（自检不打开也不关闭它们）",
                        "运行中的环境", n
                    );
                }
            }
            Err(why) => {
                // 接口连不通**不判失败**：`allowOpen=false` 时节点本来就不需要它
                // （复用已经开着的环境），CI／无浏览器的机器上跑自检也不该红。
                // 用 `[warn]` 而不是 `[fail]`，把「连不上」和「配置错」区分开。
                println!("[warn] {:<28} {why}", "指纹浏览器接口");
            }
        }
    }

    // 扩展目录。**这一项以前完全不检查，是这轮补的**：
    // `extensionDir` 非空时会被原样拼进 BitBrowser 的 `--load-extension=`
    // 与 `--disable-extensions-except=` 两个启动参数（见 `BitBrowser::open`）。
    // 路径写错的话，浏览器照样能被打开、`--check` 也照样全绿，
    // 但扩展根本没加载 —— 页面上的 `__cor3*` 函数一个都没有，
    // 任务会以「页面上没有 __cor3CollectAll，扩展可能没加载」失败。
    // 那种错误看着像游戏改版，实际只是路径少了一层。
    //
    // 判据是 `manifest.json` 在不在：那是 Chrome 能 `--load-extension` 的必要条件。
    // 空字符串是**正常配置**（扩展预装在 BitBrowser 环境里，不靠启动参数注入），
    // 不作为失败，只说清楚"不注入、用环境里预装的"。
    if fc.extension_dir.trim().is_empty() {
        println!(
            "[info] {:<28} 未设置（不注入扩展，用 BitBrowser 环境里预装的）",
            "扩展目录"
        );
    } else {
        let (ok_dir, detail) = check_extension_dir(&fc.extension_dir);
        line("扩展目录", ok_dir, detail);
        ok &= ok_dir;
    }

    let spool = std::path::Path::new(&fc.spool_dir);
    let spool_ok = std::fs::create_dir_all(spool).is_ok()
        && std::fs::write(spool.join(".check"), b"1").is_ok()
        && std::fs::remove_file(spool.join(".check")).is_ok();
    line("回执目录可写", spool_ok, fc.spool_dir.clone());
    ok &= spool_ok;

    // 目录里躺着的 json 就是「还没被服务器确认的回执」。断线补发靠它们，
    // 数量一直不掉说明服务器那条路没通（自检不阻止启动，只把这个数报出来）。
    let waiting = spool::Spool::new(&fc.spool_dir).count();
    line(
        "待补发回执",
        true,
        format!("{waiting} 条（>0 且不下降说明服务器没回 ack）"),
    );

    let evidence_ok = std::fs::create_dir_all(&fc.evidence_dir).is_ok();
    line("证据目录可写", evidence_ok, fc.evidence_dir.clone());
    ok &= evidence_ok;

    // 日志写不进去不会拦住启动（stdout 还有一份），但等真出事那天才发现
    // 「日志一直是空的」就晚了，所以自检顺手写一个探针文件。
    match log_target {
        LogTarget::Dir(dir) => {
            let writable = cor3_log::probe_writable(dir);
            line(
                "日志目录可写",
                writable,
                format!(
                    "{}（每天一个文件，留 {} 天）",
                    dir.display(),
                    cor3_log::DEFAULT_KEEP_DAYS
                ),
            );
            ok &= writable;
        }
        LogTarget::Off => println!("[info] {:<28} 已关闭（只写 stdout）", "日志目录"),
    }

    // 脚本目录：少拷 playbooks/ 或名字对不上，只会在跑任务时静默「跳过 N 步」，
    // 所以自检就按动作表把每个脚本过一遍，坏的逐个点名。
    let books = playbooks::scan(
        std::path::Path::new(&fc.playbook_dir),
        &cor3_common::GuardPolicy::default(),
    );
    line(
        "脚本目录",
        books.ok(),
        format!("{} 个脚本通过{}", books.names.len(), books.detail()),
    );
    ok &= books.ok();
    for (file, why) in &books.broken {
        line(&format!("脚本 {file}"), false, why.clone());
    }
    for file in &books.ignored {
        println!("[warn] 脚本 {file} 不是 .json，节点与服务器都不会用到（脚本库只放 .json）");
    }
    // 「能跑」和「验过」是两件事。函数名对不上时 helper_call 会在页面里报错、
    // 任务按 unknown 结束，一串 unknown 又会让那条工作流被停发——所以自检就把
    // 「哪些东西还没在真实环境核对过」摆出来，别等六个号跑挂了再回头猜。
    //
    // 两类待核实项分开说：`__cor3*` 是函数名没核，`ui:` 是界面流程没验过。
    // 混成一句「函数名待现场核实」会让人以为 `ui:` 那些也是函数名，
    // 然后去找一个根本不存在的函数。
    for b in &books.pending {
        let (uis, fns) = split_pending(&b.functions);
        if !fns.is_empty() {
            println!(
                "[warn] 脚本 {:<24} {} 个函数名待现场核实：{}",
                b.name,
                fns.len(),
                fns.join("、")
            );
        }
        if !uis.is_empty() {
            println!(
                "[warn] 脚本 {:<24} {} 处界面流程待现场验证：",
                b.name,
                uis.len()
            );
            for u in &uis {
                println!("       · {u}");
            }
        }
        if let Some(note) = &b.note {
            println!("       备注：{note}");
        }
        println!("       核实后从脚本的 pending 里删掉对应项，总管才会派它");
    }

    let health = tcp_reachable(&fc.server);
    line("服务器端口可达", health, fc.server.clone());
    ok &= health;

    // 注册码是否正确。**这一步以前没有，是这轮补的**：
    // 实测注册码写错时 `--check` 全部 [ok]、退出码 0，真启动却立刻
    // `注册被拒绝：403 Forbidden` 并每 5 秒重试，永远起不来。
    // 用户看到"自检全绿"会以为问题在别处（网络、防火墙、配置文件），
    // 实际只是注册码多打了个字符。
    //
    // 只调 `verify-code`，不调 `register`：自检不该在服务器上留下节点与账号。
    if health {
        match verify_register_code(&fc.server, &fc.register_code).await {
            Ok(()) => line(
                "注册码",
                true,
                if fc.register_code.is_empty() {
                    "未设置（服务器也允许空注册码时正常）".to_string()
                } else {
                    "服务器认可".to_string()
                },
            ),
            Err(e) => {
                line("注册码", false, e);
                ok = false;
            }
        }
    } else {
        println!("[skip] {:<28} 服务器端口不通，注册码无从验证", "注册码");
    }

    // 令牌不存在不算失败：首次正常启动会用注册码换一个，自检只看它读得到读不到
    match std::fs::read_to_string(&fc.token_file) {
        Ok(t) if !t.trim().is_empty() => line("节点令牌", true, "已存在".into()),
        // 没有令牌不是错误：首次正常启动会用注册码换一个
        _ => println!(
            "[info] 节点令牌                     {}（首次启动时换取）",
            fc.token_file
        ),
    }

    // 只用到编译器检查，不实际打开浏览器
    let _ = executor;

    println!();
    if ok {
        println!("自检通过。");
        Ok(())
    } else {
        anyhow::bail!("自检未通过，先修上面标 [fail] 的项");
    }
}

#[cfg(test)]
mod example_config {
    use super::*;

    /// `pending` 分成两类，分类不能混。
    ///
    /// 这条钉的是一个真犯过的错：`partition` 返回 `(匹配的, 不匹配的)`，
    /// 而第一版把元组当成 `(fns, uis)` 收，于是 `ui:` 项被当成函数名打印，
    /// 输出变成「3 处界面流程待现场验证：**__cor3RequestExpeditions**…」。
    /// **名字与类别对不上比不分类更糟**——读的人会去找一个根本不存在的函数。
    #[test]
    fn pending_splits_into_ui_flows_and_function_names() {
        let raw: Vec<String> = vec![
            "__cor3RefreshAllMarketsSequential".into(),
            "ui:回车之后是否真的导航".into(),
            "__cor3AutoJobTake".into(),
            "ui:固件列表的选择器是什么".into(),
        ];
        let (uis, fns) = split_pending(&raw);

        assert_eq!(
            fns,
            vec!["__cor3RefreshAllMarketsSequential", "__cor3AutoJobTake"],
            "函数名里不能混进 ui: 项"
        );
        assert_eq!(
            uis,
            vec!["回车之后是否真的导航", "固件列表的选择器是什么"],
            "界面项要剥掉 ui: 前缀，直接给人读"
        );

        // 只有一类时，另一类必须是空的（不能把顺序搞混导致全进同一侧）
        let only_fn = vec!["__cor3X".to_string()];
        let (u, f) = split_pending(&only_fn);
        assert!(u.is_empty(), "没有 ui: 项时界面侧应为空");
        assert_eq!(f, vec!["__cor3X"]);

        let only_ui = vec!["ui:某流程".to_string()];
        let (u, f) = split_pending(&only_ui);
        assert!(f.is_empty(), "没有函数名时函数侧应为空");
        assert_eq!(u, vec!["某流程"]);

        // 空输入不该 panic
        let (u, f) = split_pending(&[]);
        assert!(u.is_empty() && f.is_empty());
    }

    fn example() -> &'static str {
        include_str!("../../../configs/node.example.json")
    }

    /// 扩展目录检查：只有「目录存在 + 里面有 manifest.json」才算通过。
    ///
    /// 这条补的是一个真实盲区：`extensionDir` 非空时会被拼进
    /// `--load-extension=` 启动参数，路径写错时浏览器照样能打开、
    /// `--check` 照样全绿，但扩展没加载，页面上的 `__cor3*` 一个都没有，
    /// 任务会报「扩展可能没加载」——看着像游戏改版，实际是路径少了一层。
    #[test]
    fn extension_dir_requires_a_manifest() {
        let root = std::env::temp_dir().join(format!("cor3-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("empty-dir")).unwrap();
        std::fs::create_dir_all(root.join("good")).unwrap();
        std::fs::write(root.join("good").join("manifest.json"), "{}").unwrap();

        // 1) 目录不存在：不通过，且说明里点出「不是目录」
        let missing = root.join("nope");
        let (okm, why) = check_extension_dir(missing.to_str().unwrap());
        assert!(!okm, "不存在的路径不该通过");
        assert!(why.contains("不是目录"), "说明要能看出是哪类问题：{why}");

        // 2) 目录存在但空：不通过，且点名缺 manifest.json
        let empty = root.join("empty-dir");
        let (oke, why) = check_extension_dir(empty.to_str().unwrap());
        assert!(!oke, "没有 manifest.json 的目录不该通过");
        assert!(
            why.contains("manifest.json"),
            "说明要点出缺的是 manifest.json：{why}"
        );

        // 3) 正常扩展目录：通过
        let good = root.join("good");
        let (okg, _) = check_extension_dir(good.to_str().unwrap());
        assert!(okg, "有 manifest.json 的目录应当通过");

        // 4) 把文件当目录传进来：不通过（不能因为「路径存在」就放行）
        let as_file = root.join("good").join("manifest.json");
        let (okf, _) = check_extension_dir(as_file.to_str().unwrap());
        assert!(!okf, "文件路径不该被当成扩展目录");

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 空字符串是**正常配置**，不该被当成错误。
    ///
    /// `dist/node-b/node.json` 里 `extensionDir` 就是空的——
    /// 那种部署方式靠 BitBrowser 环境里预装的扩展，不走启动参数注入。
    /// 自检对它的输出是 `[info] 未设置…`，不参与 ok/fail 判断。
    #[test]
    fn empty_extension_dir_is_not_a_failure() {
        // 这个测试钉的是「self_check 里对空串走 info 分支」这个约定。
        // 用源码断言而不是调用 self_check，因为后者需要真的去连服务器。
        let src = include_str!("main.rs");
        let branch = src
            .split("if fc.extension_dir.trim().is_empty()")
            .nth(1)
            .expect("找不到空串分支");
        let head = branch.split("} else {").next().unwrap_or("");
        assert!(
            head.contains("[info]"),
            "空扩展目录应当走 info 分支而不是 fail：{head}"
        );
        assert!(
            !head.contains("ok &="),
            "空扩展目录不该影响自检总结果：{head}"
        );
    }

    /// 指纹浏览器接口的错误分类：三种情况的处置完全不同，不能混。
    ///
    /// 分类错了的后果很实在：把「key 不对」说成「连不上」，人会去查防火墙；
    /// 把「BitBrowser 没启动」说成「key 不对」，人会去重新粘贴密钥——
    /// 两种都会白耗半小时，而真正的原因就摆在那句提示的反面。
    #[test]
    fn bitbrowser_errors_are_classified_by_cause() {
        // 1) key 被拒：BitBrowser 的真实报错文本（2026-12-07 实测抄下来的）
        let key_err = r#"指纹浏览器返回 403 Forbidden：{"jsonrpc":"2.0","error":{"code":-32001,"message":"header.x-api-key验证失败，请检查比特浏览器软件是否正确设置Local API Token，接口调用是否正确传入x-api-key"},"id":null}"#;
        let out = classify_bitbrowser_error("http://127.0.0.1:54345", key_err);
        assert!(out.contains("密钥被拒"), "403 应当归成「密钥被拒」：{out}");
        assert!(
            out.contains("bitbrowserKeyFile"),
            "提示要指向具体的配置文件字段：{out}"
        );

        // 2) 连不上：reqwest 连接失败的典型文本
        let conn_err = "请求指纹浏览器本地接口失败";
        let out = classify_bitbrowser_error("http://127.0.0.1:19998", conn_err);
        assert!(out.contains("连不上"), "连接失败应当归成「连不上」：{out}");
        assert!(out.contains("19998"), "提示里要带上是哪个地址连不上：{out}");
        assert!(out.contains("BitBrowser"), "要提醒对方是不是没启动：{out}");

        // 3) 认不出的错误：原样带出来，不硬塞进前两类
        let odd = "端口响应里没有 data";
        let out = classify_bitbrowser_error("http://x", odd);
        assert_eq!(out, odd, "认不出就原样显示，不要瞎归类");
    }

    fn sample_config() -> FileConfig {
        serde_json::from_str(example()).expect("示例配置解析失败")
    }

    /// 环境变量能覆盖服务器地址——这是运维最常用的那条。
    ///
    /// 场景：`dist/node-x/node.json` 是分发到各台机器上的，服务器换了地址，
    /// 不值得为改一行地址去碰那台机器上的文件。设个 `COR3_SERVER` 再起就行。
    #[test]
    fn env_overrides_server_and_reports_it() {
        let mut fc = sample_config();
        let before = fc.server.clone();
        let mut log = vec![];

        apply_env_overrides(
            &mut fc,
            &|k| match k {
                "COR3_SERVER" => Some("http://10.0.0.9:27070".into()),
                _ => None,
            },
            &mut log,
        );

        assert_eq!(fc.server, "http://10.0.0.9:27070");
        assert_eq!(log.len(), 1, "只该记一条");
        assert_eq!(log[0].0, "server");
        assert!(
            log[0].1.contains(&before) && log[0].1.contains("10.0.0.9"),
            "日志要能看出从哪改到哪：{}",
            log[0].1
        );
    }

    /// 空值 / 只有空格 / 未设置，都不该覆盖。
    ///
    /// `export COR3_SERVER=`（= 后面什么都没写）是最常见的打错形态。
    /// 如果把它当成「覆盖成空」，节点会拿着空地址去连，报错还看不出是环境变量惹的。
    #[test]
    fn empty_env_does_not_override() {
        for raw in [None, Some(""), Some("   "), Some("\t\n")] {
            let mut fc = sample_config();
            let before = (
                fc.server.clone(),
                fc.register_code.clone(),
                fc.bitbrowser_url.clone(),
            );
            let mut log = vec![];
            apply_env_overrides(&mut fc, &|_| raw.map(str::to_string), &mut log);
            assert_eq!(
                (
                    fc.server.clone(),
                    fc.register_code.clone(),
                    fc.bitbrowser_url.clone()
                ),
                before,
                "raw={raw:?} 不该改动配置"
            );
            assert!(log.is_empty(), "raw={raw:?} 不该记覆盖");
        }
    }

    /// 值相同不算「覆盖」——否则每次启动都刷三条无用日志，真出问题时反而看不见。
    #[test]
    fn same_value_is_not_reported_as_override() {
        let mut fc = sample_config();
        let same = fc.server.clone();
        let mut log = vec![];
        apply_env_overrides(
            &mut fc,
            &|k| match k {
                "COR3_SERVER" => Some(same.clone()),
                _ => None,
            },
            &mut log,
        );
        assert_eq!(fc.server, same);
        assert!(log.is_empty(), "值没变就不该记");
    }

    /// 首尾空格要去掉：环境变量里带空格（复制粘贴常见）不该原样塞进地址。
    #[test]
    fn env_value_is_trimmed() {
        let mut fc = sample_config();
        let mut log = vec![];
        apply_env_overrides(
            &mut fc,
            &|k| match k {
                "COR3_BITBROWSER_URL" => Some("  http://127.0.0.1:9999 \n".into()),
                _ => None,
            },
            &mut log,
        );
        assert_eq!(fc.bitbrowser_url, "http://127.0.0.1:9999");
    }

    /// 不许覆盖 `nodeId` 与 `accounts`。
    ///
    /// 那两项换了等于换了台节点（身份与它管的浏览器环境），
    /// 用环境变量偷偷改会让服务器那边出现"同一个 envId 挂在两个 nodeId 下"，
    /// 查起来极难。要换就改文件。
    #[test]
    fn env_does_not_touch_identity_or_accounts() {
        let mut fc = sample_config();
        let node_id = fc.node_id.clone();
        let accs = fc.accounts.len();
        let mut log = vec![];
        apply_env_overrides(&mut fc, &|k| Some(format!("http://changed/{k}")), &mut log);
        assert_eq!(fc.node_id, node_id, "nodeId 不该被环境影响");
        assert_eq!(fc.accounts.len(), accs, "accounts 不该被环境影响");
        // 三个可覆盖项都改了，日志里也只该出现那三个字段名
        for (field, _) in &log {
            assert!(
                ["server", "registerCode", "bitbrowserUrl"].contains(field),
                "记了不该覆盖的字段：{field}"
            );
        }
    }

    /// 仓库里的示例配置必须能被当前版本解析。
    /// 加了一个必填字段却忘了改示例，新人 `cp` 之后第一句就是「配置文件格式不对」，
    /// 而他手上没有任何办法看出是示例过期而不是自己填错。
    #[test]
    fn example_config_still_parses() {
        let fc: FileConfig = serde_json::from_str(example()).expect("示例配置解析失败");

        assert_eq!(fc.node_id, "node-a");
        assert!(
            fc.server.starts_with("http://"),
            "示例服务器地址要是 http 开头"
        );
        assert_eq!(fc.accounts.len(), 3, "示例应当演示「一台机器多个账号」");
        assert_eq!(
            fc.accounts
                .iter()
                .map(|a| a.alias.as_str())
                .collect::<Vec<_>>(),
            ["seq1", "seq2", "seq3"]
        );
        assert!(fc.accounts.iter().all(|a| !a.env_id.is_empty()));
        assert!(!fc.bitbrowser_key_file.is_empty());
        assert!(!fc.extension_dir.is_empty());
    }

    /// 红线：示例配置不许默认允许打开环境。
    /// `cp` 一份示例就等于拿到一份「绝不擅自开环境」的配置，这是刻意的默认值。
    #[test]
    fn example_config_never_allows_opening_environments() {
        let fc: FileConfig = serde_json::from_str(example()).expect("示例配置解析失败");
        assert!(!fc.allow_open, "示例配置不许默认 allowOpen: true");
        assert!(
            !example().contains("allowOpen"),
            "示例里干脆别写 allowOpen——免得有人复制时顺手改成 true 就提交了"
        );
    }

    /// 缺字段按默认值补齐：老配置不该因为加了新字段就起不来
    /// （和状态文件那条同一个道理，只是这里没有「读不出来」这回事）。
    #[test]
    fn minimal_config_falls_back_to_defaults() {
        let fc: FileConfig = serde_json::from_str(
            r#"{"nodeId":"n1","server":"http://127.0.0.1:8421","bitbrowserKeyFile":"./b.key"}"#,
        )
        .expect("最小配置应当能解析");

        assert_eq!(fc.token_file, "./node-token.txt");
        assert_eq!(fc.bitbrowser_url, "http://127.0.0.1:54345");
        assert_eq!(fc.playbook_dir, "./playbooks");
        assert_eq!(fc.spool_dir, "./spool");
        assert_eq!(fc.evidence_dir, "./evidence");
        assert_eq!(fc.log_dir, None);
        assert!(!fc.allow_open);
        assert!(fc.accounts.is_empty());
    }
}
