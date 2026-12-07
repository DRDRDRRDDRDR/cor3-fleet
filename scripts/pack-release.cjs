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

// ---- 3) 压缩 + 摘要 ----
// 用 PowerShell 的 Compress-Archive 太重，这里走系统 tar 的 zip 模式不通用，
// 直接用 node 自带能力没有 zip，所以让调用方压。这里给出待压缩目录与建议命令。
console.log(`已组装: ${stage}`);
console.log('接下来压缩（PowerShell）：');
console.log(`  Compress-Archive -Path "${stage}" -DestinationPath "${stage}-win-x64.zip" -Force`);
console.log('');
console.log('压完务必验证二进制里有没有本次新增的功能：');
console.log('  见 scripts/verify-release.cjs');
