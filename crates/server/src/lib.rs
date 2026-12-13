//! 服务器程序的库部分，便于集成测试直接起一个实例。

pub mod agent;
pub mod api;
pub mod llm;
pub mod panel;
pub mod planner;
pub mod scheduler;
pub mod store;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use sha2::{Digest, Sha256};

use llm::LlmClient;
use store::Store;

pub struct AppState {
    pub store: Store,
    pub llm: LlmClient,
    pub admin_token: String,
    pub register_code: String,
    pub planner_model: String,
    /// 主模型的上游不可用时依次尝试的备用模型。
    ///
    /// 空表示关掉降级（`COR3_MODEL_FALLBACKS=off`）。
    /// 2026-12-13 之前没有这个字段：主模型一被限流，总管就连败到人来看为止。
    pub planner_fallbacks: Vec<String>,
    /// 「某个模型刚失败过」的冷却表。进程内内存，不落盘。
    pub llm_cooldowns: crate::llm::Cooldowns,
    pub playbook_dir: PathBuf,
    pub evidence_dir: PathBuf,
    /// 服务器日志目录；`COR3_LOG_DIR=off` 时是 `None`，`/api/admin/log` 直接说「已关闭」。
    pub log_dir: Option<PathBuf>,
}

impl AppState {
    /// 这里参数确实多，但每一个都是启动时必须注入的依赖。
    ///
    /// 拆成一个 `Config` 结构体表面上看更"干净"，实际上只是把参数列表
    /// 从函数签名挪到结构体字段——调用方照样要一个个填，还多一层间接。
    /// 而且这几个值来源不同（命令行环境变量 / 可选 / 有默认），
    /// 塞进同一个结构体会让"哪些是必填"变得不明显。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Store,
        llm: LlmClient,
        admin_token: impl Into<String>,
        register_code: impl Into<String>,
        planner_model: impl Into<String>,
        planner_fallbacks: Vec<String>,
        playbook_dir: impl Into<PathBuf>,
        evidence_dir: impl Into<PathBuf>,
        log_dir: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            llm,
            admin_token: admin_token.into(),
            register_code: register_code.into(),
            planner_model: planner_model.into(),
            planner_fallbacks,
            llm_cooldowns: crate::llm::Cooldowns::default(),
            playbook_dir: playbook_dir.into(),
            evidence_dir: evidence_dir.into(),
            log_dir,
        })
    }

    pub fn playbook_names(&self) -> Vec<String> {
        playbook_names_in(&self.playbook_dir)
    }
}

/// 列出脚本库里的脚本名（去掉 `.json`），给总管的提示词用。
///
/// 和节点执行器一套规则：执行器只读 `<名字>.json`（见 `crates/node/src/executor.rs`），
/// 所以这里也只列 `.json`。以前把 `.yaml` 也算进来，目录里多放一个 YAML 就会出现
/// 「总管看得到、节点跑不了」，而且失败表现是「跳过 N 步」，看着像参数没给对。
///
/// **带 `pending` 的脚本不列。** 那种脚本里的 `__cor3*` 函数名还没在真实环境核对过，
/// 派出去的结果是 `helper_call` 在页面里报错、任务按 `unknown` 结束；`unknown` 又会让
/// 那条工作流连续失败，最后被「空转停发」。所以「没验过」= 不进清单，
/// 人工核对时仍可以直接下发（名字不经过这份清单）。
pub fn playbook_names_in(dir: &Path) -> Vec<String> {
    let mut out = vec![];
    for (name, pending) in read_playbooks(dir) {
        if pending.is_empty() {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// 脚本库里「能跑、但还有函数名没核实过」的那几份（按名字排序）。
///
/// 服务器自己没有浏览器，核实不了；这份清单的用处是「别让人以为脚本库只有那六个」——
/// `--check` 会逐条点名，这里给测试与文档一个可核对的落点。
pub fn playbook_pending_in(dir: &Path) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = read_playbooks(dir)
        .into_iter()
        .filter(|(_, pending)| !pending.is_empty())
        .collect();
    out.sort();
    out
}

/// 扫一遍目录，返回 `(脚本名, 待核实函数名)`。解析不了的文件直接跳过——
/// 它们跑起来也不会成功，`cor3-node --check` 会逐条点名，不必在这里重复报一遍。
fn read_playbooks(dir: &Path) -> Vec<(String, Vec<String>)> {
    read_playbook_files(dir)
        .into_iter()
        .map(|(name, book)| (name, book.pending))
        .collect()
}

/// 扫一遍目录，返回 `(脚本名, 解析好的脚本)`。解析不了的文件照样跳过（理由同上）。
fn read_playbook_files(dir: &Path) -> Vec<(String, cor3_common::PlaybookFile)> {
    let mut out = vec![];
    let policy = cor3_common::GuardPolicy::default();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let Some(stem) = p
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(cor3_common::playbook_stem)
        else {
            continue;
        };
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(book) = cor3_common::parse_playbook(&raw, &policy) else {
            continue;
        };
        out.push((stem.to_string(), book));
    }
    out
}

/// 脚本库里「展开后能读到余额/名望」的那些脚本名。
///
/// 「expect 采纳」的分母 `judgeable` 原本只看任务**顶层**动作有没有 `observe_status`，
/// 于是 `{"do":"playbook","name":"market-refresh"}` 这种任务被一律算成「判不动」——
/// 它跑起来明明读了一次余额，只是那一步藏在脚本文件里，服务器看不见。
/// 分母因此偏小，面板上那个比例就没法用来问责提示词。
///
/// 这里把脚本目录读一遍（和 `playbook_names_in` 同一套解析、同一条 `parse_playbook`），
/// 只回答一个问题：这份脚本展开后有没有 `observe_status`。判断的依据是**文件内容**，
/// 不是名字——`valuable-sell.json` 就没有 `observe_status`（它只截图），
/// 而 `market-refresh.json` 有；按名字猜会在这种地方猜错。
///
/// 口径的边界：这里读的是服务器本机的脚本目录，节点上跑的是它自己那份。
/// 两边不一致时结论会偏——所以脚本库必须随仓库一起部署（`docs/DEPLOY.md` 里要求整目录同步）。
pub fn playbooks_reading_status(dir: &Path) -> std::collections::BTreeSet<String> {
    read_playbook_files(dir)
        .into_iter()
        .filter(|(_, book)| {
            book.steps
                .iter()
                .any(|a| matches!(a, cor3_common::Action::ObserveStatus))
        })
        .map(|(name, _)| name)
        .collect()
}

pub fn hash_token(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    format!("{:x}", h.finalize())
}

/// 组装 HTTP 路由：管理接口、节点长连接、面板。
/// 网关是独立进程（LiteLLM），不在本进程里。
pub fn build_router(state: Arc<AppState>) -> Router {
    api::router(state)
}

#[cfg(test)]
mod tests {
    use super::{playbook_names_in, playbook_pending_in, playbooks_reading_status};
    use cor3_common::GuardPolicy;
    use std::path::Path;

    /// 脚本库里的每个脚本都必须能被解析成动作序列，且不能踩动作红线。
    ///
    /// 校验用的是 `cor3_common::validate_playbook`——和 `cor3-node --check` 同一个函数，
    /// 服务器这边红了就等于新机器上自检也会红。
    #[test]
    fn playbooks_parse_and_are_safe() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let policy = GuardPolicy::default();
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("playbooks 目录不存在") {
            let p = entry.unwrap().path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let raw = std::fs::read_to_string(&p).unwrap();
            cor3_common::validate_playbook(&raw, &policy)
                .unwrap_or_else(|e| panic!("{} 不合规：{e}", p.display()));
            checked += 1;
        }
        assert!(checked >= 5, "至少应当有 5 个脚本，实际 {checked}");
    }

    /// 列给总管的脚本名必须和节点能跑的一组：只 `.json`，别的扩展名一个都不列。
    #[test]
    fn playbook_names_lists_only_json_files() {
        let dir = std::env::temp_dir().join(format!("cor3-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested.json")).expect("建不了临时目录");
        std::fs::write(dir.join("daily-ops.json"), r#"[{"do":"observe_status"}]"#).unwrap();
        std::fs::write(dir.join("Legacy.JSON"), r#"[{"do":"observe_status"}]"#).unwrap();
        std::fs::write(dir.join("market.yaml"), "- do: wait").unwrap();
        std::fs::write(dir.join("README.md"), "说明").unwrap();

        assert_eq!(
            playbook_names_in(&dir),
            vec!["Legacy".to_string(), "daily-ops".to_string()],
            "只该列出 .json（大小写不敏感），目录与 .yaml/.md 都不算"
        );
        assert_eq!(
            playbook_names_in(&dir.join("missing-dir")),
            Vec::<String>::new(),
            "目录不存在时返回空，不 panic"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 仓库里「在派」的脚本都要被列出来，且一个 `.yaml` 都没有
    /// （有就说明脚本库混进了节点跑不了的）。
    ///
    /// **不写死数量。** 原来这里是 `assert_eq!(names.len(), 6)`，
    /// 每加一份脚本就要回来改一次数字 —— 而这条测试的目的是
    /// 「列出来的名字都有对应的 .json」，不是「脚本库永远只有 6 个」。
    /// 2026-12-09 加 `mainline-diagnose` 时它立刻假红，就是这么来的。
    #[test]
    fn repo_playbook_names_are_all_json() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let names = playbook_names_in(&dir);
        assert!(
            !names.is_empty(),
            "一个可派脚本都没有：要么目录空了，要么扫描路径错了"
        );
        for n in &names {
            assert!(
                dir.join(format!("{n}.json")).is_file(),
                "{n} 没有对应的 .json"
            );
            assert!(
                !dir.join(format!("{n}.yaml")).is_file(),
                "{n} 只有 .yaml 版本：节点只读 .json，那份跑不了"
            );
        }
    }

    /// 「哪份脚本展开后会读数」必须按**文件内容**答，不能按名字猜。
    ///
    /// 这条同时钉住了两件真实存在的事：`valuable-sell.json` 只截图、不读余额
    /// （按名字猜「卖货当然要知道赚了多少」就会猜错），而三份带 `pending` 的细版脚本
    /// 里是有 `observe_status` 的——判定跟「能不能派」是两件事，人手工下发时照样会跑。
    #[test]
    fn playbooks_reading_status_reads_steps_not_names() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let reads = playbooks_reading_status(&dir);
        assert!(reads.contains("market-refresh"), "{reads:?}");
        assert!(reads.contains("status-snapshot"), "{reads:?}");
        assert!(reads.contains("daily-ops"), "{reads:?}");
        assert!(
            !reads.contains("keep-alive"),
            "保活只触发扩展，不读数：{reads:?}"
        );
        assert!(
            !reads.contains("valuable-sell"),
            "这份脚本只有 ext_trigger/wait/observe_shot，猜名字会把它算成能读数：{reads:?}"
        );
        assert!(
            reads.contains("valuable-sell-steps"),
            "pending 不影响「会不会读数」：{reads:?}"
        );
        assert!(
            playbooks_reading_status(&dir.join("missing-dir")).is_empty(),
            "目录不存在时给空集合，不 panic"
        );
    }

    /// 「待现场核实」的脚本不许出现在总管的清单里。
    /// 它们语法没问题、能跑，但里面的 `__cor3*` 函数名没在真实环境核对过：
    /// 派出去只会得到一堆 unknown，然后那条工作流被空转停发——
    /// 表现是「系统自己把自己关了」，查起来极难。所以宁可不派。
    #[test]
    fn pending_playbooks_are_kept_away_from_the_planner() {
        let dir = std::env::temp_dir().join(format!("cor3-names-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ready.json"), r#"[{"do":"observe_status"}]"#).unwrap();
        std::fs::write(
            dir.join("guess.json"),
            r#"{"note":"没验过","pending":["__cor3SellItems"],
                "steps":[{"do":"helper_call","fn":"__cor3SellItems","args":[]}]}"#,
        )
        .unwrap();

        assert_eq!(playbook_names_in(&dir), vec!["ready".to_string()]);
        assert_eq!(
            playbook_pending_in(&dir),
            vec![("guess".to_string(), vec!["__cor3SellItems".to_string()])]
        );
        // 待核实的脚本照样在目录里、照样能手工下发，只是不经过这份清单
        assert!(dir.join("guess.json").is_file());

        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 仓库里的细化版脚本必须仍然是「待核实」，否则它们会被总管派到真号上。
    ///
    /// **2026-12-07 放宽了断言方向**：原来要求待核实清单**恰好等于**这三份，
    /// 于是新增一份待核实脚本（`mainline-open-browser`，主线开浏览器）
    /// 会让这条红。它守的是「已有的不许悄悄变成已验证」，不是「不许新增」。
    /// 现在改成「这三份必须在场」，新增脚本不受影响；
    /// 但谁删了其中任何一份的 `pending`，仍然会红。
    #[test]
    fn repo_pending_playbooks_are_exactly_the_three_step_versions() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let pending: Vec<String> = playbook_pending_in(&dir)
            .into_iter()
            .map(|(n, _)| n)
            .collect();

        for want in [
            "expedition-collect-steps",
            "market-refresh-steps",
            "valuable-sell-steps",
        ] {
            assert!(
                pending.contains(&want.to_string()),
                "{want} 不在待核实清单里了——是不小心把 pending 删了？当前：{pending:?}"
            );
        }

        // 已核实清单里绝不能出现它们——那意味着它们会被总管派到真号上。
        let verified = playbook_names_in(&dir);
        for p in &pending {
            assert!(
                !verified.contains(p),
                "{p} 既在待核实又在可派清单里，核实状态不一致"
            );
        }
    }
}
