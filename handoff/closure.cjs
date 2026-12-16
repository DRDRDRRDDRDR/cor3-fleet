'use strict';
// Pure reconciliation. No tools, processes, network, timers or writes.
const {audit} = require('./handoff.cjs');
const str = x => typeof x === 'string' && x.trim().length > 0;
const obj = x => x !== null && typeof x === 'object' && !Array.isArray(x);
function reconcile(input, now = Date.now()) {
  if (!obj(input) || !Array.isArray(input.tasks)) throw Error('Expected tasks and source snapshots');
  const snapshots = ['todos','cards','receipts'];
  const complete = !audit(input,now).reason && snapshots.every(s => obj(input[s]) &&
    input[s].complete === true && input[s].project === input.project && Array.isArray(input[s].items) &&
    !audit({...input[s],tasks:[]},now).reason);
  const issues = [];
  const groups = new Map();
  for (const source of ['tasks',...snapshots]) {
    const items = source === 'tasks' ? input.tasks : input[source]?.items;
    for (const item of Array.isArray(items) ? items : []) {
      if (!obj(item) || !str(item.key)) { issues.push({source,reason:'missing-stable-key'}); continue; }
      if (!groups.has(item.key)) groups.set(item.key,{tasks:[],todos:[],cards:[],receipts:[]});
      groups.get(item.key)[source].push(item);
    }
  }
  const rows = [];
  const histories = new Map();
  for (const [key,g] of groups) {
    const history = [...new Map(g.receipts.filter(r => str(r.eventId)).map(r => [r.eventId,r])).values()];
    const ambiguousEvent = history.some(r => g.receipts.filter(x => x.eventId === r.eventId).some(x => JSON.stringify(x) !== JSON.stringify(r)));
    const ordered = history.filter(r => str(r.attempt) && Number.isSafeInteger(r.sequence) && r.sequence >= 0 && str(r.evidence) && (str(r.owner) || r.state === 'unclaimed'));
    ordered.sort((a,b)=>b.sequence-a.sequence);
    const t = g.tasks[0];
    const current = ordered.filter(r=>r.attempt === t?.attempt);
    const ambiguousSequence = current.length > 1 && current[0].sequence === current[1].sequence;
    const receipt = current[0];
    const known = complete && !ambiguousEvent && !ambiguousSequence && g.tasks.length === 1 && g.todos.length === 1 && g.cards.length === 1 &&
      str(t?.attempt) && !g.receipts.some(r => !str(r.eventId) || !str(r.attempt) || (!str(r.owner) && r.state !== 'unclaimed') || !str(r.evidence) || !Number.isSafeInteger(r.sequence) || r.sequence < 0);
    const stops = [t,...g.todos,...g.cards,...current].filter(Boolean);
    const stopped = input.stopped === true || stops.some(x => x.stopped === true || x.cancelled === true || x.status === 'cancelled' || x.state === 'stopped');
    histories.set(key,{t,receipt,known,stopped});
  }
  for (const [key,g] of groups) {
    const {t,receipt:r,known,stopped} = histories.get(key);
    const originalOwner = t?.originalOwner || t?.owner || null;
    const row = {key, originalOwner, currentOwner:r?.owner || null, state:'unknown', next:'verify-current-assignment',
      receipt:r?.eventId || null, evidence:r?.evidence || null, automaticDispatch:false};
    const finish = (state,next) => { row.state=state; row.next=next; rows.push(row); };
    if (stopped) { finish('stopped','freeze-followups'); continue; }
    if (!known) { finish('unknown','reconcile-full-sources-and-current-attempt'); continue; }
    if (!r) { finish('unknown','read-existing-tool-receipt-before-any-dispatch'); continue; }
    row.originalSession = t.originalSession || null;
    row.resumeSession = r.sessionID || t.originalSession || null;
    if ([...g.todos,...g.cards].some(x => (x.status === 'completed' || x.state === 'accepted') && r.state !== 'accepted')) {
      finish('unknown','reconcile-completion-and-receipt-conflict'); continue;
    }
    const passed = x => x?.accepted === true && str(x.evidence);
    const acceptance = Array.isArray(t.acceptance) ? t.acceptance : [];
    row.missingAcceptance = acceptance.filter(x => !passed(x)).map(x=>x.id || 'unnamed');
    row.businessAccepted = acceptance.some(x=>x.kind === 'business') && acceptance.every(passed);
    const deps = Array.isArray(t.dependsOn) ? t.dependsOn : [];
    const released = deps.every(id => {
      const dep = histories.get(id);
      return dep?.known && !dep.stopped && dep.receipt?.state === 'accepted' &&
        Array.isArray(dep.t.acceptance) && dep.t.acceptance.some(x=>x.kind==='business') && dep.t.acceptance.every(passed);
    });
    if (r.state === 'unclaimed') {
      finish('missing-owner','maintainer-assign-once-after-write-release-and-scope-check');
    } else if (r.state === 'accepted') {
      finish(row.businessAccepted ? 'accepted' : 'missing-business-acceptance',row.businessAccepted ? 'none' : 'original-owner-supply-business-result');
    } else if (r.state === 'running' || r.state === 'dispatched') {
      finish(r.state,'track-current-attempt-do-not-redispatch');
    } else if (r.state === 'delivered') {
      finish('review','maintainer-verify-business-result-then-return-gaps-to-original-owner');
    } else if (r.state === 'blocked' && !released) {
      finish('blocked','record-unresolved-dependency-and-resume-point');
    } else if (['idle','failed','blocked'].includes(r.state)) {
      if (r.writeReleased !== true) { finish('unknown','confirm-original-owner-stopped-writing'); continue; }
      if (r.state === 'blocked' && (!deps.length || t.externalBlocker === true)) {
        finish('blocked','verify-external-release-evidence'); continue;
      }
      row.resumeOwner = r.owner || originalOwner;
      finish(r.state === 'blocked' ? 'dependency-released' : r.state,
        r.state === 'failed' ? 'return-repair-to-original-session' : 'return-unfinished-delivery-to-original-session');
    } else { finish('unknown','verify-receipt-state'); }
  }
  const actionable = rows.filter(r => ['missing-owner','idle','failed','dependency-released','review','missing-business-acceptance'].includes(r.state));
  for (const a of actionable) {
    const left = groups.get(a.key).tasks[0];
    // Reuse the path validation and overlap semantics of the existing planner.
    if (!Array.isArray(left.scopes)) { a.state='unknown'; a.next='verify-write-scope'; continue; }
    try {
      const all = [...groups].filter(([key])=>histories.get(key).known && rows.find(r=>r.key===key)?.state !== 'accepted')
        .map(([key,g],i)=>({id:String(i),title:key,scopes:g.tasks[0].scopes}));
      const result = require('./handoff.cjs').plan({...input,tasks:all},undefined,now);
      const match = result.todo?.find(r=>r.content===a.key);
      if (match?.conflicts.length) { a.conflicts=match.conflicts.map(id => all.find(t=>t.id===id)?.title || id); a.next='serialize-write-scope-before-followup'; }
    } catch { a.state='unknown'; a.next='verify-write-scope'; }
  }
  return {project:input.project, complete, issues, rows, closure:rows.length > 0 && complete && !issues.length &&
    rows.every(r=>r.state==='accepted'||r.state==='stopped') ? 'ready-for-final-summary' : 'unfinished-or-unverified',
    note:'Read-only recommendations. No task dispatch or source mutation.'};
}
module.exports = {reconcile};
