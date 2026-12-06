//! 网关配置守卫：同名两条上游 = 换上游不换模型。
//!
//! `gateway/config.yaml` 里把同一个 `model_name` 登记两次，LiteLLM 的 router 就把它当成
//! 同一个模型的两个 deployment：一条挂了换另一条，模型名、白名单、预算口径都不变。
//! 这几条不变量只在文档里写是不够的，容易在下次改配置时悄悄破掉，所以用测试钉住：
//!
//! 1. 同一个 `model_name` 恰好两条 deployment，`api_base` / `api_key` 指向不同上游，
//!    且都写成 `os.environ/...` 引用（仓库里不许出现字面地址与密钥）；
//! 2. 两条的上限写得一样——同一个模型不该有两套上下文上限；
//! 3. 不许给备用上游起 `-backup` 之类的新名字，那会变成第二个模型，绕过白名单与预算口径；
//! 4. router 的失败切换参数在位（重试、失败计数、冷却），否则「两条上游」只是热闹，不会真切；
//! 5. 全仓文本文件里不许有字面密钥（`sk-` 长串、GitHub 令牌）；
//! 6. README 与 `docs/GATEWAY.md` 都把这件事写清楚了，别只在 YAML 注释里留两行。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/server 应该有两级父目录")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()))
}

/// 一条 `- model_name:` 开头的 deployment。
#[derive(Debug, Default)]
struct Deployment {
    model_name: String,
    api_base: Option<String>,
    api_key: Option<String>,
    max_input_tokens: Option<String>,
    max_output_tokens: Option<String>,
}

/// 按行读 YAML：不引 serde_yaml 只为读四个字段，代价比多一个依赖小。
fn parse_deployments(yaml: &str) -> Vec<Deployment> {
    let mut out: Vec<Deployment> = Vec::new();
    let mut cur: Option<Deployment> = None;
    for raw in yaml.lines() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(rest) = t.strip_prefix("- model_name:") {
            if let Some(d) = cur.take() {
                out.push(d);
            }
            cur = Some(Deployment {
                model_name: rest.trim().to_string(),
                ..Default::default()
            });
            continue;
        }
        let Some(d) = cur.as_mut() else { continue };
        if let Some(v) = t.strip_prefix("api_base:") {
            d.api_base = Some(v.trim().to_string());
        } else if let Some(v) = t.strip_prefix("api_key:") {
            d.api_key = Some(v.trim().to_string());
        } else if let Some(v) = t.strip_prefix("max_input_tokens:") {
            d.max_input_tokens = Some(v.trim().to_string());
        } else if let Some(v) = t.strip_prefix("max_output_tokens:") {
            d.max_output_tokens = Some(v.trim().to_string());
        }
    }
    if let Some(d) = cur {
        out.push(d);
    }
    out
}

fn config_yaml() -> String {
    read("gateway/config.yaml")
}

/// 取某个顶层小节（到下一个顶层键或文件尾）。
fn section<'a>(yaml: &'a str, name: &str) -> &'a str {
    let head = format!("{name}:");
    let mut offset = 0usize;
    let mut begin: Option<usize> = None;

    for line in yaml.split_inclusive('\n') {
        let t = line.trim_end();
        match begin {
            None => {
                if t.starts_with(&head) {
                    begin = Some(offset);
                }
            }
            // 顶格的非空、非注释行 = 下一个小节开始了
            Some(_) if !t.trim().is_empty() && !t.starts_with(' ') && !t.starts_with('#') => {
                return &yaml[begin.unwrap()..offset];
            }
            Some(_) => {}
        }
        offset += line.len();
    }

    match begin {
        Some(b) => &yaml[b..],
        None => panic!("config.yaml 里找不到顶层小节 `{head}`"),
    }
}

fn int_in(text: &str, key: &str) -> Option<i64> {
    let prefix = format!("{key}:");
    text.lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix(&prefix))
        .and_then(|v| v.trim().parse().ok())
}

#[test]
fn fallback_is_same_model_on_two_upstreams() {
    let deployments = parse_deployments(&config_yaml());
    let primary: Vec<&Deployment> = deployments
        .iter()
        .filter(|d| d.model_name == "deepseek-v4-1-flash")
        .collect();

    assert_eq!(
        primary.len(),
        2,
        "deepseek-v4-1-flash 应该正好两条 deployment（主 + 备），现在是 {} 条：{:?}",
        primary.len(),
        deployments
            .iter()
            .map(|d| &d.model_name)
            .collect::<Vec<_>>()
    );

    let base_a = primary[0].api_base.as_deref().unwrap_or_default();
    let base_b = primary[1].api_base.as_deref().unwrap_or_default();
    assert_ne!(
        base_a, base_b,
        "两条上游的 api_base 一模一样，这不叫 fallback，只是把同一个上游登记了两次"
    );
    let key_a = primary[0].api_key.as_deref().unwrap_or_default();
    let key_b = primary[1].api_key.as_deref().unwrap_or_default();
    assert_ne!(key_a, key_b, "两条上游的 api_key 不该相同");

    for (label, value) in [
        ("api_base(主)", base_a),
        ("api_base(备)", base_b),
        ("api_key(主)", key_a),
        ("api_key(备)", key_b),
    ] {
        assert!(
            value.starts_with("os.environ/"),
            "{label} 必须写成 os.environ/... 引用，不能把地址或密钥写进仓库：{value}"
        );
    }
    assert!(
        base_b.contains("FALLBACK"),
        "备用上游的 api_base 应指向 *_FALLBACK 变量，实际是 {base_b}"
    );
}

#[test]
fn both_upstreams_share_the_same_limits() {
    let deployments = parse_deployments(&config_yaml());
    let primary: Vec<&Deployment> = deployments
        .iter()
        .filter(|d| d.model_name == "deepseek-v4-1-flash")
        .collect();
    assert_eq!(primary.len(), 2, "先有两条上游才谈得上比对上限");

    assert_eq!(
        primary[0].max_input_tokens, primary[1].max_input_tokens,
        "两条上游的 max_input_tokens 必须一致，否则同一个模型两套上限，切过去就报错"
    );
    assert_eq!(
        primary[0].max_output_tokens, primary[1].max_output_tokens,
        "两条上游的 max_output_tokens 必须一致"
    );
    assert!(
        primary[0].max_input_tokens.is_some() && primary[0].max_output_tokens.is_some(),
        "两条上游都应写明 model_info 里的上下文与输出上限"
    );
}

#[test]
fn router_settings_actually_fail_over() {
    let yaml = config_yaml();
    let router = section(&yaml, "router_settings");

    let retries = int_in(router, "num_retries").expect("router_settings 缺 num_retries");
    assert!(
        retries >= 1,
        "num_retries 为 0 时第一次失败就直接把任务判死，不会换上游：{retries}"
    );

    let fails = int_in(router, "allowed_fails").expect("router_settings 缺 allowed_fails");
    assert!(
        fails >= 1,
        "allowed_fails 必须 >= 1，否则坏掉的上游不会进冷却：{fails}"
    );

    let cooldown = int_in(router, "cooldown_time").expect("router_settings 缺 cooldown_time");
    assert!(
        cooldown >= 1,
        "cooldown_time 必须是正数秒，否则冷却不生效：{cooldown}"
    );

    assert!(
        router.contains("routing_strategy:"),
        "router_settings 应写明 routing_strategy（同名两条上游靠它分流）"
    );
}

#[test]
fn fallback_must_not_be_a_second_model_name() {
    let deployments = parse_deployments(&config_yaml());
    for d in &deployments {
        let name = d.model_name.to_lowercase();
        assert!(
            !name.contains("fallback") && !name.contains("backup") && !name.ends_with("-bak"),
            "`{}` 看着像给备用上游另起了名字：那就是第二个模型，白名单、上下文上限、\
             预算口径都得分两套，服务器还得改 COR3_MODEL。同名两条 deployment 才是 fallback。",
            d.model_name
        );
    }

    let names: Vec<&str> = deployments.iter().map(|d| d.model_name.as_str()).collect();
    assert!(
        names.contains(&"deepseek-v4-1-flash"),
        "白名单里必须有服务器默认使用的 deepseek-v4-1-flash，现有：{names:?}"
    );
}

#[test]
fn docs_explain_that_the_model_does_not_change() {
    let readme = read("README.md");
    let gateway_doc = read("docs/GATEWAY.md");

    for (label, text) in [("README.md", &readme), ("docs/GATEWAY.md", &gateway_doc)] {
        assert!(
            text.contains("COR3_UPSTREAM_BASE_FALLBACK"),
            "{label} 应写出备用上游的环境变量名，否则新人不知道备上游配在哪"
        );
        assert!(
            text.contains("model_name"),
            "{label} 应说明「同名两条上游」靠 model_name 相同来成立"
        );
        assert!(
            text.contains("预算"),
            "{label} 应说明切上游时预算口径不变（否则会被误认为多配一条能绕开限制）"
        );
    }

    assert!(
        gateway_doc.contains("cooldown"),
        "docs/GATEWAY.md 应提到冷却，否则「主上游挂掉」的验证只看重试会误判"
    );
    assert!(
        gateway_doc.contains("127.0.0.1:9"),
        "docs/GATEWAY.md 应给出可照做的演练（把主上游指到死端口）"
    );
}

/// 构建产物、运行数据、依赖缓存都不属于“源码”，跳过。
fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        "target" | ".git" | "dist" | "data" | ".workbuddy" | "evidence" | "node_modules"
    )
}

fn is_text_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("rs")
            | Some("toml")
            | Some("md")
            | Some("json")
            | Some("yaml")
            | Some("yml")
            | Some("ps1")
            | Some("sh")
            | Some("cmd")
            | Some("txt")
            | Some("key")
    ) || matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some("Cargo.lock") | Some(".gitignore") | Some(".gitattributes")
    )
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if skip_dir(name) {
                    continue;
                }
            }
            walk(&path, out);
        } else if ft.is_file() && is_text_file(&path) {
            out.push(path);
        }
    }
}

/// 字面密钥的样子：`sk-` 或 GitHub 令牌前缀后面跟着一长串字母数字。
///
/// 前缀在这里拼出来而不是写死，否则这个测试文件自己就会被自己抓到。
fn token_hits(text: &str) -> Vec<String> {
    let sk_prefix = format!("{}k-", 's');
    let gh_prefixes = [format!("{}hp_", 'g'), format!("{}ithub_pat_", 'g')];
    let mut hits = Vec::new();

    for (idx, line) in text.lines().enumerate() {
        if let Some(pos) = line.find(&sk_prefix) {
            let tail: String = line[pos + sk_prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            // 占位符形如 sk-... 或 sk-cor3-local，长度远小于真令牌
            if tail.len() >= 24 {
                hits.push(format!(
                    "第 {} 行有一个 {} 开头的长串（{} 位）",
                    idx + 1,
                    sk_prefix,
                    tail.len()
                ));
            }
        }
        for p in &gh_prefixes {
            if let Some(pos) = line.find(p.as_str()) {
                let tail = line[pos + p.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .count();
                if tail >= 20 {
                    hits.push(format!(
                        "第 {} 行有一个 {} 开头的令牌（{} 位）",
                        idx + 1,
                        p,
                        tail
                    ));
                }
            }
        }
    }
    hits
}

#[test]
fn no_literal_secrets_in_repo() {
    let root = repo_root();
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(
        files.len() > 20,
        "只扫到 {} 个文本文件，路径可能算错了",
        files.len()
    );

    let mut found: Vec<String> = Vec::new();
    for path in &files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        // .env 里本来就放真密钥，它被 .gitignore 忽略、不进仓库，不扫
        if name.starts_with(".env") {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .display()
            .to_string();
        for hit in token_hits(&text) {
            found.push(format!("{rel} {hit}"));
        }
    }

    assert!(
        found.is_empty(),
        "仓库里疑似写死了密钥/令牌，必须删掉并从网关 .env 读取：\n{}",
        found.join("\n")
    );
}

#[test]
fn secret_scanner_catches_a_real_looking_key() {
    // 守卫本身也要有守卫：拼一个假令牌，确认扫描器不是永远返回空
    let fake = format!("{}{}", "sk-", "a".repeat(32));
    let text = format!("api_key: {fake}\n");
    assert_eq!(token_hits(&text).len(), 1, "扫描器应认出 32 位的 sk- 长串");

    let placeholder = "api_key: sk-...  # 从 .env 读\n";
    assert!(
        token_hits(placeholder).is_empty(),
        "占位符不该被误报：{placeholder}"
    );
}
