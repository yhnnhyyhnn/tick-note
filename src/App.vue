<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getAnalyticsBounds, getAnalyticsMetrics, getHistoricalAnalyticsDays } from "./analytics";
import { sortTasks, type TaskSortDirection, type TaskSortField } from "./taskSorting";
import { getBackupRestoreStatus, type BackupRestoreResult } from "./backupRestoreStatus";
import { SerializedNoteSaveQueue } from "./noteSaveQueue";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";

const params = new URLSearchParams(window.location.search);
const isNoteWindow = params.get("surface") === "note";
const isReminderWindow = params.get("surface") === "reminder";
const reminderTaskId = params.get("id") ?? "";
const reminderExecutionId = params.get("execution_id") ?? "";
const reminderSnoozeError = ref("");
const noteId = params.get("id") ?? "local-preview";
const noteTheme = ref("cream");
const noteOpacity = ref(0.94);
const noteFontSize = ref(14);
const noteTasks = ref<TaskItem[]>([]);
const newNoteTaskTitle = ref("");
const noteThemes = [
  {id:"cream",color:"#F4EEDC",label:"奶油白"},
  {id:"mint",color:"#E2EFE8",label:"薄荷绿"},
  {id:"blue",color:"#E4EBF5",label:"雾霾蓝"},
  {id:"lilac",color:"#EEE7F5",label:"淡雅紫"},
  {id:"coral",color:"#F5E5E2",label:"浅珊瑚"},
  {id:"dark",color:"#30343B",label:"深空灰"}
];
const noteBackground = computed(() => {
  const colors:Record<string,[number,number,number]> = {cream:[244,238,220],mint:[226,239,232],blue:[228,235,245],lilac:[238,231,245],coral:[245,229,226],dark:[48,52,59]};
  const [r,g,b] = colors[noteTheme.value] ?? colors.cream;
  return `rgba(${r},${g},${b},${noteOpacity.value})`;
});
const noteTextColor = computed(() => noteTheme.value === "dark" ? "#F1F3F5" : "#424a59");
const title = ref("今天要完成的事情");
const body = ref("把重要的事情写下来，让思路保持清晰。\n\n• 完成产品方案\n• 验证桌面窗口\n• 整理开发任务");
const saved = ref(true);
const refreshing = ref(isNoteWindow);
const refreshError = ref("");
const pinned = ref(true);
const compact = ref(false);
const activeNav = ref("overview");
type TaskItem = {id:string;title:string;description:string;status:string;priority:number;category_id:string|null;due_at:number|null;completed_at:number|null;created_at:number;updated_at:number};
const tasks = ref<TaskItem[]>([]);
const deletedTasks = ref<TaskItem[]>([]);
type NoteListItem = {id:string;title:string;content:string;updated_at:number};
type ManagedNote = NoteListItem & {category_id:string|null;category_name:string|null;category_color:string|null;tag_ids:string[]};
type NoteTagLink = {note_id:string;id:string;name:string;color:string};
const deletedNotes = ref<NoteListItem[]>([]);
const trashTab = ref<"tasks" | "notes">("tasks");
const newTaskTitle = ref("");
const newTaskError = ref("");
const newTaskDue = ref("");
const newTaskLead = ref(0);
const newTaskRecurrence = ref("none");
const newTaskCategory = ref("");
const categories = ref<Array<{id:string;name:string;color:string;sort_order:number}>>([]);
const newCategoryName = ref("");
type TagItem = {id:string;name:string;color:string};
type TaskTagLink = {task_id:string;id:string;name:string;color:string};
const tags = ref<TagItem[]>([]);
const taskTagLinks = ref<TaskTagLink[]>([]);
const newTagName = ref("");
const editingTagId = ref("");
const editingTagName = ref("");
const editTaskTagIds = ref<string[]>([]);
const reminderNotice = ref("");
const reminderTaskTitle = ref("正在加载任务…");
const dashboardStats = ref({total:0,pending:0,due_soon:0,overdue:0,completed_this_week:0});
let unlistenReminder: (() => void) | undefined;
let unlistenNavigateTask: (() => void) | undefined;
let unlistenNavigateSettings: (() => void) | undefined;
let unlistenReminderStatus: (() => void) | undefined;
let unlistenNoteRefreshFailure: (() => void) | undefined;
let unlistenNoteRefresh: (() => void) | undefined;
let unlistenNoteHide: (() => void) | undefined;
const selectedTaskId = ref("");
const editingTaskId = ref("");
const editTaskTitle = ref("");
const editTaskDescription = ref("");
const editTaskStatus = ref("todo");
const editTaskPriority = ref(2);
const editTaskCategory = ref("");
const editTaskDue = ref("");
const taskEditError = ref("");
function toLocalDateTimeInput(timestamp: number | null) {
  if (timestamp === null) return "";
  const date = new Date(timestamp * 1000);
  const local = new Date(date.getTime() - date.getTimezoneOffset() * 60000);
  return local.toISOString().slice(0, 16);
}
function editTask(task: TaskItem) {
  editingTaskId.value = task.id;
  editTaskTitle.value = task.title;
  editTaskDescription.value = task.description;
  editTaskStatus.value = task.status;
  editTaskPriority.value = task.priority;
  editTaskCategory.value = task.category_id ?? "";
  editTaskDue.value = toLocalDateTimeInput(task.due_at);
  editTaskTagIds.value = taskTagLinks.value.filter(link => link.task_id === task.id).map(link => link.id);
  taskEditError.value = "";
}
function cancelTaskEdit() {
  editingTaskId.value = "";
  taskEditError.value = "";
}
async function saveTaskEdit() {
  const cleanTitle = editTaskTitle.value.trim();
  if (!editingTaskId.value || !cleanTitle) {
    taskEditError.value = "任务标题不能为空。";
    return;
  }
  try {
    const dueAt = editTaskDue.value ? Math.floor(new Date(editTaskDue.value).getTime() / 1000) : null;
    await invoke("update_task_details", {
      id: editingTaskId.value, title: cleanTitle, description: editTaskDescription.value,
      status: editTaskStatus.value, priority: editTaskPriority.value,
      categoryId: editTaskCategory.value || null, dueAt, tagIds: editTaskTagIds.value
    });
    editingTaskId.value = "";
    taskEditError.value = "";
    await Promise.all([loadTasks(), loadTaskTagLinks(), loadDashboardStats()]);
  } catch (error) {
    taskEditError.value = "保存失败：" + String(error);
  }
}

const taskView = ref<"list" | "board">("list");
const taskSearch = ref("");
const taskStatusFilter = ref("all");
const taskSortField = ref<TaskSortField>("due_at");
const taskSortDirection = ref<TaskSortDirection>("asc");
const filteredTasks = computed(() => {
  const query = taskSearch.value.trim().toLocaleLowerCase();
  const matching = tasks.value.filter((task) => {
    const matchesText = !query || (task.title + " " + task.description).toLocaleLowerCase().includes(query);
    const matchesStatus = taskStatusFilter.value === "all" || task.status === taskStatusFilter.value;
    return matchesText && matchesStatus;
  });
  return sortTasks(matching, taskSortField.value, taskSortDirection.value);
});
type ReminderItem = {id:string;task_id:string;task_title:string;next_fire_at:number|null;trigger_at:number;lead_minutes:number|null;recurrence_rule:string|null;is_enabled:boolean;last_delivery_status:string|null;delivery_attempts:number|null;last_delivery_error:string|null};
const reminders = ref<ReminderItem[]>([]);
const editingReminderId = ref("");
const editReminderDue = ref("");
const editReminderLead = ref(0);
const editReminderRecurrence = ref("none");
const calendarDate = ref(new Date());
const autostartEnabled = ref(false);
const autostartError = ref("");
type GlobalShortcutSettings = { openManager: string; newNote: string };
const defaultGlobalShortcuts: GlobalShortcutSettings = {
  openManager: "control+alt+KeyN",
  newNote: "shift+control+alt+KeyN"
};
const globalShortcuts = ref<GlobalShortcutSettings>({...defaultGlobalShortcuts});
const appliedGlobalShortcuts = ref<GlobalShortcutSettings>({...defaultGlobalShortcuts});
const shortcutError = ref("");
const shortcutSaving = ref(false);
const recordingShortcut = ref<keyof GlobalShortcutSettings | null>(null);
const backupStatus = ref("");
const completed = computed(() => tasks.value.filter((task) => task.status === "completed").length);
const todayTaskWindow = computed(() => {
  const start = new Date();
  start.setHours(0, 0, 0, 0);
  const end = new Date(start);
  end.setDate(end.getDate() + 1);
  return { start: Math.floor(start.getTime() / 1000), end: Math.floor(end.getTime() / 1000) };
});
const todayTasks = computed(() => {
  const { start, end } = todayTaskWindow.value;
  return tasks.value
    .filter(task => task.due_at !== null && task.due_at >= start && task.due_at < end && task.status !== "cancelled")
    .sort((a, b) => (a.due_at ?? 0) - (b.due_at ?? 0));
});
const todayCompleted = computed(() => todayTasks.value.filter(task => task.status === "completed").length);
const todayProgress = computed(() => todayTasks.value.length
  ? Math.round(todayCompleted.value / todayTasks.value.length * 100)
  : 0);
const completionEligibleCount = computed(() => tasks.value.filter((task) => task.status !== "cancelled").length);
const completionRate = computed(() => completionEligibleCount.value
  ? Math.round(completed.value / completionEligibleCount.value * 100)
  : 0);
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
type HistoricalTrendPoint = {
  label: string;
  count: number | null;
  overdueCount: number | null;
  isPartial: boolean;
};
const historicalTrend = ref<HistoricalTrendPoint[]>([]);
const historyTrackingStartedAt = ref(0);
async function loadHistoricalAnalytics() {
  const days = getHistoricalAnalyticsDays(new Date(), 7);
  try {
    const result = await invoke<{
      tracking_started_at: number;
      points: {start:number;end:number;completed_count:number|null;overdue_count:number|null;is_partial:boolean}[];
    }>("get_historical_task_analytics", {
      days: days.map(({start,end}) => ({start,end}))
    });
    historyTrackingStartedAt.value = result.tracking_started_at;
    historicalTrend.value = result.points.map((point, index) => ({
      label: days[index].label + (point.is_partial ? "（部分）" : ""),
      count: point.completed_count,
      overdueCount: point.overdue_count,
      isPartial: point.is_partial
    }));
  } catch (error) {
    console.warn("Historical analytics are available after the task-history migration", error);
    historicalTrend.value = [];
    historyTrackingStartedAt.value = 0;
  }
}
const weeklyTrend = computed(() => historicalTrend.value.map(point => ({
  label: point.label,
  count: point.count ?? 0,
  displayCount: point.count === null ? "—" : String(point.count),
  overdueCount: point.overdueCount,
  tracked: point.count !== null,
  isPartial: point.isPartial
})));
const maxWeeklyCount = computed(() => Math.max(1, ...weeklyTrend.value.filter(item => item.tracked).map(item => item.count)));
type AnalyticsRange = "day" | "week" | "month" | "custom";
const analyticsRange = ref<AnalyticsRange>("month");
function toDateInputValue(date: Date) {
  const local = new Date(date.getTime() - date.getTimezoneOffset() * 60000);
  return local.toISOString().slice(0, 10);
}
const todayForAnalytics = new Date();
const analyticsStartDate = ref(toDateInputValue(new Date(todayForAnalytics.getFullYear(), todayForAnalytics.getMonth(), 1)));
const analyticsEndDate = ref(toDateInputValue(todayForAnalytics));
const analyticsBounds = computed(() => getAnalyticsBounds(
  analyticsRange.value,
  new Date(),
  analyticsStartDate.value,
  analyticsEndDate.value,
));
const analyticsMetrics = computed(() => getAnalyticsMetrics(
  tasks.value,
  analyticsBounds.value,
  Math.floor(Date.now() / 1000),
));
const analyticsTasks = computed(() => analyticsMetrics.value.periodTasks);
const analyticsCompleted = computed(() => analyticsMetrics.value.completedCount);
const analyticsEligible = computed(() => analyticsMetrics.value.eligibleCount);
const analyticsCompletionRate = computed(() => analyticsMetrics.value.completionRate);
const analyticsOverdue = computed(() => analyticsMetrics.value.overdueCount);
const analyticsCategoryDistribution = computed(() => [
  { id: "uncategorized", name: "未分类", count: analyticsTasks.value.filter(task => !task.category_id).length },
  ...categories.value.map(category => ({ id: category.id, name: category.name, count: analyticsTasks.value.filter(task => task.category_id === category.id).length }))
].filter(item => item.count > 0));
const analyticsPriorityDistribution = computed(() => [1,2,3,4].map(priority => ({
  id: priority, name: "P" + priority, count: analyticsTasks.value.filter(task => task.priority === priority).length
})).filter(item => item.count > 0));

const boardColumns = computed(() => [
  {id:"todo",title:"待办",items:filteredTasks.value.filter((task)=>task.status==="todo")},
  {id:"in_progress",title:"进行中",items:filteredTasks.value.filter((task)=>task.status==="in_progress")},
  {id:"completed",title:"已完成",items:filteredTasks.value.filter((task)=>task.status==="completed")},
  {id:"cancelled",title:"已取消",items:filteredTasks.value.filter((task)=>task.status==="cancelled")}
]);
const notes = ref<ManagedNote[]>([]);
const noteTagLinks = ref<NoteTagLink[]>([]);
const editingNoteOrganizationId = ref("");
const editNoteCategoryId = ref("");
const editNoteTagIds = ref<string[]>([]);
const globalSearchOpen = ref(false);
const globalSearchQuery = ref("");
const globalSearchResults = computed(() => {
  const query = globalSearchQuery.value.trim().toLocaleLowerCase();
  if (!query) return { notes: [], tasks: [] };
  const matchingNotes = notes.value.filter(note => { const metadata = [note.category_name ?? "", ...note.tag_ids.map(id => tags.value.find(tag => tag.id === id)?.name ?? "")].join(" "); return (note.title + " " + note.content + " " + metadata).toLocaleLowerCase().includes(query); }).slice(0, 8);
  const matchingTasks = tasks.value.filter(task => {
    const tagText = taskTagLinks.value.filter(link => link.task_id === task.id).map(link => link.name).join(" ");
    const categoryText = categories.value.find(category => category.id === task.category_id)?.name ?? "";
    return (task.title + " " + task.description + " " + tagText + " " + categoryText).toLocaleLowerCase().includes(query);
  }).slice(0, 8);
  return { notes: matchingNotes, tasks: matchingTasks };
});
function openGlobalSearch() {
  if (isNoteWindow || isReminderWindow) return;
  globalSearchOpen.value = true;
  globalSearchQuery.value = "";
  void Promise.all([loadNotes(), loadTasks(), loadTaskTagLinks()]);
}
function closeGlobalSearch() { globalSearchOpen.value = false; }
function chooseGlobalNote(id: string) {
  closeGlobalSearch(); activeNav.value = "notes"; void openNoteWindow(id);
}
function chooseGlobalTask(task: TaskItem) {
  closeGlobalSearch(); activeNav.value = "tasks"; taskView.value = "list"; editTask(task);
}
function handleGlobalSearchKeydown(event: KeyboardEvent) {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k" && !isNoteWindow && !isReminderWindow) {
    event.preventDefault(); openGlobalSearch();
  } else if (event.key === "Escape" && globalSearchOpen.value) closeGlobalSearch();
}
const noteSearch = ref("");
const filteredNotes = computed(() => notes.value.filter((note) => { const metadata = [note.category_name ?? "", ...note.tag_ids.map(id => tags.value.find(tag => tag.id === id)?.name ?? "")].join(" "); return (note.title + " " + note.content + " " + metadata).toLowerCase().includes(noteSearch.value.toLowerCase()); }));
let saveTimer: number | undefined;
const noteSaveQueue = new SerializedNoteSaveQueue<{ id: string; title: string; content: string }>();

async function loadNotes() {
  try {
    const [items, links] = await Promise.all([
      invoke<Array<Omit<ManagedNote, "tag_ids">>>("list_notes"),
      invoke<NoteTagLink[]>("list_note_tag_links"),
    ]);
    noteTagLinks.value = links;
    notes.value = items.map(note => ({
      ...note,
      tag_ids: links.filter(link => link.note_id === note.id).map(link => link.id),
    }));
  } catch (error) { console.warn("Notes are loaded from SQLite in the Tauri desktop runtime", error); }
}
function tagsForNote(noteId: string) {
  return noteTagLinks.value.filter(link => link.note_id === noteId);
}
function beginEditNoteOrganization(note: ManagedNote) {
  editingNoteOrganizationId.value = note.id;
  editNoteCategoryId.value = note.category_id ?? "";
  editNoteTagIds.value = [...note.tag_ids];
}
function cancelEditNoteOrganization() {
  editingNoteOrganizationId.value = "";
  editNoteCategoryId.value = "";
  editNoteTagIds.value = [];
}
async function saveNoteOrganization(note: ManagedNote) {
  try {
    await invoke("update_note_organization", {
      noteId: note.id,
      categoryId: editNoteCategoryId.value || null,
      tagIds: editNoteTagIds.value,
    });
    await loadNotes();
    cancelEditNoteOrganization();
  } catch (error) {
    backupStatus.value = "便签分类/标签保存失败：" + String(error);
  }
}
async function loadDeletedNotes() {
  try { deletedNotes.value = await invoke<NoteListItem[]>("list_deleted_notes"); }
  catch (error) { backupStatus.value = "便签回收站加载失败：" + String(error); }
}
async function moveNoteToTrash(id: string) {
  if (!window.confirm("便签将移入回收站。若便签窗口仍显示，请先隐藏窗口以保存最新编辑。确定继续吗？")) return;
  try {
    await invoke("soft_delete_note", { id });
    await Promise.all([loadNotes(), loadDeletedNotes()]);
  } catch (error) { backupStatus.value = String(error); }
}
async function restoreNoteFromTrash(id: string) {
  try {
    await invoke("restore_note", { id });
    await Promise.all([loadNotes(), loadDeletedNotes()]);
  } catch (error) { backupStatus.value = "便签恢复失败：" + String(error); }
}
async function permanentlyDeleteNote(id: string) {
  if (!window.confirm("永久删除后无法恢复，便签内容和关联清单关系也会被删除。确定永久删除吗？")) return;
  try {
    await invoke("permanently_delete_note", { id });
    await loadDeletedNotes();
  } catch (error) { backupStatus.value = "便签永久删除失败：" + String(error); }
}
async function createNote() {
  try {
    await invoke("create_note_window", { noteId: crypto.randomUUID() });
    await loadNotes();
  } catch (error) {
    console.error("Unable to create desktop note window", error);
    window.alert("创建桌面便签失败：\\n" + String(error));
  }
}
async function openNoteWindow(id: string) {
  try { await invoke("create_note_window", { noteId: id }); }
  catch (error) { console.error("Unable to open note window", error); }
}
async function closeReminder() {
  try { await invoke("close_current_window"); } catch (error) { console.error(error); }
}
async function openReminderTask() {
  try {
    await invoke("open_task_from_reminder", { taskId: reminderTaskId, executionId: reminderExecutionId });
    await closeReminder();
  } catch (error) { reminderSnoozeError.value = String(error); }
}
async function completeReminderTask() {
  try {
    await invoke("complete_task_from_reminder", { taskId: reminderTaskId, executionId: reminderExecutionId });
    await closeReminder();
  } catch (error) { reminderSnoozeError.value = String(error); }
}
async function snoozeReminder(delayMinutes: number) {
  try {
    await invoke("snooze_reminder_occurrence", { executionId: reminderExecutionId, delayMinutes });
    await closeReminder();
  } catch (error) {
    reminderSnoozeError.value = String(error);
  }
}
async function togglePin() {
  const nextPinned = !pinned.value;
  try {
    await invoke("set_current_window_pin", { pinned: nextPinned });
    pinned.value = nextPinned;
  } catch (error) {
    window.alert(`便签置顶设置保存失败，状态未更改：${String(error)}`);
  }
}
async function toggleCompact() {
  const nextCompact = !compact.value;
  try {
    await invoke("set_note_display_mode", { id: noteId, displayMode: nextCompact ? "compact" : "normal" });
    compact.value = nextCompact;
  } catch (error) {
    window.alert(`便签显示模式保存失败，状态未更改：${String(error)}`);
  }
}
async function flushPendingNoteSave(): Promise<boolean> {
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer);
    saveTimer = undefined;
  }
  if (isNoteWindow && !saved.value) {
    return await persistNote();
  }
  return true;
}
function handleNoteWindowBlur() {
  if (isNoteWindow) void flushPendingNoteSave();
}
async function hideCurrent() {
  const flushed = await flushPendingNoteSave();
  if (!flushed) {
    window.alert("便签保存失败，暂未隐藏窗口。请检查后重试。");
    return;
  }
  // Cover the surface before the native hide completes. The cover stays in
  // place while hidden, so a subsequent native show cannot reveal stale Vue
  // state before the asynchronous SQLite refresh event is handled.
  refreshing.value = true;
  refreshError.value = "";
  try {
    await invoke("hide_current_window");
  } catch (error) {
    refreshing.value = false;
    window.alert(`便签隐藏失败，窗口仍保持显示。请检查后重试：${String(error)}`);
  }
}
async function loadTasks() {
  try {
    tasks.value = await invoke<TaskItem[]>("list_tasks");
    await loadHistoricalAnalytics();
  } catch (error) { console.warn("Tasks are loaded from SQLite in the Tauri desktop runtime", error); }
}
async function loadReminders() {
  try { reminders.value = await invoke<ReminderItem[]>("list_reminders"); }
  catch (error) { backupStatus.value = "提醒列表加载失败：" + String(error); }
}
async function setReminderEnabled(id: string, enabled: boolean) {
  try {
    await invoke("set_reminder_enabled", { id, enabled });
    await loadReminders();
  } catch (error) { backupStatus.value = "提醒状态更新失败：" + String(error); }
}
function editReminder(item: ReminderItem) {
  editingReminderId.value = item.id;
  editReminderDue.value = toLocalDateTimeInput(item.trigger_at);
  editReminderLead.value = item.lead_minutes ?? 0;
  editReminderRecurrence.value = item.recurrence_rule ?? "none";
  backupStatus.value = "";
}
function cancelReminderEdit() { editingReminderId.value = ""; }
async function saveReminderEdit(id: string) {
  if (!editReminderDue.value) { backupStatus.value = "请设置提醒时间。"; return; }
  const dueAt = Math.floor(new Date(editReminderDue.value).getTime() / 1000);
  if (!Number.isFinite(dueAt)) { backupStatus.value = "提醒时间格式无效。"; return; }
  try {
    await invoke("update_reminder_schedule", {
      id, dueAt, leadMinutes: editReminderLead.value,
      recurrenceRule: editReminderRecurrence.value === "none" ? null : editReminderRecurrence.value
    });
    editingReminderId.value = "";
    backupStatus.value = "提醒时间和重复规则已更新。";
    await Promise.all([loadReminders(), loadTasks(), loadDashboardStats()]);
  } catch (error) { backupStatus.value = "提醒更新失败：" + String(error); }
}
async function removeReminder(id: string) {
  if (!window.confirm("删除此提醒后，将不再触发该提醒。确定继续吗？")) return;
  try {
    await invoke("delete_reminder", { id });
    await loadReminders();
  } catch (error) { backupStatus.value = "提醒删除失败：" + String(error); }
}
async function loadDeletedTasks() {
  try { deletedTasks.value = await invoke<TaskItem[]>("list_deleted_tasks"); }
  catch (error) { backupStatus.value = "回收站加载失败：" + String(error); }
}
async function moveTaskToTrash(id: string) {
  if (!window.confirm("删除后任务会移入回收站，你可以随时恢复。确定继续吗？")) return;
  try {
    await invoke("soft_delete_task", { id });
    if (editingTaskId.value === id) cancelTaskEdit();
    await Promise.all([loadTasks(), loadDeletedTasks(), loadDashboardStats()]);
  } catch (error) { taskEditError.value = "删除失败：" + String(error); }
}
async function restoreTaskFromTrash(id: string) {
  try {
    await invoke("restore_task", { id });
    await Promise.all([loadTasks(), loadDeletedTasks(), loadDashboardStats()]);
  } catch (error) { backupStatus.value = "恢复失败：" + String(error); }
}
async function permanentlyDeleteTask(id: string) {
  if (!window.confirm("永久删除后无法恢复，关联提醒会一并删除；统计仅保留任务状态和时间记录，不保留标题、描述、标签或分类。确定永久删除吗？")) return;
  try {
    await invoke("permanently_delete_task", { id });
    await Promise.all([loadDeletedTasks(), loadHistoricalAnalytics()]);
  } catch (error) { backupStatus.value = "永久删除失败：" + String(error); }
}

async function loadCategories() {
  try { categories.value = await invoke("list_categories"); }
  catch (error) { console.warn("Categories are available in the Tauri desktop runtime", error); }
}
async function createCategory() {
  const name = newCategoryName.value.trim();
  if (!name) return;
  try { await invoke("create_category", { name, color: "#7895cf" }); newCategoryName.value = ""; await loadCategories(); }
  catch (error) { backupStatus.value = "分类创建失败：" + String(error); }
}
async function deleteCategory(id: string) {
  if (!window.confirm("删除分类不会删除任务，相关任务将变为未分类。确定删除吗？")) return;
  try { await invoke("delete_category", { id }); await Promise.all([loadCategories(), loadTasks(), loadNotes()]); }
  catch (error) { backupStatus.value = "分类删除失败：" + String(error); }
}
async function loadTags() {
  try { tags.value = await invoke<TagItem[]>("list_tags"); }
  catch (error) { backupStatus.value = "标签加载失败：" + String(error); }
}
async function loadTaskTagLinks() {
  try { taskTagLinks.value = await invoke<TaskTagLink[]>("list_task_tag_links"); }
  catch (error) { backupStatus.value = "任务标签加载失败：" + String(error); }
}
function tagsForTask(taskId: string) {
  return taskTagLinks.value.filter(link => link.task_id === taskId);
}
async function createTag() {
  const name = newTagName.value.trim();
  if (!name) return;
  try {
    await invoke("create_tag", { name, color: "#9a8bc2" });
    newTagName.value = "";
    await loadTags();
  } catch (error) { backupStatus.value = "标签创建失败：" + String(error); }
}
function beginRenameTag(tag: TagItem) {
  editingTagId.value = tag.id;
  editingTagName.value = tag.name;
}
async function saveTagRename() {
  const name = editingTagName.value.trim();
  if (!editingTagId.value || !name) return;
  try {
    await invoke("rename_tag", { id: editingTagId.value, name });
    editingTagId.value = "";
    editingTagName.value = "";
    await Promise.all([loadTags(), loadNotes()]);
  } catch (error) { backupStatus.value = "标签重命名失败：" + String(error); }
}
async function deleteTag(id: string) {
  if (!window.confirm("删除标签只会解除任务和便签与该标签的关联，不会删除任务或便签。确定继续吗？")) return;
  try {
    await invoke("delete_tag", { id });
    editTaskTagIds.value = editTaskTagIds.value.filter(tagId => tagId !== id);
    await Promise.all([loadTags(), loadTaskTagLinks(), loadNotes()]);
  } catch (error) { backupStatus.value = "标签删除失败：" + String(error); }
}
async function loadDashboardStats() {
  try { dashboardStats.value = await invoke("get_dashboard_stats"); }
  catch (error) { console.warn("Dashboard metrics are available in the Tauri desktop runtime", error); }
}
async function loadSettings() {
  try {
    autostartEnabled.value = await invoke<boolean>("get_autostart_enabled");
    autostartError.value = "";
  } catch (error) {
    autostartError.value = "无法读取开机启动状态：" + String(error);
    console.warn("Unable to read Windows autostart state", error);
  }
  try {
    const loaded = await invoke<GlobalShortcutSettings>("get_global_shortcut_settings");
    globalShortcuts.value = {...loaded};
    appliedGlobalShortcuts.value = {...loaded};
    shortcutError.value = "";
  } catch (error) {
    shortcutError.value = "读取全局快捷键失败：" + String(error);
  }
}
function formatShortcut(value: string) {
  return value.split("+").map((token) => {
    const lower = token.toLowerCase();
    if (lower === "control") return "Ctrl";
    if (lower === "shift") return "Shift";
    if (lower === "alt") return "Alt";
    if (lower === "meta") return "Win";
    if (/^key[a-z]$/i.test(token)) return token.slice(-1).toUpperCase();
    if (/^digit[0-9]$/i.test(token)) return token.slice(-1);
    if (/^numpad[0-9]$/i.test(token)) return "Num " + token.slice(-1);
    if (/^f([1-9]|1[0-2])$/i.test(token)) return token.toUpperCase();
    const names: Record<string,string> = {
      arrowup:"↑", arrowdown:"↓", arrowleft:"←", arrowright:"→",
      space:"Space", enter:"Enter", tab:"Tab", escape:"Esc",
      backspace:"Backspace", delete:"Delete", home:"Home", end:"End",
      pageup:"Page Up", pagedown:"Page Down"
    };
    return names[lower] ?? token;
  }).join(" + ");
}
function beginShortcutCapture(action: keyof GlobalShortcutSettings) {
  shortcutError.value = "";
  recordingShortcut.value = action;
}
function handleShortcutCapture(event: KeyboardEvent) {
  if (!recordingShortcut.value) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.key === "Escape") {
    recordingShortcut.value = null;
    return;
  }
  if (["Control","Alt","Shift","Meta"].includes(event.key)) return;
  const modifiers: string[] = [];
  if (event.ctrlKey) modifiers.push("Control");
  if (event.altKey) modifiers.push("Alt");
  if (event.shiftKey) modifiers.push("Shift");
  if (event.metaKey) modifiers.push("Meta");
  if (!modifiers.length) {
    shortcutError.value = "请至少同时按下 Ctrl、Alt、Shift 或 Win 中的一个修饰键。";
    return;
  }
  const keyCode = event.code;
  if (!keyCode || keyCode === "Unidentified" || ["ControlLeft","ControlRight","AltLeft","AltRight","ShiftLeft","ShiftRight","MetaLeft","MetaRight"].includes(keyCode)) {
    shortcutError.value = "无法识别这个按键，请重新录制。";
    return;
  }
  globalShortcuts.value = {...globalShortcuts.value, [recordingShortcut.value]: [...modifiers, keyCode].join("+")};
  recordingShortcut.value = null;
  shortcutError.value = "";
}
async function saveGlobalShortcuts(next: GlobalShortcutSettings) {
  if (next.openManager.toLowerCase() === next.newNote.toLowerCase()) {
    shortcutError.value = "两个操作不能使用相同的快捷键。";
    return;
  }
  shortcutSaving.value = true;
  shortcutError.value = "";
  try {
    const saved = await invoke<GlobalShortcutSettings>("set_global_shortcut_settings", { settings: next });
    globalShortcuts.value = {...saved};
    appliedGlobalShortcuts.value = {...saved};
  } catch (error) {
    globalShortcuts.value = {...appliedGlobalShortcuts.value};
    shortcutError.value = "快捷键未更改：" + String(error);
  } finally {
    shortcutSaving.value = false;
  }
}
function resetGlobalShortcuts() {
  void saveGlobalShortcuts({...defaultGlobalShortcuts});
}
async function toggleAutostart(enabled: boolean) {
  autostartError.value = "";
  try {
    await invoke("set_autostart_enabled", { enabled });
    autostartEnabled.value = enabled;
  } catch (error) {
    autostartError.value = "开机启动设置失败，当前状态未更改：" + String(error);
  }
}
async function exportBackup() {
  try {
    const destination = await saveDialog({defaultPath:"tick-note-backup.sqlite",filters:[{name:"Tick Note Backup",extensions:["sqlite","db"]}]});
    if (!destination) return;
    await invoke("backup_database", { destination });
    backupStatus.value = "备份已成功创建：" + destination;
  } catch (error) { backupStatus.value = "备份失败：" + String(error); }
}
async function importBackup() {
  try {
    const sourcePath = await openDialog({multiple:false,directory:false,filters:[{name:"Tick Note Backup",extensions:["sqlite","db"]}]});
    if (typeof sourcePath !== "string") return;
    if (!window.confirm("恢复备份会覆盖当前本地数据。建议先创建一份当前数据备份。确定继续吗？")) return;
    const result = await invoke<BackupRestoreResult>("restore_database", { sourcePath });
    // The database restore has committed even when native note-window recovery
    // reports warnings. Refresh all management-center caches in either case.
    selectedTaskId.value = "";
    cancelTaskEdit();
    try {
      await Promise.all([
        loadNotes(), loadTasks(), loadCategories(), loadTags(),
        loadTaskTagLinks(), loadReminders(), loadDashboardStats()
      ]);
      backupStatus.value = getBackupRestoreStatus(result.warnings ?? []);
    } catch (refreshError) {
      backupStatus.value = getBackupRestoreStatus(result.warnings ?? [], String(refreshError));
    }
  } catch (error) { backupStatus.value = "恢复失败：" + String(error); }
}
async function createTask() {
  const cleanTitle = newTaskTitle.value.trim();
  if (!cleanTitle) {
    newTaskError.value = "任务标题不能为空。";
    return;
  }
  newTaskError.value = "";
  const dueAt = newTaskDue.value ? Math.floor(new Date(newTaskDue.value).getTime() / 1000) : null;
  if (dueAt !== null && !Number.isFinite(dueAt)) {
    newTaskError.value = "截止时间格式无效，请重新选择。";
    return;
  }
  try {
    await invoke<string>("create_task_with_reminder", {
      title: cleanTitle,
      dueAt,
      priority: 2,
      categoryId: newTaskCategory.value || null,
      leadMinutes: newTaskLead.value,
      recurrenceRule: newTaskRecurrence.value === "none" ? null : newTaskRecurrence.value
    });
    newTaskTitle.value = "";
    newTaskDue.value = "";
    newTaskLead.value = 0;
    newTaskRecurrence.value = "none";
    newTaskCategory.value = "";
    await loadTasks();
    await loadDashboardStats();
  } catch (error) {
    newTaskError.value = "任务创建失败，未保存任务或提醒：" + String(error);
  }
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
function openTaskEditor(task: TaskItem) {
  selectedTaskId.value = task.id;
  activeNav.value = "tasks";
  taskView.value = "list";
  editTask(task);
}
function selectCalendarTask(id: string) {
  const task = tasks.value.find(item => item.id === id);
  if (task) openTaskEditor(task);
}
async function persistNote(): Promise<boolean> {
  const snapshot = { id: noteId, title: title.value, content: body.value };
  try {
    const isCurrentRevision = await noteSaveQueue.save(snapshot, async (value) => {
      await invoke("save_note", value);
    });
    if (!isCurrentRevision) return false;
    saved.value = true;
    return true;
  } catch (error) {
    console.warn("Unable to persist note changes", error);
    return false;
  }
}
async function persistAppearance() {
  try { await invoke("update_note_appearance", { id: noteId, colorTheme: noteTheme.value, opacity: noteOpacity.value, fontSize: noteFontSize.value }); }
  catch (error) { console.warn("Appearance settings are saved in the Tauri desktop runtime", error); }
}
async function loadNoteTasks(): Promise<boolean> {
  try {
    noteTasks.value = await invoke<TaskItem[]>("list_note_tasks", { noteId });
    return true;
  } catch (error) {
    console.warn("Unable to refresh note checklist from SQLite", error);
    return false;
  }
}
async function refreshNoteWindowFromDatabase(): Promise<boolean> {
  if (!isNoteWindow) return false;
  refreshing.value = true;
  refreshError.value = "";
  try {
    const flushed = await flushPendingNoteSave();
    if (!flushed) {
      throw new Error("便签尚有未保存的修改，请检查后重试。");
    }
    const [windowState, records] = await Promise.all([
      invoke<{always_on_top:boolean;display_mode:string}>("get_note_window_state", { id: noteId }),
      invoke<Array<{id:string;title:string;content:string;color_theme:string;opacity:number;font_size:number}>>("list_notes")
    ]);
    const record = records.find((item) => item.id === noteId);
    if (!record) throw new Error("便签记录不存在，可能已被删除或移入回收站。");
    title.value = record.title;
    body.value = record.content;
    noteTheme.value = record.color_theme;
    noteOpacity.value = record.opacity;
    noteFontSize.value = record.font_size;
    pinned.value = windowState.always_on_top;
    compact.value = windowState.display_mode === "compact";
    if (!(await loadNoteTasks())) {
      throw new Error("便签任务清单加载失败，请重试同步。");
    }
    saved.value = true;
    refreshing.value = false;
    return true;
  } catch (error) {
    refreshError.value = String(error);
    console.warn("Unable to refresh note window from SQLite", error);
    return false;
  }
}
async function createNoteTask() {
  const taskTitle = newNoteTaskTitle.value.trim();
  if (!taskTitle) return;
  try {
    await invoke("create_task", { title: taskTitle, description: "", dueAt: null, priority: 2, noteId, categoryId: null });
    newNoteTaskTitle.value = "";
    await loadNoteTasks();
  } catch (error) { console.error("Unable to add checklist item", error); }
}
async function toggleNoteTask(id: string) {
  const task = noteTasks.value.find((item) => item.id === id);
  if (!task) return;
  const status = task.status === "completed" ? "todo" : "completed";
  try { await invoke("update_task_status", { id, status }); await loadNoteTasks(); }
  catch (error) { console.error("Unable to update checklist item", error); }
}
function setNoteTheme(theme: string) {
  noteTheme.value = theme;
  void persistAppearance();
}
function markEditing() {
  noteSaveQueue.markDirty();
  saved.value = false;
  if (saveTimer !== undefined) window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    saveTimer = undefined;
    void persistNote();
  }, 450);
}
onMounted(async () => {
  document.body.dataset.surface = isNoteWindow ? "note" : isReminderWindow ? "reminder" : "manager";
  window.addEventListener("keydown", handleGlobalSearchKeydown);
  window.addEventListener("keydown", handleShortcutCapture, true);
  if (isNoteWindow) window.addEventListener("blur", handleNoteWindowBlur);
  if (isReminderWindow) {
    try {
      const task = await invoke<TaskItem>("get_task", { id: reminderTaskId });
      reminderTaskTitle.value = task.title;
    } catch (error) { reminderTaskTitle.value = "任务可能已删除或完成"; console.warn(error); }
  }
  if (!isNoteWindow && !isReminderWindow) {
    await loadNotes();
    await loadTasks();
    await Promise.all([loadCategories(), loadTags(), loadTaskTagLinks()]);
    await loadDashboardStats();
    await loadSettings();
    try {
      unlistenReminder = await listen<{title:string;task_id:string}>("reminder-fired", (event) => {
        reminderNotice.value = event.payload.title;
      });
      unlistenNavigateTask = await listen<string>("navigate-task", (event) => {
        selectedTaskId.value = event.payload;
        activeNav.value = "tasks";
      });
      unlistenNavigateSettings = await listen("navigate-settings", () => { activeNav.value = "settings"; });
      unlistenReminderStatus = await listen("reminder-delivery-status", () => {
        if (activeNav.value === "reminders") void loadReminders();
      });
      unlistenNoteRefreshFailure = await listen<{note_id:string;message:string}>("note-window-refresh-failed", (event) => {
        reminderNotice.value = "便签 " + event.payload.note_id.slice(0, 8) + " 同步失败，窗口保持隐藏：" + event.payload.message;
      });
    } catch (error) { console.warn("Reminder event listener unavailable in browser preview", error); }
  }
  if (isNoteWindow) {
    try {
      unlistenNoteRefresh = await listen("refresh-note-window", async () => {
        // Keep the native window hidden until every SQLite-backed field has
        // refreshed successfully. Showing is an explicit acknowledgement.
        if (!await refreshNoteWindowFromDatabase()) {
          try {
            await emit("note-window-refresh-failed", { note_id: noteId, message: refreshError.value });
          } catch (error) {
            console.warn("Unable to report note refresh failure to the manager", error);
          }
          return;
        }
        try {
          await invoke("show_current_note_window");
        } catch (error) {
          refreshing.value = true;
          refreshError.value = "便签显示失败：" + String(error);
          try {
            await emit("note-window-refresh-failed", { note_id: noteId, message: refreshError.value });
          } catch (reportError) {
            console.warn("Unable to report note show failure to the manager", reportError);
          }
          console.warn("Unable to show refreshed note window", error);
        }
      });
      unlistenNoteHide = await listen("request-hide-note-window", () => {
        void hideCurrent();
      });
    } catch (error) {
      console.warn("Note refresh events are available in the Tauri desktop runtime", error);
    }
    const refreshed = await refreshNoteWindowFromDatabase();
    if (!refreshed) {
      try {
        await emit("note-window-refresh-failed", { note_id: noteId, message: refreshError.value });
      } catch (error) {
        console.warn("Unable to report initial note refresh failure to the manager", error);
      }
      return;
    }
    try {
      await invoke("show_current_note_window");
    } catch (error) {
      refreshing.value = true;
      refreshError.value = "便签显示失败：" + String(error);
      try {
        await emit("note-window-refresh-failed", { note_id: noteId, message: refreshError.value });
      } catch (reportError) {
        console.warn("Unable to report initial note show failure to the manager", reportError);
      }
      console.warn("Unable to show initially refreshed note window", error);
    }
  }
});
watch(activeNav, (view) => { if (view === "notes") void loadNotes(); });
onBeforeUnmount(() => {
  window.removeEventListener("blur", handleNoteWindowBlur);
  window.removeEventListener("keydown", handleGlobalSearchKeydown);
  window.removeEventListener("keydown", handleShortcutCapture, true);
  if (saveTimer !== undefined) {
    window.clearTimeout(saveTimer);
    saveTimer = undefined;
  }
  // Best-effort final flush if the note surface is being torn down.
  if (isNoteWindow && !saved.value) void persistNote();
  unlistenReminder?.();
  unlistenNavigateTask?.();
  unlistenNavigateSettings?.();
  unlistenReminderStatus?.();
  unlistenNoteRefreshFailure?.();
  unlistenNoteRefresh?.();
  unlistenNoteHide?.();
});
</script>

<template>
  <div v-if="globalSearchOpen" class="global-search-backdrop" @click.self="closeGlobalSearch">
    <section class="global-search-dialog" role="dialog" aria-modal="true" aria-label="搜索便签和任务">
      <div class="global-search-input-wrap"><span>⌕</span><input v-model="globalSearchQuery" type="search" autofocus placeholder="搜索便签内容、任务、分类或标签…" aria-label="搜索便签和任务"/><kbd>ESC</kbd><button type="button" aria-label="关闭搜索" @click="closeGlobalSearch">×</button></div>
      <div v-if="!globalSearchQuery.trim()" class="global-search-hint">输入关键词，即可同时搜索便签和任务。</div>
      <div v-else class="global-search-results">
        <section v-if="globalSearchResults.notes.length"><h3>便签</h3><button v-for="note in globalSearchResults.notes" :key="note.id" class="global-search-result" @click="chooseGlobalNote(note.id)"><span class="global-search-result-icon">▤</span><span><strong>{{note.title || "未命名便签"}}</strong><small>{{(note.content || "暂无内容").slice(0,100)}}</small></span><kbd>便签</kbd></button></section>
        <section v-if="globalSearchResults.tasks.length"><h3>任务</h3><button v-for="task in globalSearchResults.tasks" :key="task.id" class="global-search-result" @click="chooseGlobalTask(task)"><span class="global-search-result-icon">☷</span><span><strong>{{task.title}}</strong><small>{{task.description || "暂无描述"}}</small></span><kbd>{{task.status === "completed" ? "已完成" : task.status === "in_progress" ? "进行中" : task.status === "cancelled" ? "已取消" : "待办"}}</kbd></button></section>
        <p v-if="!globalSearchResults.notes.length && !globalSearchResults.tasks.length" class="global-search-empty">没有找到匹配的便签或任务。</p>
      </div>
      <footer class="global-search-footer">搜索范围：便签标题与内容 · 任务标题、描述、分类与标签</footer>
    </section>
  </div>
  <main v-if="isReminderWindow" class="reminder-popup"><div class="reminder-popup-card"><div class="reminder-popup-brand"><span>◷</span> TICK NOTE · REMINDER</div><h1>该处理这件事了</h1><p>{{reminderTaskTitle}}</p><div class="reminder-popup-snooze"><span>稍后提醒</span><button :disabled="!reminderExecutionId" @click="snoozeReminder(5)">5 分钟</button><button :disabled="!reminderExecutionId" @click="snoozeReminder(15)">15 分钟</button><button :disabled="!reminderExecutionId" @click="snoozeReminder(60)">1 小时</button><button :disabled="!reminderExecutionId" @click="snoozeReminder(1440)">明天</button></div><small v-if="reminderSnoozeError" class="reminder-delivery-error">{{reminderSnoozeError}}</small><div class="reminder-popup-actions"><button class="reminder-dismiss" @click="closeReminder">知道了</button><button class="reminder-complete" @click="completeReminderTask">标记完成</button><button class="primary-button" @click="openReminderTask">打开任务</button></div></div></main>

  <main v-else-if="isNoteWindow" class="note-shell" :class="{ compact, dark:noteTheme==='dark' }" :style="{backgroundColor:noteBackground,color:noteTextColor}">
    <section v-if="refreshing" role="status" aria-live="polite" style="position:fixed;inset:0;z-index:9999;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;padding:24px;background:rgba(20,24,32,.92);color:#fff;text-align:center;">
      <strong>{{refreshError ? "便签同步未完成" : "正在同步便签…"}}</strong>
      <span v-if="refreshError" style="max-width:280px;font-size:12px;line-height:1.6;overflow-wrap:anywhere;">{{refreshError}}</span>
      <button v-if="refreshError" type="button" style="padding:8px 16px;border:1px solid rgba(255,255,255,.35);border-radius:8px;background:rgba(255,255,255,.12);color:#fff;cursor:pointer;" @click="refreshNoteWindowFromDatabase">重试同步</button>
    </section>
    <header class="note-toolbar" data-tauri-drag-region>
      <div class="brand-mark small"><span></span></div><span class="eyebrow">TICK NOTE</span><div class="theme-controls"><button v-for="theme in noteThemes" :key="theme.id" class="theme-swatch" :title="theme.label" :style="{background:theme.color}" :class="{selected:noteTheme===theme.id}" @click="setNoteTheme(theme.id)"></button></div><input v-model.number="noteOpacity" class="opacity-control" type="range" min="0.25" max="1" step="0.05" aria-label="便签透明度" @change="persistAppearance"/><div class="toolbar-spacer"></div>
      <button class="icon-button" title="切换置顶" @click="togglePin">{{ pinned ? "◆" : "◇" }}</button>
      <button class="icon-button" title="迷你模式" @click="toggleCompact">↕</button>
      <button class="icon-button" title="隐藏便签" @click="hideCurrent">×</button>
    </header>
    <section class="note-content">
      <input v-model="title" class="note-title" :style="{color:noteTextColor}" aria-label="便签标题" @input="markEditing"/>
      <textarea v-if="!compact" v-model="body" class="note-editor" :style="{color:noteTextColor,fontSize:noteFontSize+'px'}" aria-label="便签内容" @input="markEditing"></textarea>
      <section v-if="!compact" class="note-checklist"><div class="checklist-heading"><strong>任务清单</strong><span>{{noteTasks.filter(task=>task.status==='completed').length}} / {{noteTasks.length}}</span></div><label v-for="task in noteTasks" :key="task.id" class="checklist-row"><input type="checkbox" :checked="task.status==='completed'" @change="toggleNoteTask(task.id)"/><span :class="{done:task.status==='completed'}">{{task.title}}</span></label><form class="checklist-add" @submit.prevent="createNoteTask"><input v-model="newNoteTaskTitle" placeholder="添加清单任务…"/><button type="submit">＋</button></form></section>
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
        <button :class="{active:activeNav==='reminders'}" @click="activeNav='reminders'; loadReminders()"><span>◷</span> 提醒管理</button>
        <button :class="{active:activeNav==='trash'}" @click="activeNav='trash'; trashTab='tasks'; loadDeletedTasks(); loadDeletedNotes()"><span>♲</span> 回收站</button>
        <button :class="{active:activeNav==='calendar'}" @click="activeNav='calendar'"><span>▦</span> 日历视图</button>
        <button :class="{active:activeNav==='analytics'}" @click="activeNav='analytics'"><span>⌁</span> 统计分析</button>
      </nav>
      <div class="nav-label category-label">分类</div>
      <div v-for="category in categories" :key="category.id" class="category-item"><i class="dot" :style="{background:category.color}"></i> {{category.name}}</div>
      <div class="sidebar-bottom"><span class="avatar">TN</span><div><strong>本地工作区</strong><small>数据保存在此设备</small></div><button class="icon-button" @click="activeNav='settings'">⚙</button></div>
    </aside>
    <section class="workspace">
      <header class="topbar"><div class="breadcrumb">工作空间 <span>/</span> {{ activeNav==='overview'?'总览':activeNav==='notes'?'我的便签':activeNav==='tasks'?'任务中心':activeNav==='reminders'?'提醒管理':activeNav==='trash'?'回收站':activeNav==='calendar'?'日历视图':activeNav==='analytics'?'统计分析':activeNav==='settings'?'设置':'工作空间' }}</div><div class="top-actions"><button class="search-button" @click="openGlobalSearch">⌕ <span>搜索便签和任务</span><kbd>Ctrl K</kbd></button></div></header>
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
              <div class="task-progress"><div><strong>{{todayCompleted}} / {{todayTasks.length}}</strong><span>今日完成</span></div><div class="progress-track"><i :style="{width:todayProgress+'%'}"></i></div></div>
              <label v-for="task in todayTasks.slice(0, 4)" :key="task.id" class="task-row"><input type="checkbox" :checked="task.status==='completed'" @change="toggleTask(task.id)"/><span class="task-text" :class="{done:task.status==='completed'}">{{task.title}}</span><time>{{formatDue(task.due_at)}}</time></label>
              <p v-if="!todayTasks.length" class="dashboard-empty-notes">今天没有安排截止任务，享受一点自由时间吧。</p>
            </article>
            <article class="panel trend-panel"><div class="panel-heading"><div><h2>本周完成趋势</h2><p>历史完成次数 · 当日逾期存量</p></div><span class="select-pill">本周</span></div><div class="chart-placeholder"><div v-for="item in weeklyTrend" :key="item.label" class="bar-column"><i :style="{height:item.tracked?Math.max(6,item.count/maxWeeklyCount*100)+'%':'0%'}"></i><small>{{item.label}}</small><em>{{item.displayCount}}</em><small v-if="item.tracked">逾 {{item.overdueCount}}</small></div></div></article>
          </div>
          <article class="panel quick-panel"><div class="panel-heading"><div><h2>最近便签</h2><p>继续上次的记录</p></div><button class="text-button" @click="activeNav='notes'">全部便签 →</button></div><div v-if="notes.length" class="note-cards"><button v-for="(note,index) in notes.slice(0,3)" :key="note.id" :class="['mini-note',['cream','mint','lilac'][index%3]]" @click="openNoteWindow(note.id)"><span>{{note.title || "未命名便签"}}</span><strong>{{note.content.trim().slice(0,72) || "暂无内容"}}</strong><small>更新于 {{new Date(note.updated_at*1000).toLocaleString()}}</small></button></div><div v-else class="dashboard-empty-notes">还没有便签，创建一张便签记录灵感吧。</div></article>
        </template>
        <template v-else-if="activeNav==='notes'">
          <div class="page-heading"><div><div class="date-label">YOUR PERSONAL NOTES</div><h1>我的便签</h1><p>所有桌面便签都在这里集中管理。</p></div><button class="primary-button" @click="createNote">＋ 新建便签</button></div>
          <div class="notes-toolbar"><input v-model="noteSearch" class="notes-search" placeholder="搜索便签标题或内容…" /><span>{{ filteredNotes.length }} 张便签</span></div>
          <div v-if="filteredNotes.length" class="managed-note-grid">
            <div v-for="note in filteredNotes" :key="note.id" class="managed-note-wrap">
              <button class="managed-note" @click="openNoteWindow(note.id)">
                <strong>{{ note.title || "未命名便签" }}</strong>
                <p>{{ note.content || "暂无内容" }}</p>
                <small>更新于 {{ new Date(note.updated_at * 1000).toLocaleString() }}</small>
              </button>
              <div class="note-organization-summary">
                <span v-if="note.category_name" class="setting-fixed">{{ note.category_name }}</span>
                <span v-for="tag in tagsForNote(note.id)" :key="tag.id" class="setting-fixed">#{{ tag.name }}</span>
                <span v-if="!note.category_name && !tagsForNote(note.id).length" class="settings-description">未分类 · 无标签</span>
              </div>
              <div v-if="editingNoteOrganizationId === note.id" class="note-organization-editor">
                <label>分类
                  <select v-model="editNoteCategoryId">
                    <option value="">未分类</option>
                    <option v-for="category in categories" :key="category.id" :value="category.id">{{ category.name }}</option>
                  </select>
                </label>
                <label>标签（可多选）
                  <select v-model="editNoteTagIds" multiple size="3">
                    <option v-for="tag in tags" :key="tag.id" :value="tag.id">{{ tag.name }}</option>
                  </select>
                </label>
                <div class="note-organization-actions">
                  <button class="primary-button" @click="saveNoteOrganization(note)">保存</button>
                  <button class="secondary-button" @click="cancelEditNoteOrganization">取消</button>
                </div>
              </div>
              <div v-else class="note-organization-actions">
                <button class="secondary-button" @click="beginEditNoteOrganization(note)">编辑分类/标签</button>
                <button class="note-trash-action" @click="moveNoteToTrash(note.id)">移入回收站</button>
              </div>
            </div>
          </div>
          <article v-else class="panel placeholder-panel"><div class="placeholder-icon">▤</div><h2>{{ noteSearch ? "没有找到匹配的便签" : "还没有便签" }}</h2><p>{{ noteSearch ? "尝试更换搜索关键词。" : "创建第一张桌面便签，随时记录灵感和任务。" }}</p><button class="primary-button" @click="createNote">创建第一张便签</button></article>
          <p v-if="backupStatus" class="backup-status">{{backupStatus}}</p>
        </template>
        <template v-else-if="activeNav==='tasks'">
          <div class="page-heading"><div><div class="date-label">TASK MANAGEMENT</div><h1>任务中心</h1><p>记录要做的事，持续跟踪完成进度。</p></div><div class="view-switch"><button :class="{active:taskView==='list'}" @click="taskView='list'">列表</button><button :class="{active:taskView==='board'}" @click="taskView='board'">看板</button></div></div>
          <form class="task-create-form" @submit.prevent="createTask"><input v-model="newTaskTitle" placeholder="添加一个新任务…" maxlength="240"/><input v-model="newTaskDue" type="datetime-local" aria-label="截止时间"/><select v-model.number="newTaskLead" aria-label="提前提醒"><option :value="0">到期提醒</option><option :value="5">提前 5 分钟</option><option :value="15">提前 15 分钟</option><option :value="30">提前 30 分钟</option><option :value="60">提前 1 小时</option><option :value="1440">提前 1 天</option></select><select v-model="newTaskRecurrence" aria-label="重复提醒"><option value="none">不重复</option><option value="daily">每天重复</option><option value="weekly">每周重复</option><option value="monthly">每月重复</option></select><select v-model="newTaskCategory" aria-label="任务分类"><option value="">未分类</option><option v-for="category in categories" :key="category.id" :value="category.id">{{category.name}}</option></select><button class="primary-button" type="submit">添加任务</button></form>
          <p v-if="newTaskError" class="backup-status" role="alert">{{newTaskError}}</p>
          <div class="task-filter-toolbar">
            <input v-model="taskSearch" type="search" placeholder="搜索任务标题或描述…" aria-label="搜索任务"/>
            <select v-model="taskStatusFilter" aria-label="按状态筛选">
              <option value="all">全部状态</option><option value="todo">待办</option><option value="in_progress">进行中</option><option value="completed">已完成</option><option value="cancelled">已取消</option>
            </select>
            <select v-model="taskSortField" aria-label="任务排序字段">
              <option value="due_at">按截止时间</option><option value="priority">按优先级</option><option value="created_at">按创建时间</option><option value="updated_at">按更新时间</option><option value="title">按标题</option>
            </select>
            <button class="text-button" :aria-label="taskSortDirection==='asc' ? '升序排列，点击切换为降序' : '降序排列，点击切换为升序'" @click="taskSortDirection=taskSortDirection==='asc' ? 'desc' : 'asc'">{{taskSortDirection==='asc' ? '升序 ↑' : '降序 ↓'}}</button>
            <button v-if="taskSearch || taskStatusFilter !== 'all'" class="text-button" @click="taskSearch=''; taskStatusFilter='all'">清除筛选</button>
            <span>{{filteredTasks.length}} / {{tasks.length}} 项</span>
          </div>
          <article v-if="taskView==='list'" class="panel task-list-panel"><div class="panel-heading"><div><h2>全部任务</h2><p>{{filteredTasks.length}} 项匹配 · {{completed}} 项已完成</p></div></div>
            <div v-if="filteredTasks.length"><div v-for="task in filteredTasks" :key="task.id" class="task-row" :class="{selected: selectedTaskId===task.id}"><input type="checkbox" :checked="task.status==='completed'" @change="toggleTask(task.id)"/><button class="task-text task-open-button" :class="{done:task.status==='completed'}" @click="editTask(task)">{{task.title}}</button><span v-for="tag in tagsForTask(task.id)" :key="tag.id" class="task-tag-chip" :style="{background:tag.color+'22',color:tag.color}">{{tag.name}}</span><span class="priority-pill">P{{task.priority}}</span><time>{{formatDue(task.due_at)}}</time><button class="text-button task-edit-button" @click="editTask(task)">编辑</button><button class="text-button task-trash-button" @click="moveTaskToTrash(task.id)">删除</button></div></div>
            <div v-else class="empty-tasks">{{tasks.length ? "没有符合当前搜索和筛选条件的任务。" : "还没有任务，先添加一件要做的事吧。"}}</div>
            <form v-if="editingTaskId" class="task-edit-panel" @submit.prevent="saveTaskEdit">
              <div class="panel-heading"><div><h2>编辑任务</h2><p>修改后会同步更新本地任务记录和关联提醒。</p></div><button type="button" class="text-button" @click="cancelTaskEdit">取消</button></div>
              <input v-model="editTaskTitle" maxlength="240" required placeholder="任务标题"/>
              <textarea v-model="editTaskDescription" rows="3" placeholder="任务描述（可选）"></textarea>
              <div class="task-edit-fields">
                <select v-model="editTaskStatus"><option value="todo">待办</option><option value="in_progress">进行中</option><option value="completed">已完成</option><option value="cancelled">已取消</option></select>
                <select v-model.number="editTaskPriority"><option :value="1">P1 · 最高</option><option :value="2">P2 · 高</option><option :value="3">P3 · 普通</option><option :value="4">P4 · 低</option></select>
                <select v-model="editTaskCategory"><option value="">未分类</option><option v-for="category in categories" :key="category.id" :value="category.id">{{category.name}}</option></select>
                <input v-model="editTaskDue" type="datetime-local" aria-label="截止时间"/>
              </div>
              <div v-if="tags.length" class="task-tag-picker">
                <span>任务标签</span>
                <label v-for="tag in tags" :key="tag.id" class="tag-check">
                  <input v-model="editTaskTagIds" type="checkbox" :value="tag.id"/>
                  <i :style="{background:tag.color}"></i>{{tag.name}}
                </label>
              </div>
              <p v-if="taskEditError" class="task-edit-error">{{taskEditError}}</p>
              <div class="task-edit-actions"><button type="button" class="secondary-button" @click="cancelTaskEdit">取消</button><button type="submit" class="primary-button">保存修改</button></div>
            </form>
          </article>
          <div v-else class="board-grid"><section v-for="column in boardColumns" :key="column.id" class="board-column"><div class="board-column-heading"><strong>{{column.title}}</strong><span>{{column.items.length}}</span></div><article v-for="task in column.items" :key="task.id" class="board-task" :class="{selected:selectedTaskId===task.id}"><strong>{{task.title}}</strong><div class="task-tag-chip-row"><span v-for="tag in tagsForTask(task.id)" :key="tag.id" class="task-tag-chip" :style="{background:tag.color+'22',color:tag.color}">{{tag.name}}</span></div><small>{{formatDue(task.due_at)}}</small><div class="board-task-actions" style="display:flex;align-items:center;justify-content:space-between;gap:10px"><label><input type="checkbox" :checked="task.status==='completed'" @change="toggleTask(task.id)"/> 标记完成</label><button class="text-button task-edit-button" @click="openTaskEditor(task)">编辑</button></div></article></section></div>
        </template>
        <template v-else-if="activeNav==='reminders'">
          <div class="page-heading"><div><div class="date-label">REMINDER MANAGEMENT</div><h1>提醒管理</h1><p>集中查看任务提醒，按需暂停、恢复或删除。</p></div><button class="secondary-button" @click="loadReminders">刷新</button></div>
          <article class="panel task-list-panel">
            <div class="panel-heading"><div><h2>全部提醒</h2><p>{{reminders.length}} 条提醒 · {{reminders.filter(item=>item.is_enabled).length}} 条启用中</p></div></div>
            <div v-if="reminders.length">
              <div v-for="item in reminders" :key="item.id" class="reminder-manage-row">
                <div class="reminder-manage-main">
                  <strong>{{item.task_title}}</strong>
                  <small>{{item.next_fire_at ? new Date(item.next_fire_at*1000).toLocaleString() : "未安排下一次触发"}} · {{item.recurrence_rule ? (item.recurrence_rule==='daily'?'每天重复':item.recurrence_rule==='weekly'?'每周重复':'每月重复') : "单次提醒"}}</small>
                  <small v-if="item.lead_minutes">提前 {{item.lead_minutes}} 分钟提醒</small>
                  <small v-if="item.last_delivery_status==='failed'" class="reminder-delivery-error">最近一次提醒投递失败（已尝试 {{item.delivery_attempts || 3}} 次）<span v-if="item.last_delivery_error"> · {{item.last_delivery_error}}</span></small>
                  <small v-else-if="item.last_delivery_status==='pending' && item.delivery_attempts" class="reminder-delivery-pending">提醒投递重试中（第 {{item.delivery_attempts}} 次尝试）</small>
                  <small v-else-if="item.last_delivery_status==='skipped'" class="reminder-delivery-skipped">上一条待投递提醒已取消</small>
                </div>
                <span class="reminder-state" :class="{enabled:item.is_enabled}">{{item.is_enabled?'启用中':'已暂停'}}</span>
                <button class="text-button" @click="editReminder(item)">编辑</button>
                <button class="text-button" @click="setReminderEnabled(item.id,!item.is_enabled)">{{item.is_enabled?'暂停':'恢复'}}</button>
                <button class="text-button task-trash-button" @click="removeReminder(item.id)">删除</button>
                <div v-if="editingReminderId===item.id" class="reminder-edit-form">
                  <label>截止时间<input v-model="editReminderDue" type="datetime-local"/></label>
                  <label>提前提醒<select v-model.number="editReminderLead"><option :value="0">到期时</option><option :value="5">提前 5 分钟</option><option :value="15">提前 15 分钟</option><option :value="30">提前 30 分钟</option><option :value="60">提前 1 小时</option><option :value="1440">提前 1 天</option></select></label>
                  <label>重复规则<select v-model="editReminderRecurrence"><option value="none">不重复</option><option value="daily">每天</option><option value="weekly">每周</option><option value="monthly">每月</option></select></label>
                  <div class="reminder-edit-actions"><button class="primary-button" @click="saveReminderEdit(item.id)">保存</button><button class="secondary-button" @click="cancelReminderEdit">取消</button></div>
                </div>
              </div>
            </div>
            <div v-else class="empty-tasks">目前没有提醒。创建带截止时间的任务即可添加提醒。</div>
            <p v-if="backupStatus" class="backup-status">{{backupStatus}}</p>
          </article>
        </template>
        <template v-else-if="activeNav==='trash'">
          <div class="page-heading"><div><div class="date-label">RECYCLE BIN</div><h1>回收站</h1><p>任务和便签移入回收站后可恢复，也可永久删除。</p></div><button class="secondary-button" @click="trashTab==='tasks' ? loadDeletedTasks() : loadDeletedNotes()">刷新</button></div>
          <div class="view-switch trash-tabs"><button :class="{active:trashTab==='tasks'}" @click="trashTab='tasks'">任务（{{deletedTasks.length}}）</button><button :class="{active:trashTab==='notes'}" @click="trashTab='notes'">便签（{{deletedNotes.length}}）</button></div>
          <article v-if="trashTab==='tasks'" class="panel task-list-panel">
            <div class="panel-heading"><div><h2>已删除任务</h2><p>{{deletedTasks.length}} 项任务</p></div></div>
            <div v-if="deletedTasks.length">
              <div v-for="task in deletedTasks" :key="task.id" class="task-row trash-task-row">
                <span class="task-text">{{task.title}}</span><span class="priority-pill">P{{task.priority}}</span>
                <button class="text-button" @click="restoreTaskFromTrash(task.id)">恢复</button>
                <button class="text-button task-trash-button" @click="permanentlyDeleteTask(task.id)">永久删除</button>
              </div>
            </div>
            <div v-else class="empty-tasks">没有已删除任务。</div>
          </article>
          <article v-else class="panel task-list-panel">
            <div class="panel-heading"><div><h2>已删除便签</h2><p>{{deletedNotes.length}} 张便签</p></div></div>
            <div v-if="deletedNotes.length">
              <div v-for="note in deletedNotes" :key="note.id" class="task-row trash-task-row">
                <span class="task-text">{{note.title || "未命名便签"}}</span>
                <button class="text-button" @click="restoreNoteFromTrash(note.id)">恢复</button>
                <button class="text-button task-trash-button" @click="permanentlyDeleteNote(note.id)">永久删除</button>
              </div>
            </div>
            <div v-else class="empty-tasks">没有已删除便签。</div>
          </article>
          <p v-if="backupStatus" class="backup-status">{{backupStatus}}</p>
        </template>
        <template v-else-if="activeNav==='calendar'">
          <div class="page-heading"><div><div class="date-label">DEADLINE CALENDAR</div><h1>日历视图</h1><p>按截止日期查看任务安排。</p></div><div class="calendar-month-nav"><button @click="changeMonth(-1)">‹</button><strong>{{calendarTitle}}</strong><button @click="changeMonth(1)">›</button><button class="today-button" @click="calendarDate=new Date()">今天</button></div></div>
          <div class="calendar-grid"><div v-for="day in weekLabels" :key="day" class="calendar-weekday">{{day}}</div><section v-for="day in calendarDays" :key="day.key" class="calendar-day" :class="{muted:!day.inMonth,today:day.key===new Date().toDateString()}"><span class="calendar-day-number">{{day.date.getDate()}}</span><button v-for="task in day.tasks.slice(0,3)" :key="task.id" class="calendar-task" @click="selectCalendarTask(task.id)">{{task.title}}</button><small v-if="day.tasks.length>3">还有 {{day.tasks.length-3}} 项</small></section></div>
        </template>
        <template v-else-if="activeNav==='analytics'">
          <div class="page-heading"><div><div class="date-label">PERSONAL PRODUCTIVITY</div><h1>统计分析</h1><p>按时间范围查看任务完成、逾期、分类和优先级分布。</p></div></div>
          <div class="analytics-filter-bar">
            <div class="analytics-range-switch"><button :class="{active:analyticsRange==='day'}" @click="analyticsRange='day'">今天</button><button :class="{active:analyticsRange==='week'}" @click="analyticsRange='week'">本周</button><button :class="{active:analyticsRange==='month'}" @click="analyticsRange='month'">本月</button><button :class="{active:analyticsRange==='custom'}" @click="analyticsRange='custom'">自定义</button></div>
            <div v-if="analyticsRange==='custom'" class="analytics-custom-dates"><label>开始 <input v-model="analyticsStartDate" type="date"/></label><label>结束 <input v-model="analyticsEndDate" type="date"/></label></div>
          </div>
          <div class="analytics-cards"><article class="stat-card"><span>周期内创建</span><strong>{{analyticsTasks.length}}</strong><small>按任务创建日期统计</small></article><article class="stat-card"><span>完成率</span><strong>{{analyticsCompletionRate}}%</strong><small>按当前状态统计：{{analyticsCompleted}} 项已完成（排除已取消）</small></article><article class="stat-card"><span>周期内逾期</span><strong>{{analyticsOverdue}}</strong><small>周期内创建且当前仍逾期（按当前状态）</small></article><article class="stat-card"><span>平均完成耗时</span><strong>{{averageCompletionHours}}h</strong><small>全部已完成任务的平均耗时</small></article></div>
          <div class="analytics-distribution-grid">
            <article class="panel analytics-summary"><h2>分类分布</h2><div v-for="item in analyticsCategoryDistribution" :key="item.id" class="distribution-row"><span>{{item.name}}</span><div><i :style="{width:(analyticsTasks.length?item.count/analyticsTasks.length*100:0)+'%'}"></i></div><strong>{{item.count}}</strong></div><p v-if="!analyticsCategoryDistribution.length" class="analytics-empty">所选周期内暂无任务。</p></article>
            <article class="panel analytics-summary"><h2>优先级分布</h2><div v-for="item in analyticsPriorityDistribution" :key="item.id" class="distribution-row"><span>{{item.name}}</span><div><i :style="{width:(analyticsTasks.length?item.count/analyticsTasks.length*100:0)+'%'}"></i></div><strong>{{item.count}}</strong></div><p v-if="!analyticsPriorityDistribution.length" class="analytics-empty">所选周期内暂无任务。</p></article>
          </div>
          <article class="panel analytics-trend"><div class="panel-heading"><div><h2>近 7 天历史趋势</h2><p>完成数按每次进入已完成状态计数；逾期数为日末仍逾期的任务（今天截至当前时刻）</p></div></div><p class="analytics-empty" v-if="historyTrackingStartedAt">历史记录从 {{new Date(historyTrackingStartedAt*1000).toLocaleString()}} 开始，更早日期不补造数据；带“部分”的日期仅统计启用历史记录后的时段。</p><div class="analytics-bars"><div v-for="point in weeklyTrend" :key="point.label" class="analytics-bar"><strong>{{point.displayCount}}</strong><i :style="{height:point.tracked?Math.max(5,point.count/maxWeeklyCount*100)+'%':'0%'}"></i><small>{{point.label}}</small><em v-if="point.tracked">逾期 {{point.overdueCount}}</em></div></div></article>
        </template>
        <template v-else-if="activeNav==='settings'">
          <div class="page-heading"><div><div class="date-label">PREFERENCES & DATA</div><h1>设置</h1><p>管理启动行为和本地数据安全。</p></div></div>
          <div class="settings-layout">
            <article class="panel settings-card"><h2>启动与窗口</h2><div class="setting-row"><div><strong>开机自动启动</strong><small>登录 Windows 后自动运行 Tick Note。</small></div><button class="toggle-button" :class="{enabled:autostartEnabled}" @click="toggleAutostart(!autostartEnabled)">{{autostartError?'状态未知':autostartEnabled?'已开启':'已关闭'}}</button></div><p v-if="autostartError" class="shortcut-error" role="alert">{{autostartError}}</p><div class="setting-row"><div><strong>关闭管理中心时隐藏到托盘</strong><small>关闭窗口不会退出程序，提醒服务继续运行。</small></div><span class="setting-fixed">默认开启</span></div></article>
            <article class="panel settings-card shortcut-settings-card">
              <div class="panel-heading"><div><h2>全局快捷键</h2><p>在其他应用中也可以使用；修改后立即生效。</p></div><button class="text-button" :disabled="shortcutSaving" @click="resetGlobalShortcuts">恢复默认</button></div>
              <div class="setting-row shortcut-setting-row"><div><strong>打开管理中心</strong><small>显示 Tick Note 管理中心。</small></div><div class="shortcut-controls"><kbd>{{formatShortcut(globalShortcuts.openManager)}}</kbd><button class="secondary-button" :disabled="shortcutSaving" @click="beginShortcutCapture('openManager')">{{recordingShortcut==='openManager'?'请按下组合键…':'录制快捷键'}}</button></div></div>
              <div class="setting-row shortcut-setting-row"><div><strong>新建便签</strong><small>立即创建一张新的桌面便签。</small></div><div class="shortcut-controls"><kbd>{{formatShortcut(globalShortcuts.newNote)}}</kbd><button class="secondary-button" :disabled="shortcutSaving" @click="beginShortcutCapture('newNote')">{{recordingShortcut==='newNote'?'请按下组合键…':'录制快捷键'}}</button></div></div>
              <p v-if="recordingShortcut" class="settings-description">请按下至少包含一个修饰键的组合（例如 Ctrl + Alt + N）；按 Esc 取消录制。</p>
              <p v-if="shortcutError" class="shortcut-error" role="alert">{{shortcutError}}</p>
              <p class="settings-description">如果组合键已被其他程序占用，系统会拒绝注册，原有快捷键会尽可能恢复。托盘菜单始终可以作为备用入口。</p>
              <div class="shortcut-save-row"><button class="primary-button" :disabled="shortcutSaving || !!recordingShortcut" @click="saveGlobalShortcuts({...globalShortcuts})">{{shortcutSaving?'正在应用…':'保存快捷键'}}</button></div>
            </article>
            <article class="panel settings-card"><h2>分类管理</h2><form class="category-create-form" @submit.prevent="createCategory"><input v-model="newCategoryName" maxlength="60" placeholder="输入新分类名称…"/><button class="secondary-button" type="submit">添加分类</button></form><div v-for="category in categories" :key="category.id" class="category-manage-row"><span><i class="dot" :style="{background:category.color}"></i>{{category.name}}</span><button @click="deleteCategory(category.id)">删除</button></div></article>
            <article class="panel settings-card"><h2>标签管理</h2><form class="category-create-form" @submit.prevent="createTag"><input v-model="newTagName" maxlength="40" placeholder="输入新标签名称…"/><button class="secondary-button" type="submit">添加标签</button></form><div v-for="tag in tags" :key="tag.id" class="category-manage-row"><span><i class="dot" :style="{background:tag.color}"></i><template v-if="editingTagId===tag.id"><input v-model="editingTagName" class="tag-rename-input" maxlength="40" @keyup.enter="saveTagRename"/></template><template v-else>{{tag.name}}</template></span><div v-if="editingTagId===tag.id" class="tag-manage-actions"><button @click="saveTagRename">保存</button><button @click="editingTagId=''">取消</button></div><div v-else class="tag-manage-actions"><button @click="beginRenameTag(tag)">重命名</button><button @click="deleteTag(tag.id)">删除</button></div></div><p v-if="!tags.length" class="settings-description">还没有标签。创建标签后，可在任务或便签管理中关联多个标签。</p></article>
            <article class="panel settings-card"><h2>数据备份与恢复</h2><p class="settings-description">数据仅保存在本机。建议定期导出备份，并将备份文件保存到安全位置。</p><div class="backup-actions"><button class="primary-button" @click="exportBackup">导出数据库备份</button><button class="secondary-button" @click="importBackup">从备份恢复</button></div><div v-if="backupStatus" class="backup-status">{{backupStatus}}</div></article>
            <article class="panel settings-card"><h2>关于 Tick Note</h2><div class="setting-row"><div><strong>版本</strong><small>0.1.0 · Windows 桌面版</small></div><span class="setting-fixed">本地优先</span></div></article>
          </div>
        </template>
        <template v-else>
          <div class="page-heading"><div><div class="date-label">TICK NOTE WORKSPACE</div><h1>工作空间</h1><p>选择左侧导航继续。</p></div><button class="primary-button" @click="createNote">＋ 新建便签</button></div>
        </template>
      </div>
    </section>
  </main>
</template>
