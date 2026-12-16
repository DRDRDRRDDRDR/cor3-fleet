'use strict';
const assert = require('assert/strict');
const {spawnSync} = require('child_process');
const fs = require('fs');
const path = require('path');
const os = require('os');
const {plan,audit,digest} = require('./handoff.cjs');
const now = Date.now();
const stamp = ms => new Date(now + ms).toISOString();
const header = {schema:4, project:'demo', revision:7, asOf:stamp(-60000), expiresAt:stamp(3600000)};
const task = (id, extra={}) => ({id,title:'Example '+id,scopes:[id],...extra});
const project = {...header,tasks:[task('assigned',{owner:'A'}),task('fix',{owner:'B',failed:true}),
  task('review',{delivered:true}),task('stop',{stopped:true,running:true}),task('done',{accepted:true}),
  task('collision',{scopes:['./STOP\\sub']}),task('manual'),task('duplicate'),task('worker',{running:true}),
  task('blocked',{blocker:'fixture'}),task('repair',{failed:true,repairOwner:'C'}),task('stop2')]};
const old = {title:'prior',status:'unclaimed'};
const card = (id, extra={}) => ({key:'demo/'+id,task_id:'card-'+id,revision:6,updated_at:stamp(-2000),...old,baseHash:digest(old),...extra});
const remote = {...header,complete:true,lastRevision:6,cards:[card('review',{description:'human markdown'}),
  card('manual',{title:'edited'}),card('duplicate'),card('duplicate',{task_id:'other'}),card('assigned',{title:'Example assigned',status:'assigned'})]};
const report = plan(project,remote,now);
const row = id => report.todo.find(t=>t.key==='demo/'+id);
const op = id => report.board.find(t=>t.key==='demo/'+id);
console.log('START',stamp(0),process.version);
assert.equal(report.focus,'demo/review');
assert.equal(report.todo.filter(t=>t.status==='in_progress').length,1);
assert.equal(row('assigned').state,'assigned');
assert.equal(report.current.running,1);
assert.equal(row('fix').state,'repair_unclaimed');
assert.equal(row('repair').state,'repair_assigned');
assert.equal(row('done').status,'completed');
assert.equal(row('blocked').state,'blocked');
assert.equal(row('stop').status,'cancelled');
assert.equal(op('stop').reason,'stopped');
assert.deepEqual(row('collision').conflicts,['demo/stop']);
assert.equal(op('collision').reason,'write-conflict');
assert.equal(op('stop2').action,'create');
assert.equal(plan({...header,tasks:[task('end',{accepted:true})]}).focus,null);
console.log('PASS single focus, failure ownership, review, stopped, scope boundaries');
assert.equal(op('assigned').action,'skip');
assert.equal(op('manual').action,'hold');
assert.equal(op('duplicate').reason,'duplicate-key');
const update = op('review');
assert.equal(update.action,'update');
assert.equal(update.task_id,'card-review');
assert.equal(update.expected_updated_at,remote.cards[0].updated_at);
assert.deepEqual(Object.keys(update.fields),['title','status']);
assert.ok(!JSON.stringify(report).includes('human markdown'));
const applied = {...remote.cards[0],...update.fields,revision:update.revision,baseHash:update.baseHash};
assert.equal(applied.description,'human markdown');
assert.equal(plan(project,{...remote,cards:[applied]}).board[2].action,'skip');
for (const bad of [undefined,{...remote,complete:false},{...remote,expiresAt:stamp(-1)},{...remote,project:'else'}]) {
  assert.ok(plan(project,bad).board.every(x=>x.action==='hold'));
}
assert.equal(plan(project,{...remote,lastRevision:8}).reason,'older-revision');
assert.equal(plan({...project,expiresAt:stamp(-1)}).current.unknown,12);
assert.throws(()=>plan({...header,tasks:[task('a'),task('a')]}));
assert.throws(()=>plan({...header,tasks:[task('x',{scopes:['../x']})]}));
console.log('PASS merge guard, replay, stale and incomplete snapshots, invalid inputs');
const legacy = {tasks:[{id:'private-id',owner:'private-name',delivered:true}]};
assert.equal(audit(legacy).current.unknown,1);
const dir = fs.mkdtempSync(path.join(process.env.HANDOFF_TEST_ROOT || os.tmpdir(),'handoff-'));
try {
  for (const [name,value] of Object.entries({project,remote,legacy})) fs.writeFileSync(path.join(dir,name+'.json'),JSON.stringify(value));
  const run = (...args) => spawnSync(process.execPath,[path.join(__dirname,'handoff.cjs'),...args],{cwd:dir,encoding:'utf8'});
  const p = run('plan','project.json','remote.json');
  assert.equal(p.status,0);
  assert.deepEqual(JSON.parse(p.stdout),report);
  const a = run('audit','legacy.json');
  assert.equal(a.status,2);
  assert.ok(!a.stdout.includes('private'));
  assert.equal(JSON.parse(a.stdout).current.unknown,1);
  assert.equal(run('audit','absent.json').status,1);
  console.log('PASS CLI plan=0 audit-stale=2 invalid=1 anonymous output');
} finally { fs.rmSync(dir,{recursive:true,force:true}); }
console.log('END',new Date().toISOString(),'PASS tasks='+report.todo.length);
