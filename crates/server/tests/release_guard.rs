//! 发布 workflow 的守卫。
//!
//! 为什么要有这个：2026-12-07 出过**两次**「Release 里的二进制比源码旧」
//! ——第一次落后三小时，第二次落后六个功能提交。两次都是事后核对才发现的。
//! 于是把发布搬进 CI（`.github/workflows/release.yml`），推 tag 就自动构建、打包、校验、发布。
//!
//! 但 workflow 本身是 YAML，编译器看都不看它。这里钉住几条一旦写错就会静默失效的约束：
//!
//! 1. **发布前必须跑 `verify-release.cjs`**。只跑 `cargo build --release` 只能说明编译过了，
//!    不能说明这个 exe 就是当前源码编出来的——那两次事故里编译都是「成功」的。
//! 2. **tag 必须与 `Cargo.toml` 的版本一致**。对不上会推出「标签是新的、内容还是旧的」，
//!    或者让用户下到一个自报版本号与文件名不符的包。
//! 3. **必须在 Windows runner 上构建**。发布物是 Windows x64 exe，
//!    Linux 交叉编译出来的没在这台机器之外验证过。
//! 4. **`SHA256SUMS.txt` 必须一起发布**。只发 zip 的话下载者没法校验。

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

/// 发布 workflow 必须存在，且在 tag 推送时触发。
#[test]
fn release_workflow_triggers_on_tags() {
    let wf = read(".github/workflows/release.yml");
    assert!(
        wf.contains("tags:"),
        "发布 workflow 没有 tag 触发条件，就失去了「推 tag 即发布」的意义"
    );
    assert!(
        wf.contains("'v*'"),
        "tag 匹配模式要写清楚（本项目用 v* 前缀），否则 v0.2.0 不会触发"
    );
}

/// 发布前必须跑 verify-release.cjs。
///
/// 这是两次事故换来的规矩：`cargo build --release` 成功 ≠ 二进制含当前源码。
/// 那两次都是「构建成功、包是旧的」，只有到二进制里找特征串才能发现。
///
/// **注意：必须找「真的在执行」的那一行，不能只 `contains` 名字。**
/// 第一版就踩了这个坑：workflow 的注释里也写着 `verify-release.cjs`，
/// 于是把执行那行删掉后测试照样绿——注释骗过了 `contains`。
/// 这里改成找 `node scripts/verify-release.cjs`（带 `node` 前缀，只在命令行出现）。
#[test]
fn release_workflow_verifies_binaries_before_publishing() {
    let wf = read(".github/workflows/release.yml");

    // 只匹配「实际执行」的写法：`node scripts/verify-release.cjs ...`
    // 注释里的 `verify-release.cjs` 不带 `node ` 前缀，不会误命中。
    let verify_at = wf.find("node scripts/verify-release.cjs").expect(
        "发布 workflow 没有真的执行 scripts/verify-release.cjs——\
             只 build 不能证明二进制就是当前源码（两次事故都是这么来的）",
    );
    let publish_at = wf
        .find("gh release create")
        .expect("workflow 里没有发布步骤");
    assert!(
        verify_at < publish_at,
        "verify 必须在 gh release create 之前——顺序反了等于先发布再验，验出问题也晚了"
    );

    // 反向确认：那行不能是被 `echo` 包起来的假执行
    let line = wf[verify_at..].lines().next().unwrap_or("");
    assert!(
        !line.trim_start().starts_with("echo"),
        "verify 那行前面加了 echo，等于只打印不执行：{line}"
    );
}

/// tag 与 Cargo.toml 版本必须对得上。
#[test]
fn release_workflow_checks_version_match() {
    let wf = read(".github/workflows/release.yml");
    assert!(
        wf.contains("Cargo.toml"),
        "发布 workflow 要读 Cargo.toml 的版本，与 tag 比对"
    );
    assert!(
        wf.contains("Cargo.toml 是"),
        "版本不一致时要报出两边各是什么，否则排查只能猜"
    );
    // 必须真的退出非零，不能只打个警告
    assert!(
        wf.contains("exit 1"),
        "版本不一致必须让 workflow 失败，不能只是 ::warning"
    );
}

/// 必须在 Windows 上构建，且带上 contents: write。
#[test]
fn release_workflow_builds_on_windows_with_write_permission() {
    let wf = read(".github/workflows/release.yml");
    assert!(
        wf.contains("windows-latest"),
        "发布物是 Windows x64 exe，必须在 windows runner 上构建"
    );
    assert!(
        wf.contains("contents: write"),
        "发布 Release 与上传资产需要 contents: write，否则 gh release create 会 403"
    );
}

/// 必须连 SHA256SUMS.txt 一起发布。
///
/// 只发 zip 的话，下载者拿到的文件无法自证完整——`docs/VERIFY-DOWNLOAD.md`
/// 里教的那套 PowerShell 就没有可比对的基准。
#[test]
fn release_workflow_publishes_checksums_too() {
    let wf = read(".github/workflows/release.yml");
    let create_at = wf.find("gh release create").expect("没有发布步骤");
    let tail = &wf[create_at..];
    assert!(
        tail.contains("SHA256SUMS.txt"),
        "gh release create 必须带上 SHA256SUMS.txt，否则下载者没有校验基准"
    );
}

/// 失败时也要把产物传回来，方便查。
#[test]
fn release_workflow_uploads_artifacts_even_on_failure() {
    let wf = read(".github/workflows/release.yml");
    assert!(
        wf.contains("if: always()"),
        "上传产物那一步要 if: always()，否则失败时拿不到 zip 去查"
    );
    assert!(
        wf.contains("upload-artifact"),
        "要把 zip 与 SHA256SUMS 作为 artifact 传回来"
    );
}

/// `verify-release.cjs` 必须能抓出「源码里有、二进制里没有」的特征。
///
/// 这条守的是**工具自身的覆盖范围**：2026-12-07 发现它只从动作枚举与
/// `OBSERVE_FIELDS` 抓特征，抓不到环境变量名、服务器路由、manifest.json ——
/// 于是那几轮加的东西二进制里一个都没有，脚本照样报「18 个特征全在、与源码一致」。
/// **校验通过不等于真的验了想验的东西。**
#[test]
fn verify_script_covers_more_than_action_names() {
    let src = read("scripts/verify-release.cjs");
    for (needle, why) in [
        ("ENV_OVERRIDES", "节点支持的环境变量覆盖要能被验到"),
        ("api.rs", "服务器路由要能被验到（否则新端点漏了也发现不了）"),
        ("manifest.json", "扩展目录检查要能被验到"),
        (
            "cor3-server.exe",
            "服务器路由要查 server 二进制，不能只查 node",
        ),
    ] {
        assert!(
            src.contains(needle),
            "verify-release.cjs 抓不到 {why}（缺 {needle}）——\
             它报「与源码一致」时，那部分其实没验"
        );
    }
}
