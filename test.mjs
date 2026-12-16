import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
const root=fs.mkdtempSync(path.join(os.tmpdir(),'swarm-test-'));
try {
  const exe=path.join(root,'install.mjs'), rules=path.join(root,'SWARM.md');
  fs.copyFileSync(new URL('./install.mjs',import.meta.url),exe);
  for(const [k,original] of ['','无换行','\uFEFF# 自用\r\n原文\r\n','keep\n'].entries()) {
    const dir=path.join(root,`case ${k}`), f=path.join(dir,'AGENTS.md');
    fs.mkdirSync(dir);
    if(original) fs.writeFileSync(f,original);
    const run=(mode,code=0)=>{
      const r=spawnSync(process.execPath,[exe,mode,'--dir',dir],{encoding:'utf8'});
      assert.equal(r.status,code,r.stderr);
    };
    const read=()=>fs.readFileSync(f,'utf8');
    fs.writeFileSync(rules,'first'); run('check',1); run('apply'); run('check');
    const installed=read(); assert.ok(installed.startsWith(original));
    run('apply'); assert.equal(read(),installed);
    assert.equal(fs.readdirSync(dir).filter(s=>s.endsWith('.bak')).length,original?1:0);
    fs.writeFileSync(rules,'second'); run('apply'); assert.equal(read(),installed.replace('first','second'));
    run('remove'); assert.equal(read(),original);
    fs.writeFileSync(f,installed+installed); run('apply',1); assert.equal(read(),installed+installed);
  }
  console.log(new Date().toISOString(),'PASS cases=4 check install repeat upgrade remove malformed');
} finally {fs.rmSync(root,{recursive:true,force:true});}
