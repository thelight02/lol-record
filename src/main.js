const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const folder = $('#folder'), choose = $('#choose'), refresh = $('#refresh'), sessions = $('#sessions');
const body = $('tbody'), table = $('table'), empty = $('#empty'), status = $('#status'), notice = $('#notice');
const date = new Intl.DateTimeFormat('zh-CN', {year:'numeric',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',hour12:false});
const blank = () => ({folder:null, accounts:[], account:null, rows:[], notice:null});
let view = blank(), busy = false, loading = false, checking = false;
let epoch = 0, pendingRefresh = false;
const expanded = new Set();

function lock(value) {
  busy = value;
  document.querySelectorAll('.toolbar button, .list button, #sessions').forEach(el => { el.disabled = value; });
  if (!value && pendingRefresh) { pendingRefresh = false; void load(); }
}
function cell(tr, text, cls = '') {
  const el = tr.insertCell(); el.textContent = text; el.className = cls; return el;
}
function button(label, onClick, description) {
  const el = document.createElement('button'); el.textContent = label; el.onclick = onClick;
  if (description) el.setAttribute('aria-label', `${label}：${description}`);
  return el;
}
function accountLabel(a) { return `${a.label}${a.level ? ` · Lv.${a.level}` : ''}`; }
function draw(next) {
  if (next.account?.puuid !== view.account?.puuid || next.folder !== view.folder) expanded.clear();
  view = next;
  $('#account').textContent = view.accounts.length > 1 ? '已登录账号：' : view.account ? `当前账号：${accountLabel(view.account)}` : '未检测到登录账号';
  sessions.replaceChildren(...view.accounts.map(a => new Option(accountLabel(a), a.puuid)));
  sessions.value = view.account?.puuid ?? '';
  sessions.hidden = view.accounts.length < 2;
  folder.textContent = view.folder || '尚未选择录像文件夹'; folder.title = view.folder || '';
  choose.textContent = view.folder ? '更换文件夹' : '选择文件夹';
  notice.textContent = view.notice || ''; notice.hidden = !view.notice;
  $('#count').textContent = view.account && view.folder ? `${view.rows.length} 段录像 · ${view.rows.filter(r => r.summary).length} 局已匹配` : '';
  drawRows();
}
function drawRows() {
  body.replaceChildren(); table.hidden = !view.rows.length; empty.hidden = !!view.rows.length;
  empty.textContent = !view.folder ? '首次使用，请选择与英雄时刻设置中「存储管理 → 存储路径」相同的文件夹。' : !view.account ? '登录英雄联盟客户端后才能查看对局。' : '所选目录中没有该登录账号的录像。请核对英雄时刻的存储路径，并确认已录好完整对局。';
  for (const row of view.rows) {
    const tr = body.insertRow(), first = cell(tr, date.format(row.start));
    const name = document.createElement('small'); name.textContent = row.name; first.append(name);
    const s = row.summary;
    if (!s) { cell(tr,'未匹配到战绩','muted').colSpan = 5; continue; }
    cell(tr,s.champion); cell(tr,s.win ? '胜' : '负',s.win ? 'win' : 'loss');
    cell(tr,`${s.kills} / ${s.deaths} / ${s.assists}`);
    cell(tr,`${Math.floor(s.duration/60)}:${String(s.duration%60).padStart(2,'0')}`);
    const actions = cell(tr,'');
    if (s.kills + s.assists) actions.append(button('导出集锦', () => runAction(row,'export'), row.name));
    else actions.textContent = '无击杀助攻';
    if (!row.outputs.length) continue;
    const below = cell(body.insertRow(),'','exports'); below.colSpan = 6;
    const details = document.createElement('details'), summary = document.createElement('summary');
    summary.textContent = `已导出的集锦（${row.outputs.length}）`; details.append(summary); below.append(details);
    details.open = expanded.has(row.path);
    details.ontoggle = () => { if (details.isConnected) { if (details.open) expanded.add(row.path); else expanded.delete(row.path); } };
    for (const output of [...row.outputs].reverse()) {
      const line = document.createElement('div'), title = document.createElement('span');
      line.className = 'output'; title.textContent = output; title.title = output;
      line.append(title, button('打开', () => runAction(row,'open',output), output),
        button('打开所在文件夹', () => runAction(row,'folder',output), output),
        button('删除集锦', () => runAction(row,'delete',output), output));
      details.append(line);
    }
  }
}

async function runAction(row, action, name) {
  if (busy || !view.account) return;
  const context = epoch, args = {accountId:view.account.puuid, path:row.path};
  lock(true);
  status.textContent = action === 'export' ? `正在导出 ${row.name}…` : '正在处理集锦…';
  try {
    if (action === 'export') {
      const output = await invoke('export_highlight', args);
      if (context !== epoch) return;
      row.outputs = [...row.outputs.filter(n => n !== output), output];
      expanded.add(row.path); drawRows(); status.textContent = `已导出：${output}`;
    } else {
      const ok = await invoke('manage_highlight', {...args, name, action});
      if (context !== epoch) return;
      if (action === 'delete' && ok) { row.outputs = row.outputs.filter(n => n !== name); drawRows(); }
      status.textContent = !ok ? '已取消。' : action === 'delete' ? '集锦已删除，原录像已保留。' : action === 'folder' ? '已打开所在文件夹。' : '已交给默认播放器打开。';
    }
  } catch (e) { if (context === epoch) status.textContent = String(e); }
  finally { lock(false); void checkSessions(); }
}

async function load(pick = false, accountId = view.account?.puuid ?? null) {
  if (busy) return;
  loading = true; lock(true); epoch++;
  try {
    if (pick && !await invoke('choose_folder')) return; // Cancellation preserves the previous choice.
    body.replaceChildren(); table.hidden = true; empty.hidden = true; $('#count').textContent = '';
    status.textContent = '正在读取登录账号和录像…';
    draw(await invoke('list_recordings', {accountId})); status.textContent = '';
  } catch (e) { draw(blank()); status.textContent = String(e); }
  finally { loading = false; lock(false); }
}

const signature = accounts => JSON.stringify(accounts.map(a => [a.puuid,a.label,a.level]));
// Lightweight login check only; no recurring file scan or match-history request.
// Clear old rows immediately upon detecting logout, even during a long export.
async function checkSessions() {
  if (loading || checking || document.hidden) return;
  checking = true;
  const context = epoch;
  try {
    const live = await invoke('logged_accounts').catch(() => []);
    if (loading || context !== epoch || signature(live) === signature(view.accounts)) return;
    const preferred = view.account?.puuid ?? null;
    epoch++;
    draw({...blank(), folder:view.folder, accounts:live, notice:'登录状态已变化，正在更新。'});
    status.textContent = '';
    if (busy) pendingRefresh = true; else await load(false,preferred);
  } finally { checking = false; }
}
async function initVersion() {
  const link = $('#version');
  const current = await window.__TAURI__.app.getVersion().catch(() => null);
  $('#version-label').textContent = current ? `v${current}` : '版本未知';
  const check = async () => {
    try {
      const latest = await invoke('available_update');
      link.classList.toggle('has-update', Boolean(latest));
      link.title = latest ? `有新版本 v${latest}，点击查看最新发布版` : '查看最新发布版';
      link.setAttribute('aria-label', `${link.textContent}，${link.title}`);
    } catch { /* Offline or rate limited: keep the last known state and the link usable. */ }
  };
  void check();
  setInterval(check, 6 * 60 * 60 * 1000);
}

const aboutSeenKey = 'lol-record:about-seen';
async function showAbout() {
  const dialog = $('#about-dialog'), content = $('#about-readme');
  if (dialog.open) return;
  dialog.showModal();
  content.scrollTop = 0;
  if (!content.childElementCount) {
    try {
      // This HTML is generated from the bundled README, never from a network response.
      const template = document.createElement('template');
      template.innerHTML = await invoke('about_readme');
      for (const link of template.content.querySelectorAll('a')) {
        if (link.href === $('#project').href || link.href === $('#version').href) {
          link.target = '_blank'; link.rel = 'noopener noreferrer';
        } else { link.replaceWith(...link.childNodes); }
      }
      content.replaceChildren(template.content);
    } catch { content.textContent = '无法读取内置使用说明，请关闭后重试。'; return; }
  }
  // A failed read or a dialog closed before the instructions arrived is not a visit.
  if (dialog.open) {
    try { localStorage.setItem(aboutSeenKey, '1'); } catch { /* Storage is optional for manual access. */ }
  }
}

function showAboutOnFirstVisit() {
  try {
    if (localStorage.getItem(aboutSeenKey) !== '1') void showAbout();
  } catch { /* Without persistent storage, leave the dialog available from the footer. */ }
}

$('#show-about').onclick = showAbout;

choose.onclick = () => load(true);
refresh.onclick = () => load();
sessions.onchange = () => load(false,sessions.value);
window.addEventListener('focus', checkSessions);
document.addEventListener('visibilitychange', () => { if (!document.hidden) void checkSessions(); });
setInterval(checkSessions, 5000);
showAboutOnFirstVisit();
void initVersion();
load();
