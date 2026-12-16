'use strict';
const fs = require('fs');
const crypto = require('crypto');
const object = x => x !== null && typeof x === 'object' && !Array.isArray(x);
const text = x => typeof x === 'string' && x.trim() !== '';
const validId = x => text(x) && /^[A-Za-z0-9_-][A-Za-z0-9_.-]*$/.test(x);
function requireValid(ok, reason) { if (!ok) throw new Error(reason); }
function time(s) {
  return text(s) && /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/.test(s) ? Date.parse(s) : NaN;
}
function freshness(d, now) {
  if (d.schema !== 4) return 'unsupported-schema';
  if (!Number.isSafeInteger(d.revision) || d.revision < 1) return 'missing-revision';
  if (!(time(d.asOf) <= now && now < time(d.expiresAt))) return 'stale-or-undated';
  return null;
}
function scope(s) {
  requireValid(text(s) && !/^[\\/]|[:*?"<>|\x00-\x1f]/.test(s), 'invalid scope');
  const parts = s.normalize('NFC').toLowerCase().split(/[\\/]+/).filter(p => p && p !== '.');
  requireValid(parts.length && parts.every(p => !/[. ]$/.test(p)), 'invalid scope segment');
  return parts.join('/') + '/';
}
function state(t) {
  if (t.stopped) return 'stopped';
  if (t.failed) return t.repairOwner ? 'repair_assigned' : 'repair_unclaimed';
  if (t.blocker) return 'blocked';
  if (t.accepted) return 'done';
  if (t.delivered) return 'review';
  if (t.running) return 'running';
  return t.owner ? 'assigned' : 'unclaimed';
}
function count(rows, field) {
  const counts = {};
  for (const r of rows) counts[r[field]] = (counts[r[field]] || 0) + 1;
  return counts;
}
function audit(d, now = Date.now()) {
  requireValid(object(d) && Array.isArray(d.tasks) && d.tasks.every(object), 'expected tasks');
  const reason = freshness(d, now);
  const rows = d.tasks.map(t => ({status: reason ? 'unknown' : state(t)}));
  const historicalFlags = {};
  for (const k of ['accepted','delivered','failed','stopped','running','owner','blocker']) {
    historicalFlags[k] = d.tasks.filter(t => t[k] === true || text(t[k])).length;
  }
  return {total: rows.length, reason, current: count(rows,'status'), historicalFlags};
}
// Only these two fields are managed. A previous sync digest is the merge base.
function digest(card) {
  return crypto.createHash('sha256').update(JSON.stringify([card.title, card.status])).digest('hex');
}
function compare(row, cards, rev, ready) {
  const key = row.key;
  const hold = reason => ({key, action:'hold', reason});
  if (!ready) return hold('remote-unverified');
  if (cards.length > 1) return hold('duplicate-key');
  const card = cards[0];
  const fields = {title:row.title, status:row.status};
  const next = {key, fields, revision:rev, baseHash:digest(fields)};
  if (!card) return {action:'create', ...next};
  if (!text(card.task_id) || !Number.isSafeInteger(card.revision) || card.revision < 1) return hold('missing-base');
  if (card.revision > rev) return hold('newer-card');
  if (digest(card) === next.baseHash) return {key, task_id:card.task_id, action:'skip'};
  if (!card.baseHash || digest(card) !== card.baseHash) return hold('manual-edit-or-missing-base');
  if (card.revision === rev) return hold('same-revision-conflict');
  if (!text(card.updated_at)) return hold('missing-timestamp');
  return {action:'update', ...next, task_id:card.task_id, expected_updated_at:card.updated_at, ifMatch:card.baseHash, ifRevision:card.revision};
}
function plan(d, remote, now = Date.now()) {
  const summary = audit(d, now);
  let reason = summary.reason;
  if (!reason && object(remote) && remote.project === d.project && remote.lastRevision > d.revision) reason = 'older-revision';
  if (reason) return {reason, current:{unknown:summary.total}, focus:null, todo:[], board:[]};
  requireValid(validId(d.project), 'invalid project');
  const seen = new Set();
  const rows = d.tasks.map(t => {
    requireValid(validId(t.id) && !seen.has(t.id) && text(t.title), 'invalid or duplicate task');
    seen.add(t.id);
    for (const f of ['accepted','delivered','running','failed','stopped']) requireValid(t[f] == null || typeof t[f] === 'boolean', 'invalid task flag');
    for (const f of ['owner','repairOwner','blocker']) requireValid(t[f] == null || text(t[f]), 'invalid task text');
    requireValid(Array.isArray(t.scopes), 'expected scopes');
    return {key:d.project + '/' + t.id, title:t.title, status:state(t), scopes:t.scopes.map(scope), conflicts:[], running:t.running === true};
  });
  const writers = rows.filter(r => r.running || r.status !== 'done');
  for (const a of writers) for (const b of writers) {
    if (a !== b && a.scopes.some(x => b.scopes.some(y => x.startsWith(y) || y.startsWith(x)))) a.conflicts.push(b.key);
  }
  const priority = ['review','repair_unclaimed','running','repair_assigned','assigned','unclaimed'];
  const focus = priority.map(s => rows.find(r => r.status === s && !r.conflicts.length)).find(Boolean);
  const todo = rows.map(r => ({key:r.key, content:r.title, state:r.status, conflicts:r.conflicts,
    status:r === focus ? 'in_progress' : r.status === 'done' ? 'completed' : r.status === 'stopped' ? 'cancelled' : 'pending'}));
  const ready = object(remote) && !freshness(remote,now) && remote.project === d.project && remote.complete === true &&
    Number.isSafeInteger(remote.lastRevision) && remote.lastRevision >= 0 && Array.isArray(remote.cards) && remote.cards.every(c => object(c) && text(c.key) && text(c.task_id)) &&
    new Set(remote.cards.map(c => c.task_id)).size === remote.cards.length;
  const board = rows.map(r => {
    const matches = ready ? remote.cards.filter(c => c.key === r.key) : [];
    if (r.conflicts.length || r.status === 'stopped') return {key:r.key, action:'hold', reason:r.status === 'stopped' ? 'stopped' : 'write-conflict'};
    return compare(r, matches, d.revision, ready);
  });
  return {project:d.project, revision:d.revision, asOf:d.asOf, current:summary.current, focus:focus ? focus.key : null, todo, board};
}
module.exports = {plan, audit, digest};
if (require.main === module) {
  const read = file => {
    requireValid(!/^(?:[\\/]{2}|[a-z]+:\/\/)/i.test(file), 'local files only');
    return JSON.parse(fs.readFileSync(file,'utf8').replace(/^\uFEFF/,''));
  };
  try {
    const [mode, file, cards, ...extra] = process.argv.slice(2);
    requireValid(file && !extra.length && (mode === 'plan' || (['audit','reconcile'].includes(mode) && !cards)), 'usage: node handoff.cjs audit tasks.json | plan tasks.json [cards.json] | reconcile handoff.json');
    const data = read(file);
    const result = mode === 'reconcile' ? require('./closure.cjs').reconcile(data) : mode === 'audit' ? audit(data) : plan(data, cards && read(cards));
    console.log(JSON.stringify(result,null,2));
    if (result.reason) process.exitCode = 2;
  } catch (e) {
    console.error(e instanceof SyntaxError || e.code ? 'Cannot read local JSON' : e.message);
    process.exitCode = 1;
  }
}
