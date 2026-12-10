<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const params = new URLSearchParams(window.location.search);
const isNoteWindow = params.get("surface") === "note";
const isReminderWindow = params.get("surface") === "reminder";
const reminderTaskId = params.get("id") ?? "";
const noteId = params.get("id") ?? "local-preview";
const title = ref("今天要完成的事情");
const body = ref("把重要的事情写下来，让思路保持清晰。\n\n• 完成产品方案\n• 验证桌面窗口\n• 整理开发任务");
const saved = ref(true);
const pinned = ref(true);
const compact = ref(false);
const activeNav = ref("overview");
type TaskItem = {id:string;title:string;description:string;status:string;priority:number;due_at:number|null;completed_at:number|null;created_at:number;updated_at:number};
const tasks = ref<TaskItem[]>([]);
const newTaskTitle = ref("");
const newTaskDue = ref("");
const newTaskLead = ref(0);
const reminderNotice = ref("");
const reminderTaskTitle = ref("正在加载任务…");
const dashboardStats = ref({total:0,pending:0,due_soon:0,overdue:0,completed_this_week:0});
let unlistenReminder: (() => void) | undefined;
let unlistenNavigateTask: (() => void) | undefined;
const selectedTaskId = ref("");
const taskView = ref<"list" | "board">("list");
const calendarDate = ref(new Date());
const completed = computed(() => tasks.value.filter((task) => task.status === "completed").length);
const completionRate = computed(() => tasks.value.length ? Math.round(completed.value / tasks.value.length * 100) : 0);
const overdueTasks = computed(() => tasks.value.filter((task) => (task.status === "todo" || task.status === "in_progress") && task.due_at !== null && task.due_at < Date.now() / 1000));
const averageCompletionHours = computed(() => {
  const done = tasks.value.filter((task) => task.status === "completed" && task.completed_at !== null);
  if (!done.length) return 0;
  return Math.round(done.reduce((sum, task) => sum + Math.max(0, (task.completed_at! - task.created_at) / 3600), 0) / done.length);
});
const calendarTitle = computed(() => new Intl.DateTimeFormat("zh-CN", {year:"numeric",month:"long"}).format(calendarDate.value));
const weekLabels = ["一","二","三","四","五","六","日"];
const calendarDays = computed(() => {
  const first = new Date(calendarDate.value.getFullYear(), calendarDate.value.getMonth(), 1);
  const start = new Date(first);
  start.setDate(1 - ((first.getDay() + 6) % 7));
  return Array.from({length:42}, (_, index) => {
    const date = new Date(start);
    date.setDate(start.getDate() + index);
    const key = date.toDateString();
    return {
      date, key, inMonth: date.getMonth() === first.getMonth(),
      tasks: tasks.value.filter((task) => task.due_at !== null && new Date(task.due_at * 1000).toDateString() === key)
    };
  });
});
const weeklyTrend = computed(() => Array.from({length:7}, (_, index) => {
  const date = new Date();
  date.setHours(0,0,0,0);
  date.setDate(date.getDate() - 6 + index);
  const start = Math.floor(date.getTime()/1000);
  const end = start + 86400;
  return {label: new Intl.DateTimeFormat("zh-CN",{weekday:"short"}).format(date), count: tasks.value.filter((task) => task.completed_at !== null && task.completed_at >= start && task.completed_at < end).length};
}));
const maxWeeklyCount = computed(() => Math.max(1, ...weeklyTrend.value.map((item) => item.count)));
const boardColumns = computed(() => [
  {id:"todo",title:"待办",items:tasks.value.filter((task)=>task.status==="todo")},
  {id:"in_progress",title:"进行中",items:tasks.value.filter((task)=>task.status==="in_progress")},
  {id:"completed",title:"已完成",items:tasks.value.filter((task)=>task.status==="completed")}
]);
const notes = ref<Array<{id:string;title:string;content:string;updated_at:number}>>([]);
const noteSearch = ref("");
const filteredNotes = computed(() => notes.value.filter((note) => (note.title + " " + note.content).toLowerCase().includes(noteSearch.value.toLowerCase())));
let saveTimer: number | undefined;

async function loadNotes() {
  try { notes.value = await invoke("list_notes"); }
  catch (error) { console.warn("Notes are loaded from SQLite in the Tauri desktop runtime", error); }
}
async function createNote() {
  try {
    await invoke("create_note_window", { noteId: crypto.randomUUID() });
    await loadNotes();
  } catch (error) { console.error(error); window.alert("请在 Tauri 桌面模式中运行以创建原生便签窗口。"); }
}
async function openNoteWindow(id: string) {
  try { await invoke("create_note_window", { noteId: id }); }
  catch (error) { console.error("Unable to open note window", error); }
}
async function closeReminder() {
  try { await invoke("close_current_window"); } catch (error) { console.error(error); }
}
async function openReminderTask() {
  try { await invoke("open_task_from_reminder", { taskId: reminderTaskId }); await closeReminder(); }
  catch (error) { console.error("Unable to open reminded task", error); }
}
async function completeReminderTask() {
  try { await invoke("update_task_status", { id: reminderTaskId, status: "completed" }); await closeReminder(); }
  catch (error) { console.error("Unable to complete reminded task", error); }
}
async function togglePin() {
  pinned.value = !pinned.value;
  try { await invoke("set_current_window_pin", { pinned: pinned.value }); }
  catch (error) { console.warn("Pin preview only", error); }
}
async function hideCurrent() {
  try { await invoke("hide_current_window"); } catch { window.close(); }
}
async function loadTasks() {
  try { tasks.value = await invoke<TaskItem[]>("list_tasks"); }
  catch (error) { console.warn("Tasks are loaded from SQLite in the Tauri desktop runtime", error); }
}
async function loadDashboardStats() {
  try { dashboardStats.value = await invoke("get_dashboard_stats"); }
  catch (error) { console.warn("Dashboard metrics are available in the Tauri desktop runtime", error); }
}
async function createTask() {
  const cleanTitle = newTaskTitle.value.trim();
  if (!cleanTitle) return;
  try {
    const dueAt = newTaskDue.value ? Math.floor(new Date(newTaskDue.value).getTime() / 1000) : null;
    const taskId = await invoke<string>("create_task", { title: cleanTitle, description: "", dueAt, priority: 2, noteId: null });
    if (dueAt !== null) {
      await invoke("create_reminder", { taskId, dueAt, leadMinutes: newTaskLead.value });
    }
    newTaskTitle.value = "";
    newTaskDue.value = "";
    newTaskLead.value = 0;
    await loadTasks();
    await loadDashboardStats();
  } catch (error) { console.error("Unable to create task or reminder", error); }
}
async function toggleTask(id: string) {
  const task = tasks.value.find((item) => item.id === id);
  if (!task) return;
  const status = task.status === "completed" ? "todo" : "completed";
  try { await invoke("update_task_status", { id, status }); await loadTasks(); await loadDashboardStats(); }
  catch (error) { console.error("Unable to update task", error); }
}
function formatDue(timestamp: number | null) {
  if (!timestamp) return "未设置截止时间";
  return new Date(timestamp * 1000).toLocaleString();
}
function changeMonth(delta: number) {
  calendarDate.value = new Date(calendarDate.value.getFullYear(), calendarDate.value.getMonth() + delta, 1);
}
function selectCalendarTask(id: string) {
  selectedTaskId.value = id;
  activeNav.value = "tasks";
  taskView.value = "list";
}
async function persistNote() {
  try {
    await invoke("save_note", { id: noteId, title: title.value, content: body.value });
    saved.value = true;
  } catch (error) {
    console.warn("Note persistence is available in the Tauri desktop runtime", error);
  }
}
function markEditing() {
  saved.value = false;
  if (saveTimer !== undefined) window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => { void persistNote(); }, 450);
}
onMounted(async () => {
  document.body.dataset.surface = isNoteWindow ? "note" : isReminderWindow ? "reminder" : "manager";
  if (isReminderWindow) {
    try {
      const task = await invoke<TaskItem>("get_task", { id: reminderTaskId });
      reminderTaskTitle.value = task.title;
    } catch (error) { reminderTaskTitle.value = "任务可能已删除或完成"; console.warn(error); }
  }
  if (!isNoteWindow && !isReminderWindow) {
    await loadNotes();
    await loadTasks();
    await loadDashboardStats();
    try {
      unlistenReminder = await listen<{title:string;task_id:string}>("reminder-fired", (event) => {
        reminderNotice.value = event.payload.title;
      });
      unlistenNavigateTask = await listen<string>("navigate-task", (event) => {
        selectedTaskId.value = event.payload;
        activeNav.value = "tasks";
      });
    } catch (error) { console.warn("Reminder event listener unavailable in browser preview", error); }
  }
  if (isNoteWindow) {
    try {
      const records = await invoke<Array<{id:string;title:string;content:string}>>("list_notes");
      const record = records.find((item) => item.id === noteId);
      if (record) { title.value = record.title; body.value = record.content; }
    } catch (error) { console.warn("Note loading is available in the Tauri desktop runtime", error); }
  }
});
watch(activeNav, (view) => { if (view === "notes") void loadNotes(); });
onBeforeUnmount(() => { if (saveTimer !== undefined) window.clearTimeout(saveTimer); unlistenReminder?.(); unlistenNavigateTask?.(); });
</script>

<template>
  <main v-if="isReminderWindow" class="reminder-popup"><div class="reminder-popup-card"><div class="reminder-popup-brand"><span>◷</span> TICK NOTE · REMINDER</div><h1>该处理这件事了</h1><p>{{reminderTaskTitle}}</p><div class="reminder-popup-actions"><button class="reminder-dismiss" @click="closeReminder">知道了</button><button class="reminder-complete" @click="completeReminderTask">标记完成</button><button class="primary-button" @click="openReminderTask">打开任务</button></div></div></main>

  <main v-else-if="isNoteWindow" class="note-shell" :class="{ compact }">
    <header class="note-toolbar" data-tauri-drag-region>
      <div class="brand-mark small"><span></span></div><span class="eyebrow">TICK NOTE</span><div class="toolbar-spacer"></div>
      <button class="icon-button" title="切换置顶" @click="togglePin">{{ pinned ? "◆" : "◇" }}</button>
      <button class="icon-button" title="迷你模式" @click="compact = !compact">↕</button>
      <button class="icon-button" title="隐藏便签" @click="hideCurrent">×</button>
    </header>
    <section class="note-content">
      <input v-model="title" class="note-title" aria-label="便签标题" @input="markEditing"/>
      <textarea v-if="!compact" v-model="body" class="note-editor" aria-label="便签内容" @input="markEditing"></textarea>
      <div v-if="!compact" class="note-footer"><span class="save-state"><i :class="{ saved }"></i>{{ saved ? "已保存" : "正在保存…" }}</span><span class="note-id">{{ noteId.slice(0,8) }}</span></div>
    </section>
  </main>

  <main v-else class="manager-shell">
    <aside class="sidebar">
      <div class="brand-lockup"><div class="brand-mark"><span></span></div><div><strong>Tick Note</strong><small>轻量事务管理</small></div></div>
      <button class="create-button" @click="createNote"><span>＋</span> 新建桌面便签</button>
      <div class="nav-label">工作空间</div>
      <nav class="main-nav">
        <button :class="{active:activeNav==='overview'}" @click="activeNav='overview'"><span>▦</span> 总览</button>
        <button :class="{active:activeNav==='notes'}" @click="activeNav='notes'"><span>▤</span> 我的便签</button>
        <button :class="{active:activeNav==='tasks'}" @click="activeNav='tasks'"><span>☷</span> 任务中心</button>
        <button :class="{active:activeNav==='calendar'}" @click="activeNav='calendar'"><span>▦</span> 日历视图</button>
        <button :class="{active:activeNav==='analytics'}" @click="activeNav='analytics'"><span>⌁</span> 统计分析</button>
      </nav>
      <div class="nav-label category-label">分类</div>
      <div class="category-item"><i class="dot blue"></i> 工作项目</div>
      <div class="category-item"><i class="dot green"></i> 个人生活</div>
      <div class="category-item"><i class="dot purple"></i> 学习计划</div>
      <div class="sidebar-bottom"><span class="avatar">TN</span><div><strong>本地工作区</strong><small>数据保存在此设备</small></div><button class="icon-button">⚙</button></div>
    </aside>
    <section class="workspace">
      <header class="topbar"><div class="breadcrumb">工作空间 <span>/</span> {{ activeNav==='overview'?'总览':activeNav==='notes'?'我的便签':activeNav==='tasks'?'任务中心':activeNav==='calendar'?'日历视图':'统计分析' }}</div><div class="top-actions"><button class="search-button">⌕ <span>搜索便签和任务</span><kbd>Ctrl K</kbd></button><button class="icon-button">◐</button><button class="icon-button">⋯</button></div></header>
      <div class="page-content">
        <div v-if="reminderNotice" class="reminder-banner"><span>◷</span><div><strong>任务提醒</strong><small>{{reminderNotice}}</small></div><button @click="reminderNotice=''">×</button></div>
        <template v-if="activeNav==='overview'">
          <div class="page-heading"><div><div class="date-label">PERSONAL WORKSPACE</div><h1>早上好，今天也加油。</h1><p>把注意力留给真正重要的事情。</p></div><button class="primary-button" @click="createNote">＋ 新建便签</button></div>
          <div class="stats-grid">
            <article class="stat-card"><div class="stat-top"><span>待完成任务</span><i class="stat-icon blue-bg">☷</i></div><strong>{{dashboardStats.pending}}</strong><small>还有事项等待处理</small></article>
            <article class="stat-card"><div class="stat-top"><span>即将到期</span><i class="stat-icon amber-bg">◷</i></div><strong>{{dashboardStats.due_soon}}</strong><small>未来 24 小时内</small></article>
            <article class="stat-card"><div class="stat-top"><span>已逾期</span><i class="stat-icon rose-bg">!</i></div><strong>{{dashboardStats.overdue}}</strong><small>建议优先检查</small></article>
            <article class="stat-card"><div class="stat-top"><span>本周已完成</span><i class="stat-icon green-bg">✓</i></div><strong>{{dashboardStats.completed_this_week}}</strong><small>持续保持好节奏</small></article>
          </div>
          <div class="content-grid">
            <article class="panel task-panel"><div class="panel-heading"><div><h2>今日任务</h2><p>今天值得优先处理的事项</p></div><button class="text-button" @click="activeNav='tasks'">查看全部 →</button></div>
              <div class="task-progress"><div><strong>{{completed}} / {{tasks.length}}</strong><span>已完成</span></div><div class="progress-track"><i :style="{width:(completed/tasks.length*100)+'%'}"></i></div></div>
              <label v-for="task in tasks.slice(0, 4)" :key="task.id" class="task-row"><input type="checkbox" :checked="task.status==='completed'" @change="toggleTask(task.id)"/><span class="task-text" :class="{done:task.status==='completed'}">{{task.title}}</span><time>{{formatDue(task.due_at)}}</time></label>
            </article>
            <article class="panel trend-panel"><div class="panel-heading"><div><h2>本周完成趋势</h2><p>任务完成数量</p></div><button class="select-pill">本周⌄</button></div><div class="chart-placeholder"><div v-for="(height,index) in [32,54,42,72,48,88,62]" :key="index" class="bar-column"><i :style="{height:height+'%'}"></i><small>{{['一','二','三','四','五','六','日'][index]}}</small></div></div></article>
          </div>
          <article class="panel quick-panel"><div class="panel-heading"><div><h2>最近便签</h2><p>继续上次的记录</p></div><button class="text-button" @click="activeNav='notes'">全部便签 →</button></div><div class="note-cards"><div class="mini-note cream"><span>工作计划</span><strong>本周重点工作与里程碑整理</strong><small>今天 09:20 更新</small></div><div class="mini-note mint"><span>灵感记录</span><strong>把桌面体验做得更轻、更自然</strong><small>昨天 18:42 更新</small></div><div class="mini-note lilac"><span>学习清单</span><strong>Rust 所有权与异步任务</strong><small>昨天 15:10 更新</small></div></div></article>
        </template>
        <template v-else-if="activeNav==='notes'">
          <div class="page-heading"><div><div class="date-label">YOUR PERSONAL NOTES</div><h1>我的便签</h1><p>所有桌面便签都在这里集中管理。</p></div><button class="primary-button" @click="createNote">＋ 新建便签</button></div>
          <div class="notes-toolbar"><input v-model="noteSearch" class="notes-search" placeholder="搜索便签标题或内容…" /><span>{{ filteredNotes.length }} 张便签</span></div>
          <div v-if="filteredNotes.length" class="managed-note-grid"><button v-for="note in filteredNotes" :key="note.id" class="managed-note" @click="openNoteWindow(note.id)"><strong>{{ note.title || "未命名便签" }}</strong><p>{{ note.content || "暂无内容" }}</p><small>更新于 {{ new Date(note.updated_at * 1000).toLocaleString() }}</small></button></div>
          <article v-else class="panel placeholder-panel"><div class="placeholder-icon">▤</div><h2>{{ noteSearch ? "没有找到匹配的便签" : "还没有便签" }}</h2><p>{{ noteSearch ? "尝试更换搜索关键词。" : "创建第一张桌面便签，随时记录灵感和任务。" }}</p><button class="primary-button" @click="createNote">创建第一张便签</button></article>
        </template>
        <template v-else-if="activeNav==='tasks'">
          <div class="page-heading"><div><div class="date-label">TASK MANAGEMENT</div><h1>任务中心</h1><p>记录要做的事，持续跟踪完成进度。</p></div><div class="view-switch"><button :class="{active:taskView==='list'}" @click="taskView='list'">列表</button><button :class="{active:taskView==='board'}" @click="taskView='board'">看板</button></div></div>
          <form class="task-create-form" @submit.prevent="createTask"><input v-model="newTaskTitle" placeholder="添加一个新任务…" maxlength="240"/><input v-model="newTaskDue" type="datetime-local" aria-label="截止时间"/><select v-model.number="newTaskLead" aria-label="提前提醒"><option :value="0">到期提醒</option><option :value="5">提前 5 分钟</option><option :value="15">提前 15 分钟</option><option :value="30">提前 30 分钟</option><option :value="60">提前 1 小时</option><option :value="1440">提前 1 天</option></select><button class="primary-button" type="submit">添加任务</button></form>
          <article v-if="taskView==='list'" class="panel task-list-panel"><div class="panel-heading"><div><h2>全部任务</h2><p>{{tasks.length}} 项任务 · {{completed}} 项已完成</p></div></div>
            <div v-if="tasks.length"><label v-for="task in tasks" :key="task.id" class="task-row" :class="{selected: selectedTaskId===task.id}"><input type="checkbox" :checked="task.status==='completed'" @change="toggleTask(task.id)"/><span class="task-text" :class="{done:task.status==='completed'}">{{task.title}}</span><span class="priority-pill">P{{task.priority}}</span><time>{{formatDue(task.due_at)}}</time></label></div>
            <div v-else class="empty-tasks">还没有任务，先添加一件要做的事吧。</div>
          </article>
          <div v-else class="board-grid"><section v-for="column in boardColumns" :key="column.id" class="board-column"><div class="board-column-heading"><strong>{{column.title}}</strong><span>{{column.items.length}}</span></div><article v-for="task in column.items" :key="task.id" class="board-task" :class="{selected:selectedTaskId===task.id}"><strong>{{task.title}}</strong><small>{{formatDue(task.due_at)}}</small><label><input type="checkbox" :checked="task.status==='completed'" @change="toggleTask(task.id)"/> 标记完成</label></article></section></div>
        </template>
        <template v-else-if="activeNav==='calendar'">
          <div class="page-heading"><div><div class="date-label">DEADLINE CALENDAR</div><h1>日历视图</h1><p>按截止日期查看任务安排。</p></div><div class="calendar-month-nav"><button @click="changeMonth(-1)">‹</button><strong>{{calendarTitle}}</strong><button @click="changeMonth(1)">›</button><button class="today-button" @click="calendarDate=new Date()">今天</button></div></div>
          <div class="calendar-grid"><div v-for="day in weekLabels" :key="day" class="calendar-weekday">{{day}}</div><section v-for="day in calendarDays" :key="day.key" class="calendar-day" :class="{muted:!day.inMonth,today:day.key===new Date().toDateString()}"><span class="calendar-day-number">{{day.date.getDate()}}</span><button v-for="task in day.tasks.slice(0,3)" :key="task.id" class="calendar-task" @click="selectCalendarTask(task.id)">{{task.title}}</button><small v-if="day.tasks.length>3">还有 {{day.tasks.length-3}} 项</small></section></div>
        </template>
        <template v-else-if="activeNav==='analytics'">
          <div class="page-heading"><div><div class="date-label">PERSONAL PRODUCTIVITY</div><h1>统计分析</h1><p>通过任务完成情况了解自己的节奏。</p></div></div>
          <div class="analytics-cards"><article class="stat-card"><span>任务总数</span><strong>{{tasks.length}}</strong><small>当前未归档任务</small></article><article class="stat-card"><span>完成率</span><strong>{{completionRate}}%</strong><small>{{completed}} 项已完成</small></article><article class="stat-card"><span>当前逾期</span><strong>{{overdueTasks.length}}</strong><small>需要关注的任务</small></article><article class="stat-card"><span>平均完成耗时</span><strong>{{averageCompletionHours}}h</strong><small>从创建到完成</small></article></div>
          <article class="panel analytics-trend"><div class="panel-heading"><div><h2>近 7 天完成趋势</h2><p>按任务完成时间统计</p></div></div><div class="analytics-bars"><div v-for="point in weeklyTrend" :key="point.label" class="analytics-bar"><strong>{{point.count}}</strong><i :style="{height:Math.max(5,point.count/maxWeeklyCount*100)+'%'}"></i><small>{{point.label}}</small></div></div></article>
          <article class="panel analytics-summary"><h2>任务状态分布</h2><div v-for="column in boardColumns" :key="column.id" class="distribution-row"><span>{{column.title}}</span><div><i :style="{width:(tasks.length?column.items.length/tasks.length*100:0)+'%'}"></i></div><strong>{{column.items.length}}</strong></div></article>
        </template>
        <template v-else>
          <div class="page-heading"><div><div class="date-label">TICK NOTE WORKSPACE</div><h1>{{activeNav==='notes'?'我的便签':activeNav==='tasks'?'任务中心':activeNav==='calendar'?'日历视图':'统计分析'}}</h1><p>此页面正在按产品规格逐步实现。</p></div><button class="primary-button" @click="createNote">＋ 新建便签</button></div>
          <article class="panel placeholder-panel"><div class="placeholder-icon">✦</div><h2>正在搭建 {{activeNav==='notes'?'便签管理':activeNav==='tasks'?'任务管理':activeNav==='calendar'?'日历':'统计分析'}} 模块</h2><p>当前为工程原型页面，后续里程碑会接入 SQLite 真实数据和完整交互。</p></article>
        </template>
      </div>
    </section>
  </main>
</template>
