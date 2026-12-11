export type TaskSortField = "due_at" | "priority" | "created_at" | "updated_at" | "title";
export type TaskSortDirection = "asc" | "desc";

export type SortableTask = {
  id: string;
  title: string;
  priority: number;
  due_at: number | null;
  created_at: number;
  updated_at: number;
};

/** Sort a copy of the input; missing due dates stay last in either direction. */
export function sortTasks<T extends SortableTask>(
  tasks: T[],
  field: TaskSortField,
  direction: TaskSortDirection,
): T[] {
  const directionFactor = direction === "asc" ? 1 : -1;
  return [...tasks].sort((left, right) => {
    if (field === "due_at") {
      if (left.due_at === null && right.due_at !== null) return 1;
      if (left.due_at !== null && right.due_at === null) return -1;
    }

    let comparison = 0;
    if (field === "title") {
      comparison = left.title.localeCompare(right.title, "zh-CN", { numeric: true, sensitivity: "base" });
    } else {
      const leftValue = left[field] as number | null;
      const rightValue = right[field] as number | null;
      comparison = (leftValue ?? 0) - (rightValue ?? 0);
    }

    if (comparison !== 0) return comparison * directionFactor;
    return left.id.localeCompare(right.id);
  });
}
