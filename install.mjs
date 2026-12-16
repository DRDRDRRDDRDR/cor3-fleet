import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';

const args = process.argv.slice(2);
const mode = args.shift() ?? 'check';
if (!['check','apply','remove'].includes(mode) ||
    (args.length && !(args.length === 2 && args[0] === '--dir' && path.isAbsolute(args[1])))) {
  throw Error('Usage: node install.mjs check|apply|remove [--dir ABSOLUTE_CONFIG_DIRECTORY]');
}
const dir = args[1] ?? path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'opencode');
const file = path.join(dir, 'AGENTS.md');
const start = '<!-- opencode-swarm:begin -->';
const end = '<!-- opencode-swarm:end -->';
const read = p => new TextDecoder('utf-8', {fatal:true, ignoreBOM:true}).decode(fs.readFileSync(p));
const rules = read(new URL('./SWARM.md',import.meta.url)).replace(/^\uFEFF/,'').trim();
if (!rules || rules.includes(start) || rules.includes(end)) throw Error('Invalid SWARM.md');
function current() {
  const stat = fs.lstatSync(file,{throwIfNoEntry:false});
  if (stat && (!stat.isFile() || stat.nlink !== 1)) throw Error('Expected ordinary AGENTS.md');
  return stat ? read(file) : null;
}
const before = current();
if (mode === 'apply' && before === null && !args.length && fs.existsSync(path.join(os.homedir(),'.claude','CLAUDE.md'))) {
  throw Error('Global CLAUDE.md fallback detected. Review the fallback before creating AGENTS.md.');
}
const text = before ?? '';
const nl = text.includes('\r\n') ? '\r\n' : '\n';
const block = [start,rules.replace(/\r?\n/g,nl),end].join(nl);
const i = text.indexOf(start), j = text.indexOf(end);
const exists = i >= 0;
if (exists !== (j >= 0) || i !== text.lastIndexOf(start) || j !== text.lastIndexOf(end) ||
    (exists && (i >= j || !text.slice(0,i).endsWith(nl+nl) || !text.slice(j+end.length).startsWith(nl)))) {
  throw Error('Ambiguous or damaged markers. Review AGENTS.md manually.');
}
const updated = exists ? text.slice(0,i)+block+text.slice(j+end.length) : text+nl+nl+block+nl;
if (mode === 'check') {
  console.log(updated === text ? 'current' : exists ? 'update available' : 'not installed');
  process.exitCode = updated === text ? 0 : 1;
} else {
  const next = mode === 'apply' ? updated : exists ? text.slice(0,i-2*nl.length)+text.slice(j+end.length+nl.length) : text;
  if (next === text) console.log('unchanged');
  else {
    fs.mkdirSync(dir,{recursive:true,mode:0o700});
    const nonce = randomUUID();
    const tmp = `${file}.${nonce}.tmp`, backup = `${file}.${nonce}.bak`;
    const save = (p,body) => fs.writeFileSync(p,body,{flag:'wx',mode:0o600});
    if (before !== null) { save(backup,before); console.log(`backup=${backup}`); }
    save(tmp,next);
    try {
      if (current() !== before || read(tmp) !== next) throw Error('Concurrent change or write failure');
      fs.renameSync(tmp,file);
    } finally { fs.rmSync(tmp,{force:true}); }
    if (current() !== next) throw Error('Readback mismatch');
    console.log(`${mode} OK`);
  }
}
