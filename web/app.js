const $ = id => document.getElementById(id);
let tasks = [], view = 'all', priority = 'all', editing = null, toastTimer;
let calendarMonth = new Date(new Date().getFullYear(), new Date().getMonth(), 1);
const titles = {all:'Overview', today:'Today', upcoming:'Upcoming', done:'Completed', calendar:'Calendar'};
const subtitles = {
  all:'A clear view of everything on your plate.',
  today:'Tasks scheduled for today, plus overdue work.',
  upcoming:'A look at what is coming next.',
  done:'A record of everything you have finished.',
  calendar:'See your scheduled tasks by month.'
};
const localDate = (d = new Date()) => [d.getFullYear(), String(d.getMonth()+1).padStart(2,'0'), String(d.getDate()).padStart(2,'0')].join('-');
const offsetDate = n => { const d = new Date(); d.setDate(d.getDate()+n); return localDate(d); };
const prettyDate = s => new Intl.DateTimeFormat(undefined,{month:'short',day:'numeric',year:'numeric'}).format(new Date(s+'T12:00:00'));
const overdue = t => !t.done && t.due && t.due < localDate();
const isToday = t => !t.done && t.due === localDate();
const inView = t => view === 'all' || (view === 'today' && (isToday(t) || overdue(t))) ||
  (view === 'upcoming' && !t.done && t.due && t.due > localDate()) || (view === 'done' && t.done);

async function api(path, options = {}) {
  const res = await fetch('/api/tasks'+path, {
    ...options, headers: {'Content-Type':'application/json', ...options.headers}
  });
  const data = await res.json();
  if (!res.ok) throw new Error(data.error || 'Request failed.');
  return data;
}
function toast(message) {
  $('toast').textContent = message;
  $('toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {$('toast').hidden = true;}, 3200);
}
function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}
function taskInput(t, changes = {}) {
  return {title:t.title, notes:t.notes, priority:t.priority, due:t.due, done:t.done, recurrence:t.recurrence || 'none', ...changes};
}
async function reload() {
  tasks = await api('');
  render();
}
function render() {
  const today = localDate();
  const open = tasks.filter(t => !t.done);
  const done = tasks.length - open.length;
  const late = tasks.filter(overdue).length;
  const upcoming = open.filter(t => t.due && t.due > today).length;
  const dueToday = open.filter(isToday).length;
  const progress = tasks.length ? Math.round(done / tasks.length * 100) : 0;
  $('date-label').textContent = new Intl.DateTimeFormat(undefined,{weekday:'long',month:'long',day:'numeric'}).format(new Date());
  $('stat-open').textContent = open.length;
  $('stat-today').textContent = dueToday;
  $('stat-done').textContent = done;
  $('stat-progress').textContent = progress+'%';
  $('progress-bar').style.width = progress+'%';
  $('today-note').textContent = late ? late+' overdue' : 'On your schedule';
  for (const [key, count] of Object.entries({all:tasks.length,today:dueToday,upcoming,done})) $('count-'+key).textContent = count;
  $('page-title').textContent = titles[view];
  $('subtitle').textContent = subtitles[view];
  $('board-title').textContent = view === 'all' ? 'All tasks' : titles[view]+' tasks';
  $('board').hidden = view === 'calendar';
  $('calendar').hidden = view !== 'calendar';
  if (view === 'calendar') renderCalendar();
  document.querySelectorAll('.nav').forEach(b => {
    b.classList.toggle('active', b.dataset.view === view);
    b.setAttribute('aria-current', b.dataset.view === view ? 'page' : 'false');
  });
  document.querySelectorAll('.filter').forEach(b => {
    b.classList.toggle('selected', b.dataset.priority === priority);
    b.setAttribute('aria-pressed', String(b.dataset.priority === priority));
  });
  const query = $('search').value.trim().toLowerCase();
  const visible = tasks.filter(t => inView(t) && (priority === 'all' || t.priority === priority) &&
    (!query || (t.title+' '+t.notes).toLowerCase().includes(query)));
  const sort = $('sort').value;
  const ranks = {high:0,normal:1,low:2};
  if (sort === 'due') visible.sort((a,b) => (a.due || '9999').localeCompare(b.due || '9999') || b.id-a.id);
  if (sort === 'priority') visible.sort((a,b) => ranks[a.priority]-ranks[b.priority] || b.id-a.id);
  $('tasks').replaceChildren(...visible.map(taskRow));
  $('empty').hidden = visible.length > 0;
  const filtered = query || priority !== 'all' || view !== 'all';
  $('empty-title').textContent = filtered ? 'No matching tasks' : 'Your board is clear';
  $('empty-text').textContent = filtered ? 'Try another view or adjust your filters.' : 'Create a task to get started, or explore with sample tasks.';
  $('sample').hidden = Boolean(filtered || tasks.length);
}
function taskRow(t) {
  const card = el('article','task'+(t.done?' done':''));
  const check = el('input','task-check');
  check.type = 'checkbox'; check.checked = t.done;
  check.setAttribute('aria-label','Mark '+t.title+(t.done?' incomplete':' complete'));
  check.onchange = async () => {
    check.disabled = true;
    try {
      await api('/'+t.id,{method:'PUT',body:JSON.stringify(taskInput(t,{done:check.checked}))});
      await reload(); toast(check.checked ? (t.recurrence && t.recurrence !== 'none' ? 'Task completed · next occurrence created' : 'Task completed') : 'Task reopened');
    } catch (e) {check.checked = t.done; toast(e.message);}
    finally {check.disabled = false;}
  };
  const body = el('div','task-body');
  body.append(el('div','task-title',t.title));
  if (t.notes) body.append(el('div','task-note',t.notes));
  const meta = el('div','meta');
  meta.append(el('span','badge '+t.priority,t.priority[0].toUpperCase()+t.priority.slice(1)));
  if (t.due) meta.append(el('span',overdue(t)?'overdue':'', (overdue(t)?'Overdue · ':'Due · ')+prettyDate(t.due)));
  if (t.recurrence && t.recurrence !== 'none') meta.append(el('span','repeat-tag','↻ '+t.recurrence));
  body.append(meta);
  const edit = el('button','edit','Edit');
  edit.setAttribute('aria-label','Edit '+t.title);
  edit.onclick = () => openEditor(t);
  card.append(check,body,edit);
  return card;
}
function openEditor(t = null, due = null) {
  editing = t ? t.id : null;
  $('editor-title').textContent = t ? 'Edit task' : 'New task';
  $('title').value = t?.title || '';
  $('notes').value = t?.notes || '';
  $('priority').value = t?.priority || 'normal';
  $('due').value = t?.due || due || '';
  $('recurrence').value = t?.recurrence || 'none';
  updateRepeat();
  $('delete').hidden = !t;
  $('delete').textContent = 'Delete';
  $('form-error').textContent = '';
  $('editor').showModal();
  $('title').focus();
}
function closeEditor() { $('editor').close(); editing = null; }
$('task-form').onsubmit = async e => {
  e.preventDefault();
  const existing = tasks.find(t => t.id === editing);
  const body = {title:$('title').value,notes:$('notes').value,priority:$('priority').value,
    due:$('due').value || null,done:existing?.done || false,recurrence:$('recurrence').value};
  const submit = e.submitter;
  if (submit) submit.disabled = true;
  try {
    await api(editing === null ? '' : '/'+editing,{method:editing === null ? 'POST' : 'PUT',body:JSON.stringify(body)});
    closeEditor(); await reload(); toast('Task saved');
  } catch (err) { $('form-error').textContent = err.message; }
  finally { if (submit) submit.disabled = false; }
};
$('delete').onclick = async () => {
  if ($('delete').textContent !== 'Confirm delete') {
    $('delete').textContent = 'Confirm delete';
    $('form-error').textContent = 'Delete this task permanently? Click Confirm delete to continue.';
    return;
  }
  try {
    await api('/'+editing,{method:'DELETE'});
    closeEditor(); await reload(); toast('Task deleted');
  } catch (e) { $('form-error').textContent = e.message; }
};
$('new-task').onclick = () => openEditor();
function updateRepeat() {
  const repeats = $('recurrence').value !== 'none';
  $('due').required = repeats;
  $('repeat-hint').hidden = !repeats;
}
$('recurrence').onchange = updateRepeat;

function renderCalendar() {
  const year = calendarMonth.getFullYear(), month = calendarMonth.getMonth();
  $('month-title').textContent = new Intl.DateTimeFormat(undefined,{month:'long',year:'numeric'}).format(calendarMonth);
  const grid = $('calendar-grid');
  grid.replaceChildren();
  for (const name of ['Mon','Tue','Wed','Thu','Fri','Sat','Sun']) grid.append(el('div','weekday',name));
  const offset = (calendarMonth.getDay()+6)%7;
  const days = new Date(year,month+1,0).getDate();
  const cells = Math.ceil((offset+days)/7)*7;
  const byDate = new Map();
  for (const task of tasks) {
    if (!task.due) continue;
    if (!byDate.has(task.due)) byDate.set(task.due,[]);
    byDate.get(task.due).push(task);
  }
  for (let i=0;i<cells;i++) {
    const date = new Date(year,month,i-offset+1);
    const key = localDate(date);
    const cell = el('div','calendar-day'+(date.getMonth()!==month?' outside':'')+(key===localDate()?' current':''));
    const add = el('button','day-number',String(date.getDate()));
    add.setAttribute('aria-label','Add task on '+prettyDate(key));
    add.onclick = () => openEditor(null,key);
    cell.append(add);
    for (const t of byDate.get(key) || []) {
      const item = el('button','calendar-task '+t.priority+(t.done?' finished':''),t.title);
      item.title = t.title;
      item.onclick = () => openEditor(t);
      cell.append(item);
    }
    grid.append(cell);
  }
}
function changeMonth(offset) {
  calendarMonth = new Date(calendarMonth.getFullYear(),calendarMonth.getMonth()+offset,1);
  renderCalendar();
}
$('cal-prev').onclick = () => changeMonth(-1);
$('cal-next').onclick = () => changeMonth(1);
$('cal-today').onclick = () => {
  const now = new Date();
  calendarMonth = new Date(now.getFullYear(),now.getMonth(),1);
  renderCalendar();
};
$('close').onclick = $('cancel').onclick = closeEditor;
$('editor').addEventListener('close', () => {editing = null;});
document.querySelectorAll('.nav').forEach(b => b.onclick = () => {view = b.dataset.view; render();});
document.querySelectorAll('.filter').forEach(b => b.onclick = () => {priority = b.dataset.priority; render();});
$('search').oninput = render;
$('sort').onchange = render;
$('sample').onclick = async () => {
  $('sample').disabled = true;
  const examples = [
    {title:'Plan the week',notes:'Choose your three most important outcomes.',priority:'high',due:offsetDate(0)},
    {title:'Review project notes',notes:'Collect ideas for the next milestone.',priority:'normal',due:offsetDate(1)},
    {title:'Organize workspace',notes:'Clear out old drafts.',priority:'low',due:offsetDate(3)}
  ];
  try {
    for (const item of examples) await api('',{method:'POST',body:JSON.stringify(item)});
    await reload(); toast('Sample tasks added');
  } catch (e) { await reload().catch(() => {}); toast(e.message); }
  finally { $('sample').disabled = false; }
};
document.addEventListener('keydown', e => {
  if (e.target.closest('input,textarea,select,dialog') || e.ctrlKey || e.metaKey || e.altKey || $('editor').open) return;
  if (e.key.toLowerCase() === 'n') {e.preventDefault(); openEditor();}
  if (e.key === '/') {e.preventDefault(); $('search').focus();}
});
reload().catch(e => { $('subtitle').textContent = 'Unable to load tasks. Refresh to retry.'; toast(e.message); });
