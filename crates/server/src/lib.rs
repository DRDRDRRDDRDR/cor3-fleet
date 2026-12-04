//! 服务器程序的库部分，便于集成测试直接起一个实例。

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
    pub playbook_dir: PathBuf,
    pub evidence_dir: PathBuf,
    /// 服务器日志目录；`COR3_LOG_DIR=off` 时是 `None`，`/api/admin/log` 直接说「已关闭」。
    pub log_dir: Option<PathBuf>,
}

impl AppState {
    pub fn new(
        store: Store,
        llm: LlmClient,
        admin_token: impl Into<String>,
        register_code: impl Into<String>,
        planner_model: impl Into<String>,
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
        out.push((stem.to_string(), book.pending));
    }
    out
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
    use super::{playbook_names_in, playbook_pending_in};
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

    /// 仓库里那 6 个「在派」的脚本都要被列出来，且一个 `.yaml` 都没有
    /// （有就说明脚本库混进了节点跑不了的）。
    #[test]
    fn repo_playbook_names_are_all_json() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let names = playbook_names_in(&dir);
        assert_eq!(names.len(), 6, "脚本名不对：{names:?}");
        for n in &names {
            assert!(dir.join(format!("{n}.json")).is_file(), "{n} 没有对应的 .json");
        }
    }

    /// 「待现场核实」的脚本不许出现在总管的清单里。
    ///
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
    #[test]
    fn repo_pending_playbooks_are_exactly_the_three_step_versions() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let pending: Vec<String> = playbook_pending_in(&dir).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            pending,
            vec![
                "expedition-collect-steps".to_string(),
                "market-refresh-steps".to_string(),
                "valuable-sell-steps".to_string()
            ],
            "待核实清单变了：{pending:?}"
        );
    }
}
