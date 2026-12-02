//! 只读面板：一页 HTML，数据来自 /api/admin/overview。

pub const PAGE: &str = r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<title>COR3 舰队</title>
<style>
:root{color-scheme:dark}
body{margin:0;background:#0e1116;color:#e6edf3;font:14px/1.5 -apple-system,"Segoe UI",system-ui,sans-serif}
header{display:flex;gap:12px;align-items:center;padding:14px 20px;border-bottom:1px solid #21262d}
h1{font-size:16px;margin:0;font-weight:600}
input,button{background:#161b22;border:1px solid #30363d;color:#e6edf3;padding:6px 10px;border-radius:6px;font-size:13px}
button{cursor:pointer}
button:hover{background:#1f2630}
main{padding:20px;display:grid;gap:20px;max-width:1200px}
section{border:1px solid #21262d;border-radius:8px;overflow:hidden}
h2{font-size:13px;margin:0;padding:10px 14px;background:#161b22;color:#8b949e;font-weight:600;letter-spacing:.04em}
table{width:100%;border-collapse:collapse}
th,td{text-align:left;padding:8px 14px;border-top:1px solid #21262d;font-variant-numeric:tabular-nums}
th{color:#8b949e;font-weight:500;font-size:12px}
.ok{color:#3fb950}.warn{color:#d29922}.bad{color:#f85149}
#banner{display:none;padding:12px 20px;background:#3d1418;color:#ffb3ad;border-bottom:1px solid #f8514955}
#banner button{margin-left:12px;background:#f85149;border-color:#f85149;color:#0e1116;font-weight:600}
.mono{font-family:ui-monospace,Consolas,monospace;font-size:12px}
</style></head><body>
<header>
  <h1>COR3 舰队</h1>
  <input id="token" type="password" placeholder="管理员令牌" size="30">
  <button onclick="saveToken()">保存</button>
  <button onclick="load()">刷新</button>
  <span id="meta" class="mono"></span>
</header>
<div id="banner"><span id="bannerText"></span><button onclick="resume()">恢复</button></div>
<main>
  <section><h2>节点</h2><table id="nodes"></table></section>
  <section><h2>账号</h2><table id="accounts"></table></section>
  <section><h2>任务</h2><table id="tasks"></table></section>
  <section><h2>护栏与事件</h2><table id="events"></table></section>
</main>
<script>
const $ = s => document.getElementById(s);
let data = null;
function token(){ return localStorage.getItem('cor3_admin') || ''; }
function saveToken(){ localStorage.setItem('cor3_admin', $('token').value.trim()); load(); }
function esc(v){ return String(v ?? '').replace(/[&<>]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;'}[c])); }
function ago(t){ if(!t) return '—'; const d = Math.max(0, Math.floor(Date.now()/1000 - t)); return d < 60 ? d+'秒前' : (d<3600 ? Math.floor(d/60)+'分前' : Math.floor(d/3600)+'小时前'); }
async function load(){
  $('token').value = $('token').value || token();
  const r = await fetch('/api/admin/overview', { headers: { Authorization: 'Bearer ' + token() } });
  if(!r.ok){ $('meta').textContent = '读取失败 ' + r.status; return; }
  data = await r.json();
  $('meta').textContent = '策略 v' + data.policyVersion + ' · ' + new Date().toLocaleTimeString();
  $('banner').style.display = data.paused ? 'block' : 'none';
  const crit = (data.events||[]).find(e => e.kind === 'guard' && e.details && e.details.level === 'critical');
  $('bannerText').textContent = data.paused ? ('全局暂停' + (crit ? '：' + crit.details.rule + ' — ' + crit.details.detail : '')) : '';

  $('nodes').innerHTML = '<tr><th>节点</th><th>版本</th><th>环境</th><th>最近心跳</th></tr>' +
    (data.nodes||[]).map(n => `<tr><td class="mono">${esc(n.nodeId)}</td><td>${esc(n.version)}</td>
      <td class="mono">${(n.envIds||[]).length}</td>
      <td class="${n.online?'ok':'bad'}">${n.online?'在线':'离线'} · ${ago(n.lastSeen)}</td></tr>`).join('');

  $('accounts').innerHTML = '<tr><th>账号</th><th>节点</th><th>模式</th><th>状态</th><th>余额</th><th>今日</th><th>名望</th><th>最近任务</th><th>读数时间</th></tr>' +
    (data.accounts||[]).map(a => {
      const d = a.todayDelta ?? 0;
      const dtxt = (d > 0 ? '+' : '') + d;
      const last = a.lastTask ? (a.lastTask.kind + ' ' + a.lastTask.state + ' · ' + ago(a.lastTask.at)) : '—';
      return `<tr><td class="mono">${esc(a.alias)}</td><td class="mono">${esc(a.nodeId)}</td>
      <td>${esc(a.mode)}${a.frozen?' <span class="warn">冻结</span>':''}</td>
      <td class="${a.state==='blocked'?'bad':(a.state==='running'?'ok':'')}">${esc(a.state)}</td>
      <td>${a.credits ?? '—'}</td>
      <td class="${d>0?'ok':(d<0?'bad':'')}">${dtxt}</td>
      <td>${a.renown ?? '—'}</td><td class="mono">${esc(last)}</td><td>${ago(a.statusAt)}</td></tr>`;
    }).join('');

  $('tasks').innerHTML = '<tr><th>任务</th><th>账号</th><th>类型</th><th>状态</th><th>创建</th></tr>' +
    (data.tasks||[]).slice(0,20).map(t => `<tr><td class="mono">${esc(t.id)}</td><td class="mono">${esc(t.account)}</td>
      <td>${esc(t.kind)}</td><td class="${t.state==='failed'?'bad':(t.state==='done'?'ok':'')}">${esc(t.state)}</td>
      <td>${ago(t.createdAt)}</td></tr>`).join('');

  $('events').innerHTML = '<tr><th>时间</th><th>来源</th><th>类型</th><th>详情</th></tr>' +
    (data.events||[]).slice(0,25).map(e => `<tr><td>${ago(e.at)}</td><td class="mono">${esc(e.source)}</td>
      <td class="${e.kind==='guard'?'bad':''}">${esc(e.kind)}</td>
      <td class="mono">${esc(JSON.stringify(e.details)).slice(0,160)}</td></tr>`).join('');
}
async function resume(){
  const reason = prompt('请填写恢复原因（会记入事件表）');
  if(!reason) return;
  await fetch('/api/admin/control', { method:'POST',
    headers:{ 'Content-Type':'application/json', Authorization:'Bearer '+token() },
    body: JSON.stringify({ op:'resume', reason }) });
  load();
}
load(); setInterval(load, 15000);
</script></body></html>
"#;
