//! 面板：一页 HTML，数据来自 /api/admin/overview。只读 + 冻结/恢复两个动作。

pub const PAGE: &str = r##"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>COR3 舰队</title>
<style>
:root{color-scheme:dark;--bg:#0d1117;--panel:#161b22;--line:#21262d;--text:#e6edf3;--dim:#8b949e;
--ok:#3fb950;--warn:#d29922;--bad:#f85149}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:13px/1.5 -apple-system,"Segoe UI",system-ui,sans-serif}
header{position:sticky;top:0;z-index:5;display:flex;gap:10px;align-items:center;flex-wrap:wrap;
padding:10px 18px;background:#10151c;border-bottom:1px solid var(--line)}
h1{font-size:15px;margin:0;font-weight:600}
input,button{background:var(--panel);border:1px solid #30363d;color:var(--text);
padding:5px 10px;border-radius:6px;font-size:12px;font-family:inherit}
button{cursor:pointer}button:hover{background:#222a35}
button.mini{padding:2px 8px;font-size:11px}
.spacer{flex:1}
.pill{padding:2px 8px;border-radius:999px;background:#1f2630;color:var(--dim);font-size:11px}
.pill.on{color:var(--ok)}.pill.off{color:var(--bad)}
#banner{display:none;padding:10px 18px;background:#3d1418;color:#ffb3ad;border-bottom:1px solid #f8514955;
align-items:center;gap:12px}
#banner button{background:var(--bad);border-color:var(--bad);color:#0d1117;font-weight:600}
#notice{display:none;padding:9px 18px;background:#3a2c0c;color:#f0d68a;border-bottom:1px solid #d2992255;font-size:12px}
#notice b{color:#ffd76e}
#planner{display:none;padding:9px 18px;background:#3b1d10;color:#f2b58c;border-bottom:1px solid #db6d2855;font-size:12px}
#planner b{color:#ffc48a}
#planner code{font-family:ui-monospace,Consolas,monospace;background:#0007;padding:1px 5px;border-radius:4px;color:#ffd7b0}
main{padding:16px 18px;display:grid;gap:16px;max-width:1400px}
section{border:1px solid var(--line);border-radius:8px;overflow:hidden;background:var(--panel)}
h2{font-size:12px;margin:0;padding:9px 14px;background:#1a2029;color:var(--dim);font-weight:600;
letter-spacing:.06em;text-transform:uppercase}
table{width:100%;border-collapse:collapse}
th,td{text-align:left;padding:7px 14px;border-top:1px solid var(--line);vertical-align:middle}
th{color:var(--dim);font-weight:500;font-size:11px;background:#131920}
tr:hover td{background:#1a2029}
.mono{font-family:ui-monospace,Consolas,monospace;font-size:11.5px}
.ok{color:var(--ok)}.warn{color:var(--warn)}.bad{color:var(--bad)}
.thumb{height:34px;border-radius:4px;border:1px solid #30363d;vertical-align:middle;margin-right:4px;cursor:pointer}
.empty{color:var(--dim);padding:12px 14px}
.wf td{background:#131920}
.sum{display:flex;gap:22px;flex-wrap:wrap;padding:10px 14px}
.sum div{font-size:11px;color:var(--dim)}
.sum b{display:block;font-size:18px;color:var(--text);font-weight:600}
#lightbox{position:fixed;inset:0;background:#000c;display:none;align-items:center;justify-content:center;z-index:20}
#lightbox img{max-width:92vw;max-height:92vh;border:1px solid #30363d}
details summary{cursor:pointer;padding:9px 14px;background:#1a2029;color:var(--dim);font-weight:600;
letter-spacing:.06em;text-transform:uppercase;font-size:12px;list-style:none}
details summary::-webkit-details-marker{display:none}
details summary::before{content:"▸ ";color:#8b949e}
details[open] summary::before{content:"▾ "}
.logbar{display:flex;gap:8px;align-items:center;padding:9px 14px;border-top:1px solid var(--line);flex-wrap:wrap}
.logbar input{width:70px}
.logbar select{font:inherit;background:#0d1117;color:#c8d2dc;border:1px solid #30363d;border-radius:4px;padding:3px 6px}
#logonly{width:auto}
#logbox{margin:0;padding:12px 14px;max-height:420px;overflow:auto;background:#0b0f14;border-top:1px solid var(--line);
font-family:ui-monospace,Consolas,monospace;font-size:11.5px;line-height:1.45;color:#c8d2dc;white-space:pre-wrap;
word-break:break-all}
</style></head><body>
<header>
  <h1>COR3 舰队</h1>
  <span id="p_pause" class="pill">—</span>
  <span id="p_planner" class="pill">总管 —</span>
  <span id="p_nodes" class="pill">节点 —</span>
  <input id="token" type="password" placeholder="管理员令牌" size="22">
  <button onclick="saveToken()">保存</button>
  <button onclick="load()">刷新</button>
  <span class="spacer"></span>
  <span id="meta" class="mono" style="color:#8b949e"></span>
</header>
<div id="banner"><span id="bannerText"></span><span class="spacer"></span>
  <button onclick="resume()">填写理由并恢复</button></div>
<div id="planner"></div>
<div id="notice"></div>
<main>
  <section><h2>概览</h2><div class="sum" id="sum"></div></section>
  <section><h2>节点</h2><table id="nodes"></table></section>
  <section><h2>账号</h2><table id="accounts"></table></section>
  <section><h2>工作流（问题优先级）</h2><table id="workflows"></table></section>
  <section><h2>脚本（跳过比例）</h2><div id="booksum" class="mono" style="color:#8b949e;margin-bottom:6px"></div><table id="books"></table></section>
  <section><h2>任务</h2><table id="tasks"></table></section>
  <section><h2>事件与护栏</h2><table id="events"></table></section>
  <section>
    <details id="logsec">
      <summary>服务器日志</summary>
      <div class="logbar">
        <span style="color:#8b949e">最后</span>
        <input id="loglines" type="number" min="1" max="2000" value="200">
        <span style="color:#8b949e">行</span>
        <select id="logdate"></select>
        <label style="color:#8b949e"><input id="logonly" type="checkbox" style="width:auto"> 只看 WARN/ERROR</label>
        <button class="mini" onclick="loadLog()">读取</button>
        <span id="logmeta" class="mono" style="color:#8b949e"></span>
      </div>
      <pre id="logbox">展开这个块会读当天 server-YYYYMMDD.log 的末尾若干行（需要正确的管理员令牌）。</pre>
    </details>
  </section>
</main>
<div id="lightbox" onclick="this.style.display='none'"><img id="lightimg"></div>
<script>
const $ = s => document.getElementById(s);
const token = () => localStorage.getItem('cor3_admin') || '';
function saveToken(){ localStorage.setItem('cor3_admin', $('token').value.trim()); load(); }
function esc(v){ return String(v ?? '').replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c])); }
function ago(t){ if(!t) return '—'; const d = Math.max(0, Math.floor(Date.now()/1000 - t));
  return d < 60 ? d+' 秒前' : (d<3600 ? Math.floor(d/60)+' 分前' : Math.floor(d/3600)+' 小时前'); }
// 「拖了多久」：和 ago 分开，因为告警带子要说的是持续时长（「拖了 3 小时」），
// 不是「发生在什么时候」（「3 小时前」）。跨天要能说出「天」，否则放了一整夜的告警还是「20 小时前」。
function dragged(t){ if(!t) return ''; const d = Math.max(0, Math.floor(Date.now()/1000 - t));
  return d < 60 ? d+' 秒' : (d<3600 ? Math.floor(d/60)+' 分钟' :
    (d<86400 ? Math.floor(d/3600)+' 小时' : Math.floor(d/86400)+' 天')); }
// 名字不能叫 dur：`load()` 里已经有一个 `const dur = s => ...`（工作流平均耗时，按秒），
// 同一个函数作用域里先声明后使用会 TDZ 报错——本轮就是这么在桩里炸出来的。
function dragFor(t){ const d = dragged(t); return d ? '拖了 ' + d : '起点未记录'; }
function sc(s){ return (s==='blocked'||s==='failed'||s==='unknown') ? 'bad' : ((s==='running'||s==='done') ? 'ok' : ''); }
function showImg(p){
  $('lightimg').src = '/api/evidence?token='+encodeURIComponent(token())+'&path='+encodeURIComponent(p);
  $('lightbox').style.display='flex';
}
async function load(){
  if(!$('token').value) $('token').value = token();
  let r;
  try { r = await fetch('/api/admin/overview', { headers: { Authorization: 'Bearer ' + token() } }); }
  catch(e){ $('meta').textContent = '网络错误'; return; }
  if(!r.ok){ $('meta').textContent = '读取失败 ' + r.status + '（令牌是否正确）'; return; }
  const data = await r.json();
  $('meta').textContent = '策略 v' + data.policyVersion + ' · ' + new Date().toLocaleTimeString() + ' · 每 10 秒刷新';
  $('banner').style.display = data.paused ? 'flex' : 'none';
  const crit = (data.events||[]).find(e => e.kind === 'guard' && e.details && e.details.level === 'critical');
  $('bannerText').textContent = data.paused
    ? ('全局暂停' + (crit ? '：' + crit.details.rule + ' — ' + crit.details.detail : '')) : '';
  $('p_pause').className = 'pill ' + (data.paused ? 'off' : 'on');
  $('p_pause').textContent = data.paused ? '已暂停' : '运行中';

  // 总管：模型那一侧断了的时候调度器的固定工作流照跑，面板上一切「正常」——
  // 所以连败要单独说出来，并给一条能当场验证网关的命令。
  const pl = data.planner || {};
  const budget = pl.budget || {};
  const streak = pl.consecutiveFailures || 0;
  if (pl.alert) {
    $('p_planner').className = 'pill off';
    $('p_planner').textContent = '总管 ' + streak + ' 次失败';
    $('planner').innerHTML = '<b>总管连续 ' + streak + ' 次失败</b>（最近 ' + ago(pl.lastErrorAt) +
      '）：' + esc(pl.lastError || '没有留下错误信息') +
      ' —— 网关可能挂了；固定工作流还在跑，但不会有新任务。自查：' +
      '<code>curl -s -H "Authorization: Bearer $COR3_GATEWAY_TOKEN" http://127.0.0.1:4000/v1/models</code>' +
      (budget.exhausted ? ' · 今日额度已用完（' + (budget.used||0) + '/' + (budget.limit||0) + '），明天才恢复' : '');
    $('planner').style.display = 'block';
  } else {
    $('planner').style.display = 'none';
    if (budget.exhausted) {
      $('p_planner').className = 'pill';
      $('p_planner').textContent = '总管 额度用完 ' + (budget.used||0) + '/' + (budget.limit||0);
    } else if (streak > 0) {
      $('p_planner').className = 'pill';
      $('p_planner').textContent = '总管 上次失败 ' + ago(pl.lastErrorAt);
    } else {
      $('p_planner').className = 'pill on';
      $('p_planner').textContent = '总管 正常';
    }
  }

  // 告警带子：空转 / 脚本跳过 / 未达标 / 缺预期四种合成一条，
  // **按「拖了多久」排序**——每条都带 since（这一串连续是什么时候开始的），最久的排最前。
  // 只按 streak 排的话，「连着 3 次、一分钟前」和「连着 3 次、一整天前」在面板上一模一样，
  // 四条同时亮就是一堵墙、没有先后。streak 说明「连着几次」，说明不了「拖了多久」。
  const alerts = [];
  const addAlert = (since, html) => alerts.push({ since: since || 0, html: html });

  const stalled = data.stalled || [];
  if(stalled.length){
    const byWf = {};
    stalled.forEach(s => { (byWf[s.workflow] = byWf[s.workflow] || []).push(s); });
    Object.keys(byWf).sort().forEach(wf => {
      const rows = byWf[wf];
      const most = Math.max.apply(null, rows.map(r => r.streak || 0));
      const oldest = Math.min.apply(null, rows.map(r => r.since || r.lastAt || 0));
      addAlert(oldest, '<b>空转</b> ' + esc(wf) + '（' +
        rows.map(r => esc(r.account) + ' ' + (r.streak||0) + ' 次').join('、') +
        '）连续 ' + most + ' 次没成，已暂停下发，' + dragFor(oldest));
    });
  }
  const flagged = (data.playbooks && data.playbooks.flagged) || [];
  flagged.forEach(b => {
    const why = b.noSteps ? '一步没跑' : ((b.skippedSteps||0) + ' 步全跳过');
    addAlert(b.since || b.lastAt, '<b>跳过</b> ' + esc(b.name) + '（' +
      esc((b.accounts||[]).join('、')) + ' 连续 ' + (b.streak||0) + ' 次在跳：' + why + '，' +
      dragFor(b.since || b.lastAt) + '），多半是总管没把 ${参数} 填进 args');
  });
  // 未达标：任务成功、脚本真跑了，只是没达到任务自己声明的那条线。
  // 它比跳过更安静——跳过至少会少记几步，未达标在结果里跟正常跑完一模一样。
  const unmetFlag = (data.expects && data.expects.flagged) || [];
  unmetFlag.forEach(f => {
    const m = (f.metrics || []).length ? '（' + esc(f.metrics.join('、')) + '）' : '';
    addAlert(f.since || f.lastAt, '<b>未达标</b> ' + esc(f.account) + ' 的 ' + esc(f.workflow) +
      ' 连续 ' + (f.streak||0) + ' 条没达到预期' + m + '，' + dragFor(f.since || f.lastAt) +
      '；任务没失败也没停发');
  });
  // 缺预期：比未达标更靠前的一步——任务连 `expect` 都没带。
  // 未达标告警的前提是任务声明了预期；模型不写的话那条告警永远不响，
  // 「未达标 0」看着跟「一切正常」一样。所以这条要说清「判得动却没声明」。
  const missFlag = (data.expects && data.expects.missing) || [];
  missFlag.forEach(f => {
    const r = (f.reads || []).length ? '（' + esc(f.reads.join('、')) + ' 读得到数）' : '';
    addAlert(f.since || f.lastAt, '<b>缺预期</b> ' + esc(f.account) + ' 的 ' + esc(f.workflow) +
      ' 连续 ' + (f.streak||0) + ' 条没带 expect' + r + '，' + dragFor(f.since || f.lastAt) +
      '；判定因此空转，看提示词第 7 条');
  });
  if(alerts.length){
    alerts.sort((a,b) => (a.since || Number.MAX_SAFE_INTEGER) - (b.since || Number.MAX_SAFE_INTEGER));
    $('notice').innerHTML = '<b>待处理 ' + alerts.length + ' 条</b>（按拖了多久排，最久的在前）：' +
      alerts.map(a => a.html).join(' &nbsp;|&nbsp; ');
    $('notice').style.display = 'block';
  } else {
    $('notice').style.display = 'none';
  }

  const nodes = data.nodes || [], accs = data.accounts || [], tasks = data.tasks || [];
  const online = nodes.filter(n => n.online).length;
  $('p_nodes').className = 'pill ' + (online ? 'on' : 'off');
  $('p_nodes').textContent = '节点 ' + online + '/' + nodes.length;

  const running = tasks.filter(t => t.state === 'running').length;
  const queued = tasks.filter(t => t.state === 'queued').length;
  const today = accs.reduce((s,a) => s + (a.todayDelta || 0), 0);
  const blocked = accs.filter(a => a.state === 'blocked').length;
  // 未达标：expect 判定只记录、不改任务状态（「余额没涨」不等于任务失败），
  // 所以它不会出现在任何告警里——给个数字，悬停看是哪几条、差在哪。
  const ex = data.expects || {};
  const exToday = ex.today || {};
  const unmetN = exToday.unmet || 0;
  const unmetTip = (ex.unmet || []).map(u => {
    const why = (u.failed || []).map(f => f.metric + ' ' + (f.value === undefined ? '?' : f.value) +
      ' 未满足 ' + (f.op || '') + ' ' + (f.than === undefined ? '' : f.than)).join('、');
    return u.taskId + (why ? '：' + why : '');
  }).join('\n');
  // 采纳率：今天跑完的任务里有多少条真的带了 expect。
  // 上一轮留的待办就是「先量这件事」——量不出来，未达标告警响了也没人知道该不该信：
  // 0% 意味着告警永远不会触发，看着和「一切正常」一模一样。
  //
  // 主数用 judgeableRate：分母是「动作里有 observe_status」的已结束任务，也就是回执里
  // 真有余额/名望可比的那些。全量分母（ended）里九成是 monitor / keep-alive，
  // 它们结构上不可能带预期，拿它们当分母这条线永远亮着、亮得没意义。
  // 全量那个仍然留在悬停里——它说明「有多少任务压根不产生可比读数」。
  const adop = ex.adoption || {};
  const pc = v => (v === null || v === undefined) ? '—' : v + '%';
  const adopRate = pc(adop.judgeableRate);
  const adopLow = adop.judgeableRate !== null && adop.judgeableRate !== undefined && adop.judgeableRate < 10;
  const adopTip = '今天跑完 ' + (adop.ended || 0) + ' 条任务，其中 ' + (adop.judgeable || 0) +
    ' 条动作里有 observe_status（判得动），' + (adop.checked || 0) + ' 条带了 expect。\n' +
    '判得动的采纳率 ' + pc(adop.judgeableRate) + '，全量 ' + pc(adop.rate) + '。\n' +
    '太低说明总管没采纳提示词第 7 条，未达标告警就永远不会响。';
  $('sum').innerHTML = [['账号',accs.length,'',''],['在线节点',online,'',''],['执行中',running,'',''],
    ['排队',queued,'',''],['卡住',blocked,blocked?'bad':'',''],
    ['未达标',unmetN,unmetN?'bad':'',unmetTip],
    ['expect 采纳',adopRate,adopLow?'warn':'',adopTip],
    ['今日合计',(today>0?'+':'')+today,'','']]
    .map(([k,v,c,t]) => '<div'+(t?' title="'+esc(t)+'"':'')+'>'+k+
      '<b'+(c?' class="'+c+'"':'')+'>'+v+'</b></div>').join('');

  $('nodes').innerHTML = '<tr><th>节点</th><th>版本</th><th>环境数</th><th>心跳</th></tr>' +
    (nodes.length ? nodes.map(n => '<tr><td class="mono">'+esc(n.nodeId)+'</td><td>'+esc(n.version)+'</td>'+
      '<td>'+(n.envIds||[]).length+'</td>'+
      '<td class="'+(n.online?'ok':'bad')+'">'+(n.online?'在线':'离线')+' · '+ago(n.lastSeen)+'</td></tr>').join('')
      : '<tr><td colspan="4" class="empty">还没有节点注册</td></tr>');

  $('accounts').innerHTML = '<tr><th>账号</th><th>节点</th><th>模式</th><th>状态</th><th>余额</th><th>今日</th><th>名望</th><th>最近任务</th><th>操作</th></tr>' +
    (accs.length ? accs.map(a => {
      const d = a.todayDelta || 0;
      const last = a.lastTask ? a.lastTask.kind+' '+a.lastTask.state+' · '+ago(a.lastTask.at) : '—';
      return '<tr><td class="mono">'+esc(a.alias)+'</td><td class="mono">'+esc(a.nodeId)+'</td>'+
        '<td>'+esc(a.mode)+(a.frozen?' <span class="warn">冻结</span>':'')+'</td>'+
        '<td class="'+sc(a.state)+'">'+esc(a.state)+'</td>'+
        '<td class="mono">'+(a.credits ?? '—')+'</td>'+
        '<td class="mono '+(d>0?'ok':(d<0?'bad':''))+'">'+(d>0?'+':'')+d+'</td>'+
        '<td class="mono">'+(a.renown ?? '—')+'</td>'+
        '<td class="mono">'+esc(last)+'</td>'+
        '<td><button class="mini" onclick="toggleFreeze(\''+esc(a.alias)+'\',\''+esc(a.nodeId)+'\',\''+esc(a.envId)+'\','+(a.frozen?0:1)+')">'+(a.frozen?'解冻':'冻结')+'</button></td></tr>';
    }).join('') : '<tr><td colspan="9" class="empty">还没有账号</td></tr>');

  const wfs = data.workflows || [];
  const pct = v => (v === null || v === undefined) ? '<span style="color:#8b949e">—</span>'
    : '<span class="'+(v>=80?'ok':(v>=50?'warn':'bad'))+'">'+v+'%</span>';
  const dur = s => (s === null || s === undefined) ? '—' : (s >= 90 ? Math.round(s/60)+' 分' : s+' 秒');
  const wfCell = (v, cls) => '<td'+(cls?' class="'+cls+'"':'')+'>'+(v===null||v===undefined?'—':v)+'</td>';
  const wfRows = wfs.map(w => {
    const accs = w.accounts || [];
    const stopped = stalled.some(s => s.workflow === w.workflow);
    let html = '<tr class="wf"><td><b>'+esc(w.workflow)+'</b>'+
      (stopped?' <span class="warn">已停发</span>':'')+(w.spinning?' <span class="bad">空转</span>':'')+'</td>'+
      '<td style="color:#8b949e">'+accs.length+' 个号</td>'+
      wfCell(w.total)+'<td class="ok">'+w.done+'</td>'+
      '<td class="'+(w.failed?'bad':'')+'">'+w.failed+'</td>'+wfCell(w.cancelled)+
      '<td>'+pct(w.successRate)+'</td><td>'+dur(w.avgSecs)+'</td>'+
      '<td class="mono" style="color:#8b949e">'+esc(w.lastState || '')+' · '+ago(w.lastAt)+'</td></tr>';
    accs.forEach(a => {
      html += '<tr><td class="mono" style="padding-left:26px;color:#8b949e">'+esc(a.account)+'</td>'+
        '<td></td>'+wfCell(a.total)+'<td class="ok">'+a.done+'</td>'+
        '<td class="'+(a.failed?'bad':'')+'">'+a.failed+'</td>'+wfCell(a.cancelled)+
        '<td>'+pct(a.successRate)+'</td><td>'+dur(a.avgSecs)+'</td>'+
        '<td class="mono" style="color:#8b949e">'+esc(a.lastState || '')+' · '+ago(a.lastAt)+'</td></tr>';
    });
    return html;
  }).join('');
  $('workflows').innerHTML = '<tr><th>工作流 / 账号</th><th>覆盖</th><th>次数</th><th>成功</th>'+
    '<th>失败</th><th>撤销</th><th>成功率</th><th>平均耗时</th><th>最近</th></tr>' +
    (wfRows || '<tr><td colspan="9" class="empty">还没有跑完的任务</td></tr>');

  // 脚本跳过：任务看着 done、实际那一步因为 ${参数} 没填上整步跳过了。
  // 单条任务里「跳过 2 步」看不出是设计还是没给参数，按脚本名累计才看得出来，
  // 所以单独一张表，跳过比例高的排前面。
  const pb = data.playbooks || {};
  const books = pb.books || [];
  $('booksum').textContent = books.length
    ? ('共跳过 ' + (pb.totalSkipped||0) + ' 步（今天 ' + (pb.todaySkipped||0) + ' 步，' +
       (pb.skipping||0) + ' 个脚本在跳' +
       (flagged.length ? '，' + flagged.length + ' 个连着跳' : '') + '）—— 跳过 = 参数没对上，那一步没执行')
    : '还没有脚本执行记录';
  $('books').innerHTML = '<tr><th>脚本</th><th>次数</th><th>走了几步</th><th>跳过步</th>'+
    '<th>跳过比例</th><th>账号</th><th>最近跳过</th></tr>' +
    (books.length ? books.map(b => {
      // 「跳过 N 步」只是结果。真正要回答的是「这一轮它拿到了什么参数」：
      // 没给、给了空串、键名写错，三种在跳过步数上长得一模一样。
      const recent = (b.recentSkips||[]).map(r => {
        const has = r.args !== undefined && r.args !== null;
        const txt = has ? JSON.stringify(r.args) : '';
        const short = txt.length > 110 ? txt.slice(0,110)+'…' : txt;
        let a;
        if(!has) a = '<span style="color:#8b949e">参数未记录（老回执）</span>';
        else if(!txt || txt === '{}') a = '<span class="bad">没给 args</span>';
        else a = '<span style="color:#8b949e" title="'+esc(txt)+'">args '+esc(short)+'</span>';
        return '<span class="mono">'+esc(r.taskId)+'</span> '+(r.skipped||0)+' 步 · '+ago(r.at)+'<br>'+a;
      }).join('<br>');
      const hot = flagged.find(f => f.name === b.name);
      let flag = b.noSteps ? ' <span class="bad">一步没跑</span>'
        : (b.skipping ? ' <span class="warn">在跳</span>' : '');
      if(hot) flag += ' <span class="bad">连续 ' + (hot.streak||0) + ' 次在跳</span>';
      const total = (b.ranSteps||0) + (b.skippedSteps||0);
      return '<tr><td><b>'+esc(b.name)+'</b>'+flag+'</td>'+
        '<td>'+b.runs+'</td>'+
        '<td class="mono">'+(b.ranSteps||0)+' / '+total+'</td>'+
        '<td class="'+(b.skippedSteps?'bad':'')+'">'+(b.skippedSteps||0)+'</td>'+
        '<td>'+pct(b.skipRate)+'</td>'+
        '<td class="mono" style="color:#8b949e">'+esc((b.accounts||[]).join(', '))+'</td>'+
        '<td class="mono" style="color:#8b949e">'+(recent || '—')+'</td></tr>';
    }).join('') : '<tr><td colspan="7" class="empty">还没有跑过脚本</td></tr>');

  $('tasks').innerHTML = '<tr><th>任务</th><th>账号</th><th>类型</th><th>状态</th><th>结果</th><th>截图</th><th>时间</th></tr>' +
    (tasks.length ? tasks.slice(0,25).map(t => {
      const ev = (t.evidence||[]).filter(e => e.kind === 'screenshot' && e.path);
      const shots = ev.slice(-2).map(e => '<img class="thumb" src="/api/evidence?token='+encodeURIComponent(token())+'&path='+encodeURIComponent(e.path)+'" onclick="showImg(\''+esc(e.path)+'\')">').join('');
      const sk = (t.result && t.result.skippedSteps) || 0;
      // expect 判定：任务状态仍是 done，但「余额没涨」这类结果要说出来，
      // 不然一条什么都没干成的任务和正常跑完的看起来一样。
      const em = t.result && t.result.expectMet;
      const emTag = em ? (em.met === true ? '<span class="ok">达标</span> '
        : (em.met === false ? '<span class="bad">未达标</span> '
        : '<span style="color:#8b949e">无法判定</span> ')) : '';
      const res = t.result ? JSON.stringify(t.result).slice(0,90) : '';
      return '<tr><td class="mono">'+esc(t.id)+'</td><td class="mono">'+esc(t.account)+'</td>'+
        '<td>'+esc(t.kind)+'</td><td class="'+sc(t.state)+'">'+esc(t.state)+'</td>'+
        '<td class="mono" style="color:#8b949e">'+emTag+(sk ? '<span class="bad">跳过 '+sk+' 步</span> ' : '')+esc(res)+'</td><td>'+shots+'</td>'+
        '<td>'+ago(t.finishedAt || t.createdAt)+'</td></tr>';
    }).join('') : '<tr><td colspan="7" class="empty">还没有任务</td></tr>');

  $('events').innerHTML = '<tr><th>时间</th><th>来源</th><th>类型</th><th>详情</th></tr>' +
    ((data.events||[]).length ? data.events.slice(0,30).map(e => '<tr><td>'+ago(e.at)+'</td>'+
      '<td class="mono">'+esc(e.source)+'</td>'+
      '<td class="'+(e.kind==='guard'?'bad':'')+'">'+esc(e.kind)+'</td>'+
      '<td class="mono" style="color:#8b949e">'+esc(JSON.stringify(e.details)).slice(0,150)+'</td></tr>').join('')
      : '<tr><td colspan="4" class="empty">还没有事件</td></tr>');
}
async function toggleFreeze(alias, nodeId, envId, frozen){
  await fetch('/api/admin/accounts', { method:'POST',
    headers:{ 'Content-Type':'application/json', Authorization:'Bearer '+token() },
    body: JSON.stringify({ alias, nodeId, envId, frozen: !!frozen }) });
  load();
}
async function resume(){
  const reason = prompt('恢复原因（会记入事件表）');
  if(!reason) return;
  await fetch('/api/admin/control', { method:'POST',
    headers:{ 'Content-Type':'application/json', Authorization:'Bearer '+token() },
    body: JSON.stringify({ op:'resume', reason }) });
  load();
}

// 看日志：出问题时人已经在面板上了，不该为了看一眼日志再去 ssh 上机器。
// 日期从目录里现成的文件来（GET /api/admin/logs），不用人抄 YYYYMMDD；
// 文件名仍由服务器拼，这里连路径都没有。
let logRaw = [];
function compactToday(){
  const d = new Date(), p = n => String(n).padStart(2, '0');
  return '' + d.getFullYear() + p(d.getMonth() + 1) + p(d.getDate());
}
function dashes(v){ return v.slice(0,4) + '-' + v.slice(4,6) + '-' + v.slice(6); }
function kb(n){ return n < 1024 ? n + ' B' : (n < 1048576 ? (n/1024).toFixed(1) + ' KB' : (n/1048576).toFixed(1) + ' MB'); }

// 下拉里的每一天都是磁盘上真有的文件；今天还没写过也列一个，选中会明说「还没写」。
async function loadLogDays(){
  const sel = $('logdate'), keep = sel.value;
  let d;
  try {
    const r = await fetch('/api/admin/logs', { headers: { Authorization: 'Bearer ' + token() } });
    d = await r.json();
    if(!r.ok) throw new Error(d.error || ('失败 ' + r.status));
  }
  catch(e){ $('logmeta').textContent = '日志目录读不到：' + e.message; return; }
  const files = d.files || [], today = d.today || compactToday(), have = {};
  files.forEach(f => { have[f.compact] = f; });
  const days = files.map(f => f.compact);
  if(days.indexOf(today) < 0) days.push(today);
  days.sort().reverse();
  sel.innerHTML = '';
  days.forEach(v => {
    const o = document.createElement('option');
    o.value = v;
    const f = have[v];
    o.textContent = dashes(v) + (f ? '（' + kb(f.bytes) + '）' : ' · 还没写');
    sel.appendChild(o);
  });
  // 今天有就选今天，否则选「有日志的最新一天」；用户手选过且那天还在就留着
  sel.value = days.indexOf(keep) >= 0 ? keep : (have[today] ? today : (files[0] ? files[0].compact : today));
}

function renderLog(){
  const only = $('logonly').checked;
  const lines = only ? logRaw.filter(l => l.indexOf('WARN') >= 0 || l.indexOf('ERROR') >= 0) : logRaw;
  $('logbox').textContent = lines.join('\n') || (only ? '（没有 WARN / ERROR 行）' : '（这一天没有日志行）');
}

async function loadLog(){
  const want = Math.min(2000, Math.max(1, parseInt($('loglines').value, 10) || 200));
  const day = ($('logdate').value || '').trim();
  const url = '/api/admin/log?lines=' + want + (day ? '&date=' + encodeURIComponent(day) : '');
  let r;
  try { r = await fetch(url, { headers: { Authorization: 'Bearer ' + token() } }); }
  catch(e){ $('logmeta').textContent = '网络错误'; return; }
  if(!r.ok){
    let msg = '读取失败 ' + r.status;
    try { msg = (await r.json()).error || msg; } catch(e){}
    logRaw = [];
    $('logmeta').textContent = '';
    $('logbox').textContent = msg;
    return;
  }
  const d = await r.json();
  logRaw = d.lines || [];
  $('logmeta').textContent = d.file + ' · ' + d.count + ' 行' + (d.truncated ? '（只显示末尾）' : '');
  renderLog();
  $('logbox').scrollTop = $('logbox').scrollHeight;
}
async function openLog(){ await loadLogDays(); await loadLog(); }
const logsec = $('logsec');
logsec.addEventListener('toggle', function(){ if (logsec.open) openLog(); });
$('loglines').addEventListener('keydown', function(e){ if (e.key === 'Enter') loadLog(); });
$('logdate').addEventListener('change', loadLog);
$('logonly').addEventListener('change', renderLog);
load(); setInterval(load, 10000);
</script></body></html>
"##;

#[cfg(test)]
mod tests {
    use super::PAGE;

    /// 空转告警是给人看的，模板里那几块不能被人手滑删掉。
    #[test]
    fn page_shows_stall_notice() {
        for needle in ["id=\"notice\"", "data.stalled", "<b>空转</b>", "已暂停下发"] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
    }

    /// 「跳过」不报错、不变红，任务还是 done——不说出来就永远没人看见。
    #[test]
    fn page_shows_playbook_skip_notice() {
        for needle in [
            "playbooks.flagged",
            "<b>跳过</b>",
            "次在跳",
            "参数} 填进 args",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
    }

    /// 四种告警合成一条带子，**按「拖了多久」排**，最久的在最前。
    ///
    /// 这一条守的是「有先后」：只按 streak 排的话，四条同时亮看不出该先修哪条，
    /// 而「三条一分钟前」和「三条一整天前」处理方式完全不同。所以每条都要用
    /// 自己的 `since` 参与排序，缺 `since` 的老数据要沉到最后而不是冒充「刚发生」。
    #[test]
    fn page_sorts_alerts_by_how_long_they_have_been_dragging() {
        for needle in [
            "const alerts = []",
            "addAlert(f.since || f.lastAt",
            "addAlert(b.since || b.lastAt",
            "alerts.sort(",
            "Number.MAX_SAFE_INTEGER",
            "function dragFor(",
            "'拖了 '",
            "待处理 ",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 四种指标都要能说出「拖了多久」，不能只有一种带
        for kind in ["空转", "跳过", "未达标", "缺预期"] {
            assert!(PAGE.contains(&format!("<b>{kind}</b>")), "告警里缺少「{kind}」这一类");
        }
    }

    /// 总管断了的时候调度器照跑，面板一切「正常」——所以这条横幅必须存在。
    #[test]
    fn page_shows_planner_failure_banner() {
        for needle in [
            "id=\"planner\"",
            "data.planner",
            "consecutiveFailures",
            "总管连续",
            "/v1/models",
            "$COR3_GATEWAY_TOKEN",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
    }

    /// 日志块要能看、能换行数、能挑日期；地址里不许出现路径。
    #[test]
    fn page_has_log_viewer() {
        for needle in [
            "id=\"logsec\"",
            "id=\"logbox\"",
            "id=\"loglines\"",
            "id=\"logdate\"",
            "id=\"logonly\"",
            "/api/admin/log",
            "/api/admin/logs",
            "loadLog",
            "loadLogDays",
            "renderLog",
            "'&date='",
            "只显示末尾",
            "只看 WARN/ERROR",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        assert!(
            !PAGE.contains("/api/admin/log?path="),
            "日志接口只认行数与日期，不该有 path 参数"
        );
    }

    /// 日期是下拉，不是输入框：查昨天的事不该要求人先猜对文件名。
    /// 默认「今天有就今天，否则有日志的最新一天」——这条规则写在脚本里，别被人删掉。
    #[test]
    fn page_picks_the_latest_log_day_by_default() {
        for needle in [
            "<select id=\"logdate\">",
            "days.sort().reverse()",
            "have[today] ? today : (files[0] ? files[0].compact : today)",
            "还没写",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        assert!(
            !PAGE.contains("type=\"text\" id=\"logdate\"") && !PAGE.contains("placeholder=\"YYYYMMDD"),
            "日期不该再是手输的输入框"
        );
    }

    /// 跳过步数以前只在任务详情里，「看着 done、其实没跑」得点开才知道。
    /// 这张表按跳过比例排，是给人一眼看出「总管一直没把参数给对」的。
    #[test]
    fn page_has_playbook_skip_table() {
        for needle in [
            "id=\"books\"",
            "id=\"booksum\"",
            "data.playbooks",
            "跳过比例",
            "参数没对上",
            "一步没跑",
            "recentSkips",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 跳过要能在任务列表里直接看见，不用展开 JSON
        assert!(PAGE.contains("t.result.skippedSteps"), "任务表缺少跳过步数标记");
    }

    /// 跳过步数说不清原因，参数快照才说得清。
    /// 面板要在「最近跳过」里直接写出这一轮脚本收到了什么，三种情况分开说：
    /// 老回执没带（不怪谁）、带了但是空的（总管没给）、带了具体值（能对到键名）。
    #[test]
    fn page_shows_the_args_behind_each_skip() {
        for needle in [
            "r.args",
            "参数未记录（老回执）",
            "没给 args",
            "args '+esc(short)",
            "title=\"'+esc(txt)+'\"",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
    }

    /// expect 判定：任务看着 `done`、其实没达到预期（余额没涨），以前只有 `result.expectMet`
    /// 躺在被截断的 JSON 里。概览要有数字（悬停能看是哪几条），任务表要能一眼看出哪条未达标。
    #[test]
    fn page_shows_expect_verdicts() {
        for needle in [
            "data.expects",
            "未达标",
            "无法判定",
            "t.result.expectMet",
            "ex.unmet",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 判定不改任务状态，所以别在面板上把未达标画成失败
        assert!(!PAGE.contains("expectMet ? 'failed'"), "未达标不该被画成任务失败");
    }

    /// 「未达标」也要自己吭声，而且必须先能看出「有多少任务真的带了 expect」。
    ///
    /// 没有采纳率这一格，那条告警是响还是没响都一样：0% 的时候它永远不触发，
    /// 看起来和「一切正常」一模一样。所以概览要有采纳率，横幅要点名到工作流与指标。
    #[test]
    fn page_shows_expect_adoption_and_unmet_alerts() {
        for needle in [
            "expect 采纳",
            "ex.adoption",
            "adop.judgeableRate",
            "判得动",
            "data.expects && data.expects.flagged",
            "<b>未达标</b>",
            "没达到预期",
            "没采纳提示词",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 和跳过一样，横幅不能把未达标说成失败——它得明说「任务没失败也没停发」
        assert!(
            PAGE.contains("任务没失败也没停发"),
            "未达标不是任务失败，横幅上要写清"
        );
    }

    /// 「判得动却没带预期」也要自己吭声——它是「未达标」的前提条件。
    ///
    /// 模型不写 expect 时未达标那条永远不响，横幅上不点名的话，
    /// 「未达标 0」和「一切正常」在面板上长得一模一样。
    #[test]
    fn page_shows_expect_that_was_never_written() {
        for needle in [
            "data.expects && data.expects.missing",
            "<b>缺预期</b>",
            "没带 expect",
            "读得到数",
            "提示词第 7 条",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 缺预期不是失败，也不是「没达到」——它连判定都没做过，所以要说「判定因此空转」
        assert!(
            PAGE.contains("判定因此空转"),
            "缺预期的后果是判定空转，不是任务失败"
        );
    }

    /// 面板脚本整体至少要是收敛的：括号配平，别一眼看不出坏在哪。
    #[test]
    fn page_script_braces_balance() {
        let script = PAGE
            .split_once("<script>")
            .and_then(|(_, rest)| rest.split_once("</script>"))
            .map(|(s, _)| s)
            .expect("找到内联脚本");
        let open = script.matches('{').count();
        let close = script.matches('}').count();
        assert_eq!(open, close, "花括号不配平");
    }
}
