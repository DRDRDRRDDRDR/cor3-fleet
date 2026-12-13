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
#notice .head{margin-bottom:4px}
#notice .head span{color:#ffd76e;font-weight:600}
/* 一条一行：徽标（`b`）+ 一句处置 + 右边「拖了多久」。四条以上也不该挤成一堵墙。 */
#notice .alert{display:flex;gap:10px;align-items:baseline;padding:3px 0;border-top:1px dashed #d2992233}
#notice .alert:first-of-type{border-top:0}
#notice b{flex:0 0 auto;min-width:52px;text-align:center;border-radius:999px;background:#5a3f0c;
color:#ffd76e;font-size:11px;font-weight:600;padding:1px 7px}
#notice .t{flex:1;min-width:0}
#notice .when{flex:0 0 auto;color:#c9ab6a;font-size:11px;white-space:nowrap}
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
  <section>
    <h2>AI 推主线</h2>
    <div id="aib" class="mono" style="color:#8b949e;margin-bottom:6px"></div>
    <table id="ai"></table>
    <div id="ainotes" class="mono" style="margin-top:8px;color:#c9d1d9;white-space:pre-wrap"></div>
  </section>
  <section><h2>节点</h2><table id="nodes"></table></section>
  <section>
    <h2>主线进度</h2>
    <div class="mono" style="color:#8b949e;margin-bottom:6px">
      每号当前卡在哪一步。数据来自 <code>mainline-status</code> 脚本的回执，
      以及最后一次失败任务的错误文本。
      <b>剧情进度</b>那一列是面板右上角 <code>[n/400]</code> 的分子 —— 它才是真进度。
    </div>
    <table id="mainline"></table>
  </section>
  <section>
    <h2>操作记忆</h2>
    <div class="mono" style="color:#8b949e;margin-bottom:6px">
      哪个剧情节点被谁试过、成没成。<b>总管每轮都会看到这份清单</b>，
      所以标 ❌ 的路它不该再派 —— 这是防止六个号重复踩同一个坑的机制。
    </div>
    <table id="lessons"></table>
  </section>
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
  // 04 §4.1 要求横幅「写明触发的规则、账号、任务」 —— 三样都要有。
  // 原来只拼了 rule 和 detail，账号与任务在事件里明明有却没用上：
  // 出事时管理员第一句要问「哪个号、哪条任务」，缺这两样只能自己去翻事件表。
  $('bannerText').textContent = data.paused
    ? ('全局暂停' + (crit
        ? '：' + crit.details.rule
          + (crit.account ? ' · 账号 ' + crit.account : '')
          + (crit.taskId ? ' · 任务 ' + crit.taskId : '')
          + ' — ' + crit.details.detail
        : '')) : '';
  $('p_pause').className = 'pill ' + (data.paused ? 'off' : 'on');
  $('p_pause').textContent = data.paused ? '已暂停' : '运行中';

  // 总管：模型那一侧断了的时候调度器的固定工作流照跑，面板上一切「正常」——
  // 所以连败要单独说出来，并给一条能当场验证网关的命令。
  const pl = data.planner || {};
  const budget = pl.budget || {};
  const streak = pl.consecutiveFailures || 0;
  // **当前是谁在管。** 主模型被限流时会换备用模型跑 —— 不说出来的话，
  // 「总管 正常」四个字就成了假话：看的人以为还是主模型，
  // 其实跑的是另一个便宜的模型。
  const lastModel = pl.lastModel || '';
  const fallbackUsed = !!pl.fallbackUsed;
  const modelTip = lastModel
    ? (fallbackUsed ? ' · 备用模型 ' + lastModel : ' · ' + lastModel)
    : '';
  if (pl.alert) {
    $('p_planner').className = 'pill off';
    $('p_planner').textContent = '总管 ' + streak + ' 次失败';
    $('planner').innerHTML = '<b>总管连续 ' + streak + ' 次失败</b>（最近 ' + ago(pl.lastErrorAt) +
      '）：' + esc(pl.lastError || '没有留下错误信息') +
      ' —— 主模型与备用链都不可用；固定工作流还在跑，但不会有新任务。自查：' +
      '<code>curl -s -H "Authorization: Bearer $COR3_GATEWAY_TOKEN" $COR3_GATEWAY_URL/models</code>' +
      (budget.exhausted ? ' · 今日额度已用完（' + (budget.used||0) + '/' + (budget.limit||0) + '），明天才恢复' : '');
    $('planner').style.display = 'block';
  } else {
    $('planner').style.display = 'none';
    if (budget.exhausted) {
      $('p_planner').className = 'pill';
      $('p_planner').textContent = '总管 额度用完 ' + (budget.used||0) + '/' + (budget.limit||0) + modelTip;
    } else if (streak > 0) {
      $('p_planner').className = 'pill';
      $('p_planner').textContent = '总管 上次失败 ' + ago(pl.lastErrorAt) + modelTip;
    } else if (fallbackUsed) {
      // 用了备用模型但跑成了：不红，但必须能看出来不是主模型。
      $('p_planner').className = 'pill';
      $('p_planner').textContent = '总管 正常（备用 ' + lastModel + '）';
    } else {
      $('p_planner').className = 'pill on';
      $('p_planner').textContent = '总管 正常' + modelTip;
    }
  }

  // 告警带子：四种（空转 / 脚本跳过 / 未达标 / 缺预期）已经在服务器合成一张 `alerts` 清单，
  // 并且**按「拖了多久」排好序**（每条带 since，这一串连续是什么时候开始的，最久的排最前）。
  // 面板不再自己 merge、不再自己 sort：合并与排序的规则只有服务器那一份，
  // 否则「现在有几条待处理」会随着谁在哪儿数而变，两边迟早对不上。
  // 这里只负责把结构写成中文——`kind` 是枚举名，句子是人话。
  const alerts = data.alerts || [];
  // 合并后的告警不属于某一个号：`account` 是 null，账号清单在 `accounts` 里。
  // 两个号以内直接列名字；再多就列前两个 + 一共几个号——六个号的名字全写出来，
  // 那条「什么时候该动手」的信息会被一串 ID 淹掉，完整清单在 `entries` 与悬停里。
  const whoText = a => {
    const as = a.accounts || [];
    if (!as.length) return '某个号';
    if (as.length <= 2) return as.join('、');
    return as.slice(0, 2).join('、') + ' 等 ' + as.length + ' 个号';
  };
  // 每条的**处置**（该去改什么）。句子在这儿，`kind` 是枚举名——服务器只出结构。
  // 「拖了多久」不再夹在句子中间，统一挪到行尾右对齐：一列时间对齐了才扫得动。
  const alertText = a => {
    const e0 = (a.entries || [])[0] || {};
    if (a.kind === 'stalled') {
      // 空转按工作流合并过：一条里可能有好几个号，各自的连续次数都写出来
      return '<b>空转</b> ' + esc(a.workflow) + '（' +
        (a.entries||[]).map(e => esc(e.account) + ' ' + (e.streak||0) + ' 次').join('、') +
        '）连续 ' + (a.streak||0) + ' 次没成，已暂停下发';
    }
    if (a.kind === 'skipping') {
      const why = e0.noSteps ? '一步没跑' : ((e0.skippedSteps||0) + ' 步全跳过');
      return '<b>跳过</b> ' + esc(a.script) + '（' + esc((a.accounts||[]).join('、')) +
        ' 连续 ' + (a.streak||0) + ' 次在跳：' + why + '），多半是总管没把 ${参数} 填进 args';
    }
    if (a.kind === 'unmet') {
      const m = (e0.metrics || []).length ? '（' + esc(e0.metrics.join('、')) + '）' : '';
      return '<b>未达标</b> ' + esc(a.workflow) + '（' + esc(whoText(a)) + '）连续 ' +
        (a.streak||0) + ' 条没达到预期' + m + '；任务没失败也没停发';
    }
    if (a.kind === 'missing') {
      const r = (e0.reads || []).length ? '（' + esc(e0.reads.join('、')) + ' 读得到数）' : '';
      return '<b>缺预期</b> ' + esc(a.workflow) + '（' + esc(whoText(a)) + '）连续 ' +
        (a.streak||0) + ' 条没带 expect' + r + '；判定因此空转，看提示词第 7 条';
    }
    // 不认识的种类照样列出来：宁可显示一个生名字，也别让「说是 4 条、只看见 3 条」
    return '<b>' + esc(a.kind) + '</b> ' + esc(a.workflow || a.script || a.account || '');
  };
  // 一行一条，顺序就是服务器给的 `alerts`（已按 `since` 排好），这里不挑、不排、不合并。
  // 悬停给出这条告警底下最近那几条任务的 id——否则「是哪条任务把它拖成这样的」
  // 还得回任务表里翻一遍。
  const alertRow = a => {
    // 只看 `since`：服务器把 `since == 0`（老数据没记起点）排到最后，这里也就说
    // 「起点未记录」。别退回去用 `lastAt`——那会把一条排在最末的告警写成「拖了 10 秒」，
    // 排序和文字两处口径就打架了。
    const when = dragFor(a.since);
    const tasks = (a.entries || []).map(e => e.lastTask).filter(Boolean);
    const tip = tasks.length ? '最近的任务：' + tasks.join('、') : '';
    return '<div class="alert"' + (tip ? ' title="' + esc(tip) + '"' : '') + '>' +
      '<span class="t">' + alertText(a) + '</span>' +
      '<span class="when">' + esc(when) + '</span></div>';
  };
  if(alerts.length){
    $('notice').innerHTML = '<div class="head">待处理 <span>' +
      (data.alertsCount || alerts.length) + ' 条</span>（按拖了多久排，最久的在前）</div>' +
      alerts.map(alertRow).join('');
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

  // ---- AI 推主线 ----
  // 总管每次跑完都往事件表里写一条 `planner.run`，含 accepted(带 reason)、
  // rejected、notes。这些数据一直有，但面板从来没显示过——
  // 于是「AI 到底想推什么、为什么推、卡在哪」全靠人翻事件表。
  //
  // 这一块只读事件表里最后一条 `planner.run`，不额外存状态：
  // 事件表本来就是真相，另存一份必然和它不同步。
  const prows = (data.events || []).filter(e => e.kind === 'planner.run');
  const plast = prows.length ? prows[prows.length - 1] : null;
  const pd = (plast && plast.details) || {};
  const pacc = pd.accepted || [], prej = pd.rejected || [];
  const pnotes = pd.notes || '';
  const pmodel = pd.model || '';
  const pfall = !!pd.fallbackUsed;
  $('aib').textContent = plast
    ? '最近一次：' + ago(plast.at) + ' · 采纳 ' + pacc.length + ' 条 · 拒绝 ' + prej.length +
      ' 条' + (pd.elapsedMs !== undefined ? ' · 耗时 ' + pd.elapsedMs + ' ms' : '') +
      (pmodel ? ' · 模型 ' + pmodel + (pfall ? '（主模型不可用，换的备用）' : '') : '')
    : '还没有过一次总管运行（COR3_PLANNER 可能是 off）';
  const prows2 = [];
  for (const a of pacc) {
    prows2.push('<tr><td class="mono ok">采纳</td><td class="mono">' + esc(a.account || '—') +
      '</td><td class="mono">' + esc(a.taskId || '—') + '</td><td>' + esc(a.reason || '（模型没写理由）') +
      '</td></tr>');
  }
  for (const r of prej) {
    prows2.push('<tr><td class="mono bad">拒绝</td><td class="mono">' + esc(r.account || '—') +
      '</td><td class="mono">—</td><td>' + esc(r.error || '—') + '</td></tr>');
  }
  $('ai').innerHTML = '<tr><th>结果</th><th>账号</th><th>任务</th><th>AI 的理由 / 被拒原因</th></tr>' +
    (prows2.length ? prows2.join('') : '<tr><td colspan="4" class="empty">这一轮没有决策</td></tr>');
  $('ainotes').textContent = pnotes ? 'AI 备注：' + pnotes : '';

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

  // ---- 主线进度 ----
  //
  // 数据来自两处，都不新造接口：
  //   1. 每号最近一次主线任务的回执 —— 用 `data.mainline`，它**不受 tasks
  //      50 条窗口限制**（诊断任务可能几十分钟前就跑完，之后调度器塞十几条
  //      keep-alive 把窗口填满，回执会被挤出去，面板显示「—」看着像没跑过）
  //   2. 每号最近一次失败任务的错误文本（判「卡在哪一步」最准）
  //
  // 为什么不用 `system-flow-progress`：2026-12-10 实测六个号全是
  // `stage:os / completed:false`，从 11-10 起一个字节没动 —— 那个键不是真进度。
  const mlTasks = (data.mainline && data.mainline.length ? data.mainline : tasks) || [];
  const mlMap = {};

  // 剧情进度：面板右上角 `[305/400]` 的分子。
  //
  // 来源是 `accounts[].lastStatus.raw`（`observe_status` 的读数），
  // **不是** `mainline` 的 result —— 那个字段现在可能混着
  // `flowStage` 的 JSON 对象，形状不一样。
  //
  // 2026-12-11 修：原来这里读错了字段，于是面板显示 `(stage 数据)`
  // 而不是真实数字，看的人根本不知道剧情推进了没有。
  const progressCell = alias => {
    const a = (accs || []).find(x => x.alias === alias);
    // 后端给的是扁平字段 `statusRaw`（不是 lastStatus.raw）。
    //
    // 2026-12-11 修：第一版写的是 `a.lastStatus.raw`，但 overview 的
    // accounts[] 里根本没有 lastStatus 这个嵌套对象 —— 只有扁平的
    // credits / renown / statusAt。于是整列显示「—」，
    // 而「剧情进度」恰恰是验收指标，不能看不见。
    const raw = a && a.statusRaw;
    if (!raw) return '<span style="color:#8b949e">—</span>';
    // raw 里有 "progress":"305","total":"400"
    const m = String(raw).match(/"progress":"?(\d+)"?/);
    const t = String(raw).match(/"total":"?(\d+)"?/);
    if (!m) return '<span style="color:#8b949e">—</span>';
    const n = parseInt(m[1], 10);
    const tot = t ? parseInt(t[1], 10) : 0;
    // 进度涨不涨是验收指标，所以给个颜色：有数字就绿，0 就灰
    const cls = n > 0 ? 'ok' : '';
    return '<span class="' + cls + '">' + n + (tot ? '/' + tot : '') + '</span>';
  };

  mlTasks.forEach(t => {
    if (!t || !t.account) return;
    const prev = mlMap[t.account];
    if (!prev || (t.createdAt || 0) >= (prev.createdAt || 0)) mlMap[t.account] = t;
  });

  const ml = accs.map(a => {
    const diag = mlMap[a.alias] || null;
    const lastFail = (tasks || [])
      .filter(t => t.account === a.alias && t.state && t.state !== 'done')
      .slice(-1)[0];

    // 面板从 `COR3_*` 名下取回执，不靠数组顺序。
    //
    // 2026-12-10 实测：`get.login.status` 与 `loadout` 两份回执都只有 `data`，
    // 靠「累积成数组再取最后一个」根本分不清哪个是哪个 ——
    // 面板一度把 loadout 当成登录状态，于是 hackPower 永远显示「—」。
    //
    // 现在按 `type` 分名存放，直接按名字取。
    const receipt = (r, name) => {
      if (!r) return null;
      const v = r[name];
      if (!v) return null;
      return Array.isArray(v) ? v[v.length - 1] : v;
    };
    const loginR = receipt(diag && diag.result, 'COR3_AUTOJOB_SAI_LOGIN_STATUS');
    const mapR = receipt(diag && diag.result, 'COR3_WS_MAP_DATA');
    const loadoutR = receipt(diag && diag.result, 'COR3_AUTOJOB_LOADOUT');

    // servers 在 get.map 回执的 `data.servers` 里
    let servers = null;
    if (mapR) {
      const s = mapR.servers || (mapR.data && mapR.data.servers);
      if (Array.isArray(s)) servers = s;
    }
    // 兼容老格式（直接读顶层 servers）
    if (!servers && Array.isArray(diag && diag.result && diag.result.servers)) {
      const s = diag.result.servers;
      if (s.length && s[0] && s[0].serverName) servers = s;
    }

    const login = loginR ? (loginR.data || loginR) : null;
    const loadout = loadoutR ? (loadoutR.data || loadoutR) : null;

    // 目标服状态
    //
    // 三层兜底（2026-12-11 修）：
    //   1. 有 get.map 回执 → 精确
    //   2. 有 login 回执 → 至少知道 activeAccess
    //   3. 都没有 → 明确写「无回执」，别显示「—」让人以为坏了
    let target = '—';
    if (Array.isArray(servers)) {
      const t = servers.find(s => s && s.serverName === 'RM7-E1L2CT');
      if (t) target = t.isAccessible ? '已解锁' : (t.isReachable ? '可达未解锁' : '不可达');
      else target = '地图里没有这台服';
    } else if (login) {
      target = login.activeAccess && login.activeAccess !== 'none' ? '有访问权' : '无访问权';
    } else if (diag && diag.hasReceipt === false) {
      target = '无回执';
    }

    // hackPower vs 防御率
    let power = '—';
    if (login && Array.isArray(login.hackTools)) {
      const p = login.hackTools.length ? (login.hackTools[0].hackPower || 0) : 0;
      const need = login.serverDefenceRate || 0;
      power = p + ' / ' + need + (need > 0 ? (p >= need ? ' ✓' : ' ✗') : '');
    } else if (loadout) {
      // 只有 loadout 回执时也能给出「装了没有、算力多少」——
      // 这比一个「—」有用：至少知道该不该去换装。
      //
      // `resources.softwarePower` 是个数组，每个元素带 abilities。
      // 找出 type=HACK 的那条，它的 computedPower 就是 hackPower。
      const arr = (loadout.resources && loadout.resources.softwarePower) || [];
      const list = Array.isArray(arr) ? arr : [arr];
      let hack = null;
      for (const sw of list) {
        const ab = (sw && sw.abilities) || [];
        for (const a of (Array.isArray(ab) ? ab : [ab])) {
          if (a && a.type === 'HACK') hack = a.computedPower;
        }
      }
      if (hack !== null && hack !== undefined) {
        power = hack + ' / ?';
      } else if (loadout.equippedSoftware && loadout.equippedSoftware.type === 'DECRYPT') {
        power = '装了 DECRYPT 类（不是 HACK）';
      } else {
        power = '未装';
      }
    }

    // 卡在哪：优先看**最近一次失败**的错误，但如果是主线回执已经成功，
    // 就用回执里的实际卡点（更有价值）。
    //
    // 第一版只看 lastFail，于是 seq5 跑完 mainline-status 之后
    // 面板还显示几小时前那条 DesktopOptions 的旧错误 ——
    // 那条错误早已被修掉，显示它等于误导。
    let stuck = '—', cls = '';
    if (diag && diag.state === 'done') {
      // 主线回执成功：从回执里判真正卡在哪
      if (servers) {
        const t = servers.find(s => s && s.serverName === 'RM7-E1L2CT');
        if (t && t.isAccessible) {
          stuck = 'RM7-E1L2CT 已解锁'; cls = 'ok';
        }
      }
      if (login && Array.isArray(login.hackTools) && login.hackTools.length === 0) {
        stuck = '没有 HACK 软件：去 Loadout 装 Porter-lite';
        cls = 'warn';
      } else if (login && login.activeAccess === 'none') {
        stuck = '有工具但没访问权：跑 mainline-hack';
        cls = 'warn';
      } else if (!login && loadout) {
        // 只有 loadout 回执：说清现在装了哪个软件。
        //
        // 这一条必须放在 `state === 'done'` 里面 —— 2026-12-11 踩过：
        // 放在外面写成 `else if (state==='done' && loadout && !login)`，
        // 结果被前面的 `if (state==='done')` 抢先命中，
        // stuck 先被设成「回执正常，等待下一步」，走不出来了。
        const eq = loadout.equippedSoftware;
        if (eq && eq.name) {
          const isHack = eq.type === 'HACK';
          stuck = '装了 ' + eq.name + (isHack ? '（HACK 类）' : '（不是 HACK 类）');
          cls = isHack ? 'ok' : 'warn';
        } else {
          stuck = '没装任何软件：去 Loadout 装 Porter-lite';
          cls = 'warn';
        }
      }
      if (stuck === '—') stuck = '回执正常，等待下一步';
    } else if (diag && diag.hasReceipt === false && diag.result && diag.result.error) {
      // 有主线任务但没拿到 WS 回执 —— 那多半是环境或页面问题。
      // 明确说出来，别让它掉进下面那条「空闲」里被当成没事。
      const e = String(diag.result.error);
      stuck = '主线没拿到回执：' + e.split('\n')[0].slice(0, 48);
      cls = 'bad';
    } else if (a.state === 'blocked') {
      // blocked 优先于「最近失败」显示，因为那才是现在的状态
      const e = (lastFail && lastFail.result && lastFail.result.error)
        ? String(lastFail.result.error).split('\n')[0].slice(0, 44) : '';
      stuck = 'blocked' + (e ? '：' + e : '，等执行 agent 判类型');
      cls = 'warn';
    } else if (lastFail && lastFail.result && lastFail.result.error) {
      const e = String(lastFail.result.error);
      stuck = e.split('\n')[0].slice(0, 60);
      cls = 'bad';
    } else {
      stuck = '空闲，没在跑主线';
    }

    return { alias: a.alias, state: a.state, target, power, stuck, cls, prog: progressCell(a.alias) };
  });

  $('mainline').innerHTML = '<tr><th>账号</th><th>状态</th><th>剧情进度</th><th>RM7-E1L2CT</th><th>hackPower / 防御率</th><th>卡在哪</th></tr>' +
    (ml.length ? ml.map(m =>
      '<tr><td class="mono">' + esc(m.alias) + '</td>' +
      '<td class="' + sc(m.state) + '">' + esc(m.state) + '</td>' +
      '<td class="mono">' + m.prog + '</td>' +
      '<td>' + esc(m.target) + '</td>' +
      '<td class="mono">' + esc(m.power) + '</td>' +
      '<td class="mono ' + m.cls + '">' + esc(m.stuck) + '</td></tr>'
    ).join('') : '<tr><td colspan="6" class="empty">还没有账号</td></tr>');

  // ---- 操作记忆 ----
  //
  // 哪个剧情节点被谁试过、成没成。总管每轮都看同一份内容
  // （见 store::lessons_for_planner），所以面板显示的
  // 和 AI 判断的依据必须一致 —— 不一致的话「为什么它还派这条」就查不清。
  const lessons = data.lessons || [];
  $('lessons').innerHTML =
    '<tr><th>剧情节点</th><th>结果</th><th>试过几次</th><th>谁试的</th><th>原因 / 说明</th></tr>' +
    (lessons.length ? lessons.map(l => {
      const mark = l.ok
        ? '<span class="ok">✅ 通过</span>'
        : '<span class="bad">❌ 失败</span>';
      const who = (l.triedBy || []).join('、') || '—';
      const why = l.ok
        ? '<span style="color:#8b949e">别重复摸索，直接照做</span>'
        : esc((l.why || '（没留下原因）').slice(0, 110));
      // 失败 2 次以上标黄：那是「AI 还在死磕同一条路」的信号
      const over = (!l.ok && (l.attempts || 0) >= 2);
      return '<tr>' +
        '<td class="mono' + (over ? ' warn' : '') + '">' + esc(l.node) + '</td>' +
        '<td>' + mark + '</td>' +
        '<td class="mono' + (over ? ' warn' : '') + '">' + (l.attempts || 1) + '</td>' +
        '<td class="mono">' + esc(who) + '</td>' +
        '<td class="mono">' + why + '</td></tr>';
    }).join('') : '<tr><td colspan="5" class="empty">还没有操作记忆 —— 跑几轮任务就会攒出来</td></tr>');

  const wfs = data.workflows || [];
  const pct = v => (v === null || v === undefined) ? '<span style="color:#8b949e">—</span>'
    : '<span class="'+(v>=80?'ok':(v>=50?'warn':'bad'))+'">'+v+'%</span>';
  const dur = s => (s === null || s === undefined) ? '—' : (s >= 90 ? Math.round(s/60)+' 分' : s+' 秒');
  const wfCell = (v, cls) => '<td'+(cls?' class="'+cls+'"':'')+'>'+(v===null||v===undefined?'—':v)+'</td>';
  const wfRows = wfs.map(w => {
    const accs = w.accounts || [];
    // 「已停发」和上面横幅里的「空转」必须是同一件事：都从 `alerts` 里读，
    // 不各自去原始那一组数组里再判断一遍（那样有一处口径漂了，面板就会自相矛盾——
    // 横幅说这条工作流卡住了，表里却没有「已停发」）。
    const stopped = alerts.some(a => a.kind === 'stalled' && a.workflow === w.workflow);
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
  // 「连着跳」的名单也从 `alerts` 里取，不回头读 `pb.flagged`：
  // 横幅和表上这条红标必须是同一批脚本，否则会出现「横幅说有 1 个连着跳、表里一个红标都没有」。
  const flagged = alerts.filter(a => a.kind === 'skipping');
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
      const hot = flagged.find(f => f.script === b.name);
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
        for needle in [
            "id=\"notice\"",
            "data.alerts",
            "kind === 'stalled'",
            "<b>空转</b>",
            "已暂停下发",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
    }

    /// 「跳过」不报错、不变红，任务还是 done——不说出来就永远没人看见。
    #[test]
    fn page_shows_playbook_skip_notice() {
        for needle in [
            "kind === 'skipping'",
            "<b>跳过</b>",
            "次在跳",
            "参数} 填进 args",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
    }

    /// 四种告警合成一条带子、按「拖了多久」排——这件事**只在服务器做一遍**，
    /// 面板只负责渲染。这里守的是「面板不再自己拼」：一旦有人在 JS 里又写一遍合并
    /// 或排序，就会出现两套规则，而两套规则迟早排得不一样（「面板说 3 条、接口说 4 条」）。
    #[test]
    fn page_renders_the_alerts_the_server_sorted() {
        for needle in [
            "const alerts = data.alerts || []",
            "(data.alertsCount || alerts.length)",
            "function dragFor(",
            "const when = dragFor(a.since)",
            "待处理 ",
            "最久的在前",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 反证项：这三样是「面板自己算」的痕迹，重新出现就说明规则被拆回两份了
        for banned in [
            "addAlert(",
            "alerts.sort(",
            "data.stalled",
            "playbooks.flagged",
        ] {
            assert!(!PAGE.contains(banned), "面板又在自己拼告警了：{banned}");
        }
        // 四种指标都要能说出「拖了多久」，不能只有一种带
        for kind in ["空转", "跳过", "未达标", "缺预期"] {
            assert!(
                PAGE.contains(&format!("<b>{kind}</b>")),
                "告警里缺少「{kind}」这一类"
            );
        }
    }

    /// 四条以上不该挤成一堵墙：一条一行，左边一枚种类徽标、中间一句处置、右边「拖了多久」。
    /// 排序仍是服务器给的顺序，这里只把结构写成人话。
    #[test]
    fn page_puts_each_alert_on_its_own_row() {
        for needle in [
            "const alertText = a =>",
            "const alertRow = a =>",
            "alerts.map(alertRow).join('')",
            "class=\"alert\"",
            "class=\"when\"",
            "class=\"head\">待处理",
            "最近的任务：",
            "e.lastTask",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 反证：用 `|` 把几条串成一行、或还用旧函数名，说明又挤回一条了
        for banned in ["&nbsp;|&nbsp;", "map(alertHtml)"] {
            assert!(!PAGE.contains(banned), "告警又挤回一行了：{banned}");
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
            // 自查命令要能复制去跑：两个变量都在服务器的环境里。
            //
            // **2026-12-13 改掉了这里的硬编码端口。** 原来写的是
            // `http://127.0.0.1:4000/v1/models`，而 4000 是已经废掉的
            // LiteLLM 空壳，真网关在 18736 —— 面板叫人去查一个死端口。
            // 现在写 `$COR3_GATEWAY_URL/models`，端口跟着配置走。
            "$COR3_GATEWAY_URL/models",
            "$COR3_GATEWAY_TOKEN",
            // **降级链跑成功时必须能看出不是主模型。**
            // 不显示的话「总管 正常」四个字就是假话 ——
            // 看的人以为还是主模型，其实跑的是另一个便宜的模型。
            "lastModel",
            "fallbackUsed",
            "备用",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }

        // 反证：那个过期端口不许回来。
        assert!(
            !PAGE.contains("127.0.0.1:4000"),
            "自查命令又写死到 4000 了 —— 那是废掉的 LiteLLM 空壳，\
             真网关在 18736。照着它查会得出「网关好好的」这种假结论。"
        );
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
            !PAGE.contains("type=\"text\" id=\"logdate\"")
                && !PAGE.contains("placeholder=\"YYYYMMDD"),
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
        assert!(
            PAGE.contains("t.result.skippedSteps"),
            "任务表缺少跳过步数标记"
        );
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
    /// 步 11 的完成标志之一是「面板上显示每个账号的日收益」。
    ///
    /// 这条是补的：2026-12-08 核对时发现面板**确实已经显示了** ——
    /// 账号表有「今日」列、概览有「今日合计」，
    /// 但**没有任何测试守着它**。
    ///
    /// 那意味着以后谁改表头、砍窄屏布局、或者「顺手清理没用到的字段」，
    /// 都可能把这一列删掉而测试全绿 —— 而它恰恰是步 11 的验收标准。
    /// 一项功能没人钉住，就等于随时会消失。
    ///
    /// 断言三件事：
    /// 1. 账号表有「今日」列，且读的是 `todayDelta`；
    /// 2. 概览有「今日合计」，是各账号之和；
    /// 3. 正负要分色（余额跌了和涨了不能长一样）。
    #[test]
    fn page_shows_per_account_daily_delta() {
        // 账号表：「今日」列头 + 取 todayDelta
        assert!(
            PAGE.contains("<th>今日</th>"),
            "账号表必须有「今日」列 —— 这是步 11 的验收标准"
        );
        assert!(
            PAGE.contains("a.todayDelta"),
            "「今日」列必须读 a.todayDelta，不能读别的字段"
        );
        // 正负分色：涨了绿、跌了红、零不着色
        assert!(
            PAGE.contains("d>0?'ok':(d<0?'bad':'')"),
            "日收益要正负分色：余额跌了和涨了不能长一样"
        );

        // 概览：「今日合计」= 所有账号之和
        assert!(PAGE.contains("今日合计"), "概览必须有「今日合计」");
        assert!(
            PAGE.contains("accs.reduce((s,a) => s + (a.todayDelta || 0), 0)"),
            "「今日合计」必须是各账号 todayDelta 之和 —— \
             写成别的（比如取最大、或读全局字段）就不是「合计」了"
        );
    }

    /// 面板要有「AI 推主线」区块，且必须显示**理由**而不是只有任务名。
    ///
    /// 2026-12-08 用户指出：「这个面板里完全没有 ai 推主线相关内容」。
    ///
    /// 事实是：总管每次跑完都往事件表写一条 `planner.run`，
    /// 里面带 `accepted[].reason`（模型为什么这么派）、`rejected[].error`、
    /// 以及 `notes`（模型对整个局面的判断）。**数据一直在，面板从来没读过。**
    ///
    /// 于是「AI 想推哪条主线、为什么、卡在哪」只能靠人翻事件表 ——
    /// 那等于这个系统没有 AI 这一层。
    ///
    /// 断言五件事：
    /// 1. 读的是 `planner.run` 事件，不是另存一份状态（另存必然不同步）；
    /// 2. 采纳行必须带 `reason`；
    /// 3. 拒绝行必须带 `error`；
    /// 4. 必须显示 `notes`；
    /// 5. 一条都没有时要明说「总管可能没开」，不能静默空白。
    #[test]
    fn page_shows_ai_mainline_decisions() {
        for needle in [
            "<h2>AI 推主线</h2>",
            "id=\"ai\"",
            "id=\"ainotes\"",
            "planner.run",
            "pd.accepted",
            "pd.rejected",
            "pd.notes",
            "a.reason",
            "r.error",
            "AI 备注",
            "COR3_PLANNER 可能是 off",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        // 不许把理由省掉只画任务名 —— 那是「有数据但看不出为什么」
        assert!(
            !PAGE.contains("esc(a.taskId) + '</td></tr>'"),
            "采纳行不能只有任务 ID：AI 推主线的价值在 reason，不在任务号"
        );
    }

    /// 执行 agent 的动作必须出现在面板上。
    ///
    /// 2026-12-09 加的：执行 agent 会自动解封「界面元素定位失败」的账号。
    /// 这是**自动改动账号状态**的动作，如果面板上看不出来，
    /// 人就不知道「这个号怎么自己从 blocked 变回 idle 了」。
    ///
    /// 自动做的事必须留痕，否则系统行为会变得无法解释。
    #[test]
    fn page_shows_agent_actions() {
        // agent 的事件走通用事件表（kind = agent.unblocked 等），
        // 面板的事件区按 kind 原样显示，不需要额外区块。
        // 但必须保证事件区真的把 kind 打出来 —— 否则只看到一堆时间戳。
        let src = include_str!("panel.rs");
        assert!(
            src.contains("esc(e.kind)"),
            "事件表必须显示 kind。执行 agent 的动作（agent.unblocked 等）\
             全靠这个字段区分，不显示的话面板上就是一堆看不懂的时间戳"
        );
        // agent 模块必须真的把事件写进库
        let agent_src = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agent.rs"),
        )
        .expect("读不到 agent.rs");
        for needle in [
            "\"agent.unblocked\"",
            "\"agent.needs_human\"",
            "\"agent.undecided\"",
        ] {
            assert!(
                agent_src.contains(needle),
                "agent.rs 缺少事件 {needle}：自动解封/需人工/判不出 三种结果都要留痕"
            );
        }
    }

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
        assert!(
            !PAGE.contains("expectMet ? 'failed'"),
            "未达标不该被画成任务失败"
        );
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
            "kind === 'unmet'",
            "<b>未达标</b>",
            "没达到预期",
            "没采纳提示词",
            // 服务器把同一条工作流的六个号合并成一条，面板写「daily（seq1、seq2 等 6 个号）」，
            // 不能再回头用 `a.account`——合并后它是 null，会写成「null 的 daily」
            "const whoText = a =>",
            "esc(whoText(a))",
        ] {
            assert!(PAGE.contains(needle), "面板缺少 {needle}");
        }
        assert!(
            !PAGE.contains("esc(a.account) + ' 的 '"),
            "合并后的告警不再属于某个号，别再按单个账号写这句话"
        );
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
            "kind === 'missing'",
            "<b>缺预期</b>",
            "没带 expect",
            "读得到数",
            "提示词第 7 条",
            "esc(whoText(a))",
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

    /// 严重事件的横幅必须写明**规则、账号、任务**三样。
    ///
    /// 04 §4.1 原文：「面板顶部出现红色横幅，写明**触发的规则、账号、任务**」。
    ///
    /// 2026-12-07 端到端验证 G4 时发现：横幅只拼了 `rule` 和 `detail`，
    /// 而账号与任务明明在事件里（`account` / `taskId` 都有值），却没被用上。
    /// 出事时管理员第一句要问的就是「哪个号、哪条任务」，
    /// 缺这两样只能自己去事件表里翻。
    ///
    /// 这条测试扫的是页面内联脚本 —— 顺便要保证它不会扫到自己：
    /// 断言里出现的字段名不带引号拼接，避免又一个「扫描器扫到自己」。
    #[test]
    fn banner_names_rule_account_and_task() {
        let script = PAGE
            .split_once("<script>")
            .and_then(|(_, rest)| rest.split_once("</script>"))
            .map(|(s, _)| s)
            .expect("找到内联脚本");

        // 取「bannerText 赋值」到「p_pause」之间的那一段。
        // 只截到下一个已知标识符，而不是固定字符数 —— 固定长度会截到别的代码，
        // 让断言变得看运气。
        let start = script.find("bannerText").expect("找不到横幅文本的赋值");
        let end = script[start..]
            .find("p_pause")
            .map(|i| start + i)
            .unwrap_or(script.len());
        let seg = &script[start..end];

        // 断言的是**拼接代码本身**，不是字段名存在与否：
        // 后者会被测试自己文字里的 `crit.account` 满足（这个坑已踩过四次）。
        for (needle, what) in [("' · 账号 '", "账号"), ("' · 任务 '", "任务")] {
            assert!(
                seg.contains(needle),
                "横幅里没有拼上「{what}」。\n\
                 04 §4.1 要求「写明触发的规则、账号、任务」三样 —— \
                 少了它，管理员要先翻事件表才知道是哪个{what}出的问题。\n\
                 实际段落:\n{seg}"
            );
        }
    }
}
