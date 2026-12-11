export type AnalyticsRange = "day" | "week" | "month" | "custom";

export type AnalyticsTask = {
  created_at: number;
  status: string;
  due_at: number | null;
};

export type AnalyticsBounds = { start: number; end: number };

export type HistoricalAnalyticsDay = { start: number; end: number; label: string };

/** Build local-calendar buckets; the current day is capped at the current instant. */
export function getHistoricalAnalyticsDays(now: Date, count = 7): HistoricalAnalyticsDay[] {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const nowSeconds = Math.floor(now.getTime() / 1000);
  const formatter = new Intl.DateTimeFormat("zh-CN", { weekday: "short" });
  const days: HistoricalAnalyticsDay[] = [];

  for (let index = 0; index < count; index += 1) {
    const date = new Date(today);
    date.setDate(date.getDate() - count + 1 + index);
    const nextDate = new Date(date);
    nextDate.setDate(nextDate.getDate() + 1);
    const start = Math.floor(date.getTime() / 1000);
    const end = Math.min(Math.floor(nextDate.getTime() / 1000), nowSeconds);
    if (end <= start) continue;
    days.push({ start, end, label: formatter.format(date) });
  }

  return days;
}

function parseLocalDate(value: string): Date | null {
  if (!/^[0-9]{4}-[0-9]{2}-[0-9]{2}$/.test(value)) return null;
  const [year, month, day] = value.split("-").map(Number);
  const date = new Date(year, month - 1, day);
  if (date.getFullYear() !== year || date.getMonth() !== month - 1 || date.getDate() !== day) return null;
  return date;
}

/** Return a half-open [start, end) range based on local calendar boundaries. */
export function getAnalyticsBounds(
  range: AnalyticsRange,
  now: Date,
  customStartDate = "",
  customEndDate = "",
): AnalyticsBounds {
  let start: Date;
  let end: Date;

  if (range === "day") {
    start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    end = new Date(start);
    end.setDate(end.getDate() + 1);
  } else if (range === "week") {
    start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    start.setDate(start.getDate() - ((start.getDay() + 6) % 7));
    end = new Date(start);
    end.setDate(end.getDate() + 7);
  } else if (range === "custom") {
    const parsedStart = parseLocalDate(customStartDate);
    const parsedEnd = parseLocalDate(customEndDate);
    if (!parsedStart || !parsedEnd || parsedEnd < parsedStart) {
      start = new Date(now.getFullYear(), now.getMonth(), 1);
      end = new Date(now.getFullYear(), now.getMonth() + 1, 1);
    } else {
      start = parsedStart;
      end = new Date(parsedEnd);
      end.setDate(end.getDate() + 1);
    }
  } else {
    start = new Date(now.getFullYear(), now.getMonth(), 1);
    end = new Date(now.getFullYear(), now.getMonth() + 1, 1);
  }

  return {
    start: Math.floor(start.getTime() / 1000),
    end: Math.floor(end.getTime() / 1000),
  };
}

export function selectAnalyticsTasks<T extends AnalyticsTask>(
  tasks: T[],
  bounds: AnalyticsBounds,
): T[] {
  return tasks.filter(task => task.created_at >= bounds.start && task.created_at < bounds.end);
}

/**
 * Metrics describe the current task snapshot for tasks created in the selected range.
 * Completion is current status; overdue is current open status plus due_at < now.
 */
export function getAnalyticsMetrics<T extends AnalyticsTask>(
  tasks: T[],
  bounds: AnalyticsBounds,
  nowSeconds: number,
) {
  const periodTasks = selectAnalyticsTasks(tasks, bounds);
  const completedCount = periodTasks.filter(task => task.status === "completed").length;
  const eligibleCount = periodTasks.filter(task => task.status !== "cancelled").length;
  const overdueCount = periodTasks.filter(task =>
    (task.status === "todo" || task.status === "in_progress") &&
    task.due_at !== null &&
    task.due_at < nowSeconds
  ).length;

  return {
    periodTasks,
    createdCount: periodTasks.length,
    completedCount,
    eligibleCount,
    completionRate: eligibleCount ? Math.round(completedCount / eligibleCount * 100) : 0,
    overdueCount,
  };
}
