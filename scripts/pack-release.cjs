// 打包发布资产。**必须从当前 HEAD 的 release 构建产物打包**，
// 否则会像 2026-12-07 那次一样：源码已加 ui_press_key，包里的二进制还是三小时前编的。
//
// 用法（在仓库根目录）：
//   node scripts/pack-release.cjs
//
// 它会做三件事，任何一步不过就退出非零：
//   1. 检查 release 二进制比最新的 .rs 源文件新（否则拒绝打包）
//   2. 把二进制与文档拷进 dist/release/cor3-fleet-<版本>/
//   3. 压成 zip 并打印 SHA256

const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { execFileSync } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const OUT = path.join(ROOT, 'dist', 'release');

function die(msg) {
  console.error('打包中止:', msg);
  process.exit(1);
}

// ---- 版本 ----
const cargo = fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8');
const vm = cargo.match(/^\s*version\s*=\s*"([^"]+)"/m);
if (!vm) die('Cargo.toml 里读不到 version');
const VERSION = vm[1];

// ---- 1) 二进制新鲜度检查 ----
// 这是这次事故的直接防线：源文件比二进制新，说明忘了重新 build --release。
const BINS = ['cor3-server.exe', 'cor3-node.exe'];
const binPaths = BINS.map(b => path.join(ROOT, 'target', 'release', b));
for (const p of binPaths) {
  if (!fs.existsSync(p)) die(`找不到 ${p}，先跑 cargo build --release`);
}
const oldestBin = Math.min(...binPaths.map(p => fs.statSync(p).mtimeMs));

// 扫所有 .rs 与 Cargo.toml 的修改时间
function newestSource(dir) {
  let newest = 0;
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) {
        if (['target', '.git', 'dist', 'data', '.workbuddy', 'node_modules', 'evidence'].includes(e.name)) continue;
        walk(p);
      } else if (e.name.endsWith('.rs') || e.name === 'Cargo.toml') {
        newest = Math.max(newest, fs.statSync(p).mtimeMs);
      }
    }
  };
  walk(dir);
  return newest;
}

const newestSrc = newestSource(ROOT);
if (newestSrc > oldestBin) {
  const fmt = (ms) => new Date(ms).toISOString().replace('T', ' ').slice(0, 19);
  die(
    `源码比二进制新：源码最新 ${fmt(newestSrc)}，二进制最旧 ${fmt(oldestBin)}\n` +
    `     包里会是旧代码。先跑：cargo build --release -p cor3-server -p cor3-node`
  );
}

// ---- 2) 组装 ----
const stage = path.join(OUT, `cor3-fleet-${VERSION}`);
fs.rmSync(stage, { recursive: true, force: true });
fs.mkdirSync(stage, { recursive: true });

for (const b of BINS) {
  fs.copyFileSync(path.join(ROOT, 'target', 'release', b), path.join(stage, b));
}

fs.writeFileSync(path.join(stage, 'node.example.json'), JSON.stringify({
  nodeId: 'node-a',
  server: 'http://127.0.0.1:8421',
  registerCode: 'CHANGE-ME-与服务器的 COR3_REGISTER_CODE 一致',
  tokenFile: './node-token.txt',
  bitbrowserUrl: 'http://127.0.0.1:54345',
  bitbrowserKeyFile: './bitbrowser.key',
  extensionDir: '',
  evidenceDir: './evidence',
  playbookDir: './playbooks',
  spoolDir: './spool',
  allowOpen: false,
  accounts: [{ alias: 'seq1', envId: 'CHANGE-ME-BitBrowser 环境 ID' }],
}, null, 2) + '\n', 'utf8');

for (const f of ['README.md', 'CHANGELOG.md']) {
  fs.copyFileSync(path.join(ROOT, f), path.join(stage, f));
}

const copyDir = (from, to) => {
  fs.mkdirSync(to, { recursive: true });
  for (const f of fs.readdirSync(from)) {
    const s = path.join(from, f);
    if (fs.statSync(s).isFile()) fs.copyFileSync(s, path.join(to, f));
  }
};
copyDir(path.join(ROOT, 'playbooks'), path.join(stage, 'playbooks'));
copyDir(path.join(ROOT, 'docs'), path.join(stage, 'docs'));
fs.mkdirSync(path.join(stage, 'gateway'), { recursive: true });
for (const f of ['config.yaml', '.env.example']) {
  fs.copyFileSync(path.join(ROOT, 'gateway', f), path.join(stage, 'gateway', f));
}

// ---- 3) 压缩 ----
// Node 没有内置 zip，Windows 上调用 PowerShell 的 Compress-Archive；
// 非 Windows 走 zip 命令。**压完立刻算摘要并写 SHA256SUMS**，
// 不让"手动补一步"成为可能漏掉的环节。
// crypto 与 execFileSync 在文件顶部已经 require 过，这里不重复声明。
const zipName = `cor3-fleet-${VERSION}-win-x64.zip`;
const zipPath = path.join(OUT, zipName);
fs.rmSync(zipPath, { force: true });

if (process.platform === 'win32') {
  execFileSync('powershell', ['-NoProfile', '-Command',
    `Compress-Archive -Path '${stage}' -DestinationPath '${zipPath}' -Force`], { stdio: 'pipe' });
} else {
  execFileSync('zip', ['-qr', zipPath, path.basename(stage)], { cwd: OUT, stdio: 'pipe' });
}

const buf = fs.readFileSync(zipPath);
const sha = crypto.createHash('sha256').update(buf).digest('hex');
console.log(`\n已打包: ${zipPath}`);
console.log(`  大小: ${(buf.length / 1024 / 1024).toFixed(2)}MB`);
console.log(`  SHA256: ${sha}`);

// SHA256SUMS 用 sha256sum 的通用格式：`<小写 hex>  <文件名>`
// （两个空格是 GNU coreutils 的约定，`sha256sum -c` 认这个格式，
//   PowerShell 的 Get-FileHash 不认文件、只认单个路径，所以文档里两种写法都给。）
const sumsPath = path.join(OUT, 'SHA256SUMS.txt');
fs.writeFileSync(sumsPath, `${sha}  ${zipName}\n`, 'utf8');
console.log(`  摘要已写入: ${sumsPath}`);

console.log('\n下一步（必须跑，不过不能发）：');
console.log(`  node scripts/verify-release.cjs ${zipPath}`);
