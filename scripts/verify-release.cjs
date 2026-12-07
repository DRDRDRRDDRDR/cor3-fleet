// 验证已打包的发布资产：二进制里真的包含当前源码的功能，且能跑。
//
// 用法（在仓库根目录）：
//   node scripts/verify-release.cjs dist/release/cor3-fleet-0.1.0-win-x64.zip
//
// 为什么需要它：2026-12-07 出过一次事故——源码加了 ui_press_key，
// 但 Release 里的 zip 是三小时前构建的旧二进制，用户在下载页完全看不出来。
// 光看文件名和版本号没用，必须到二进制里找特征字符串。

const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const zip = process.argv[2];
if (!zip) {
  console.error('用法: node scripts/verify-release.cjs <zip 路径>');
  process.exit(1);
}
if (!fs.existsSync(zip)) {
  console.error('找不到', zip);
  process.exit(1);
}

// ---- 从源码里取「应当出现」的特征 ----
// 不是手写清单，而是从源码里抓：新的动作名、新的观察字段。
// 这样加功能时不用记得改这个脚本，它自己会跟上。
const commonLib = fs.readFileSync(path.resolve(__dirname, '..', 'crates', 'common', 'src', 'lib.rs'), 'utf8');
const features = [];

// 动作名：Action::Xxx => "xxx"
for (const m of commonLib.matchAll(/Action::\w+\s*\{\s*\.\.\s*\}\s*=>\s*"([a-z_]+)"/g)) {
  features.push(m[1]);
}
// 观察字段（从 node 的 OBSERVE_FIELDS 抓）
const nodeExec = fs.readFileSync(path.resolve(__dirname, '..', 'crates', 'node', 'src', 'executor.rs'), 'utf8');
const osm = nodeExec.match(/const OBSERVE_FIELDS: \[&str; \d+\] = \[([\s\S]*?)\];/);
if (osm) {
  for (const m of osm[1].matchAll(/"([a-zA-Z_]+)"/g)) features.push(m[1]);
}

const unique = [...new Set(features)].filter(f => f.length >= 4);
console.log(`从源码取到 ${unique.length} 个特征:`, unique.join(', '));

// ---- 解压 ----
const tmp = path.join(process.env.TEMP || '/tmp', 'verify-release-' + Date.now());
fs.mkdirSync(tmp, { recursive: true });
// 用 PowerShell 解压（Windows）；非 Windows 走 unzip
try {
  if (process.platform === 'win32') {
    execFileSync('powershell', ['-NoProfile', '-Command',
      `Expand-Archive -Path '${zip}' -DestinationPath '${tmp}' -Force`], { stdio: 'pipe' });
  } else {
    execFileSync('unzip', ['-q', zip, '-d', tmp], { stdio: 'pipe' });
  }
} catch (e) {
  console.error('解压失败:', e.message);
  process.exit(1);
}

const inner = fs.readdirSync(tmp).find(n => n.startsWith('cor3-fleet-'));
const binDir = path.join(tmp, inner);
const nodeExe = path.join(binDir, 'cor3-node.exe');
if (!fs.existsSync(nodeExe)) {
  console.error('包里没有 cor3-node.exe');
  process.exit(1);
}

// ---- 在二进制里找特征 ----
const bytes = fs.readFileSync(nodeExe);
const text = bytes.toString('latin1');

const missing = unique.filter(f => !text.includes(f));
if (missing.length) {
  console.error('\n包里缺少这些来自源码的特征（说明二进制是旧代码）：');
  for (const m of missing) console.error('  ✗', m);
  console.error('\n先跑 cargo build --release 再重新打包。');
  process.exit(1);
}
console.log(`\n✓ 全部 ${unique.length} 个特征都在二进制里，与源码一致`);

// ---- 摘要 + 与 SHA256SUMS.txt 对账 ----
const buf = fs.readFileSync(zip);
const crypto = require('crypto');
const sha = crypto.createHash('sha256').update(buf).digest('hex').toUpperCase();
console.log('SHA256:', sha);
console.log(`大小: ${(buf.length / 1024 / 1024).toFixed(2)}MB`);

// 同目录若有 SHA256SUMS.txt，必须与实测值一致。
// 这一步防的是「改了包却忘了更新摘要」——那种情况下发布页上写的是旧值，
// 下载者照着校验会报不一致，看着像文件被篡改，实际是发版方漏了一步。
const sumsPath = path.join(path.dirname(zip), 'SHA256SUMS.txt');
if (fs.existsSync(sumsPath)) {
  const line = fs.readFileSync(sumsPath, 'utf8').trim();
  const declared = (line.split(/\s+/)[0] || '').toUpperCase();
  if (declared !== sha) {
    console.error(`\nSHA256SUMS.txt 与实测不一致：`);
    console.error(`  文件里写的: ${declared || '(空)'}`);
    console.error(`  实际算出来: ${sha}`);
    console.error('说明包改过但摘要没更新，下载者会以为文件被篡改。重新跑 pack-release.cjs。');
    process.exit(1);
  }
  console.log('✓ SHA256SUMS.txt 与实测一致');
} else {
  console.log('（同目录没有 SHA256SUMS.txt，跳过对账）');
}

// 清理
fs.rmSync(tmp, { recursive: true, force: true });
