//! 脚本目录扫描：`cor3-node --check` 用它在不打开浏览器的前提下把脚本过一遍。
//!
//! 只看目录，不碰浏览器、不碰游戏。目的是把「部署时少拷了 playbooks/」「名字对不上」
//! 「脚本里写了 restore」这类问题挡在启动之前——否则它们只会在跑任务时变成
//! 「跳过 N 步」或「一步都没跑」，看着像参数没给对。

use std::path::Path;

use cor3_common::GuardPolicy;

/// 一次扫描的结果。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Scan {
    /// 通过校验的脚本名（文件名去掉 `.json`）。
    pub names: Vec<String>,
    /// 没过的：文件名 + 原因。目录本身读不到也记在这里。
    pub broken: Vec<(String, String)>,
    /// 扩展名不是 `.json` 的文件：节点与服务器都只认 `<名字>.json`，这些等于摆设。
    pub ignored: Vec<String>,
}

impl Scan {
    /// 至少有一个脚本、且没有一个坏的。
    pub fn ok(&self) -> bool {
        !self.names.is_empty() && self.broken.is_empty()
    }

    /// 自检那一行后面跟的补充说明（没问题时是空串，不占地方）。
    pub fn detail(&self) -> String {
        let mut parts = vec![];
        if !self.broken.is_empty() {
            parts.push(format!("{} 个有问题", self.broken.len()));
        }
        if !self.ignored.is_empty() {
            parts.push(format!("{} 个非 .json 跳过", self.ignored.len()));
        }
        if parts.is_empty() {
            if self.names.is_empty() {
                // 目录空着：部署时没拷 playbooks/ 的典型样子
                "（目录里没有 .json 脚本）".to_string()
            } else {
                String::new()
            }
        } else {
            format!("，{}", parts.join("、"))
        }
    }
}

/// 按名字找到脚本文件。找不到返回 `None`。
///
/// 为什么不直接 `dir.join(format!("{name}.json"))`：
/// 1. 名字来自任务，拼路径就等于允许 `../` 跳出脚本目录（虽然只有人写脚本时才发得出来，但没理由留这个口子）；
/// 2. 大小写：Windows 上 `Upper.JSON` 拼 `Upper.json` 能读到，Linux 上读不到——
///    自检把它算成「通过」、真正跑的时候却找不到，是最难查的一种。
/// 这里直接列目录比对名字，两边看到的是同一批文件。
pub fn resolve(dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut hits: Vec<std::path::PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .and_then(cor3_common::playbook_stem)
                .map(|stem| stem == name)
                .unwrap_or(false)
        })
        .collect();
    hits.sort();
    hits.into_iter().next()
}

/// 扫一遍目录，逐个按动作表校验。纯本地文件操作。
pub fn scan(dir: &Path, policy: &GuardPolicy) -> Scan {
    let mut out = Scan::default();
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            out.broken
                .push((dir.display().to_string(), format!("读不到脚本目录：{e}")));
            return out;
        }
    };

    let mut files: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();

    for p in files {
        let file = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default();
        if ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml") {
            // 节点与服务器都只认 `<名字>.json`（见 `cor3_common::playbook_stem`），
            // 放个 YAML 进来谁都不会用到——只提示一声，不算自检失败。
            out.ignored.push(file);
            continue;
        }
        let Some(name) = cor3_common::playbook_stem(&file) else {
            continue;
        };
        let name = name.to_string();
        match std::fs::read_to_string(&p) {
            Ok(raw) => match cor3_common::validate_playbook(&raw, policy) {
                Ok(_) => out.names.push(name),
                Err(e) => out.broken.push((file, e)),
            },
            Err(e) => out.broken.push((file, format!("读不了：{e}"))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cor3-playbooks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_counts_good_and_flags_broken() {
        let dir = tmp("mixed");
        std::fs::write(
            dir.join("good.json"),
            r#"[{"do":"observe_status"},{"do":"wait","ms":1000}]"#,
        )
        .unwrap();
        std::fs::write(dir.join("bad.json"), r#"[{"do":"terminal_cmd","cmd":"restore"}]"#).unwrap();
        std::fs::write(dir.join("empty.json"), "[]").unwrap();
        std::fs::write(dir.join("notes.md"), "说明").unwrap();
        std::fs::write(dir.join("legacy.yaml"), "- do: observe_status\n").unwrap();
        std::fs::write(dir.join("Upper.JSON"), r#"[{"do":"observe_status"}]"#).unwrap();

        let s = scan(&dir, &GuardPolicy::default());
        assert_eq!(s.names, vec!["Upper".to_string(), "good".to_string()]);
        // 自检说「通过」的每个名字，执行器都得真找得到文件
        for n in &s.names {
            assert!(resolve(&dir, n).is_some(), "自检通过但找不到 {n}");
        }
        assert_eq!(s.broken.len(), 2, "{:?}", s.broken);
        assert!(s.broken.iter().any(|(f, why)| f == "bad.json" && why.contains("禁止")));
        assert!(s.broken.iter().any(|(f, _)| f == "empty.json"));
        assert_eq!(s.ignored, vec!["legacy.yaml".to_string()]);
        assert!(!s.ok(), "有坏脚本时整体不能算通过");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scan_of_missing_dir_is_a_failure_not_a_panic() {
        let dir = std::env::temp_dir().join("cor3-playbooks-does-not-exist");
        let _ = std::fs::remove_dir_all(&dir);
        let s = scan(&dir, &GuardPolicy::default());
        assert!(s.names.is_empty());
        assert_eq!(s.broken.len(), 1);
        assert!(s.broken[0].1.contains("读不到脚本目录"));
        assert!(!s.ok());
    }

    /// 仓库里的脚本必须一个不差地通过——这条一旦红了，说明脚本或动作表被改坏了。
    #[test]
    fn repo_playbooks_all_pass() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../playbooks");
        let s = scan(&dir, &GuardPolicy::default());
        assert!(s.broken.is_empty(), "有脚本没通过：{:?}", s.broken);
        assert!(s.names.len() >= 5, "脚本数不对：{:?}", s.names);
        assert!(s.ignored.is_empty(), "多了节点读不了的文件：{:?}", s.ignored);
    }

    /// 名字解析：大小写能对上、`../` 出不了目录、目录没了不 panic。
    #[test]
    fn resolve_stays_inside_the_dir() {
        let dir = tmp("resolve");
        std::fs::write(dir.join("Upper.JSON"), r#"[{"do":"observe_status"}]"#).unwrap();
        // 名叫 `x.json` 的目录不能被当成脚本
        std::fs::create_dir_all(dir.join("sub.json")).unwrap();
        std::fs::write(dir.join("sub.json").join("evil.json"), "[]").unwrap();

        let hit = resolve(&dir, "Upper").expect("扩展名大小写不同也该找到");
        assert_eq!(hit.file_name().unwrap(), "Upper.JSON");
        assert!(resolve(&dir, "../Upper").is_none(), "带路径的名字不该命中");
        assert!(resolve(&dir, "sub").is_none(), "目录不算脚本");
        assert!(resolve(&dir, "missing").is_none());
        assert!(resolve(&dir.join("nope"), "Upper").is_none(), "目录不存在返回 None");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
