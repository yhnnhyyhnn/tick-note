const test = require("node:test");
const assert = require("node:assert/strict");
const { sortTasks } = require("../.test-build/taskSorting.js");

const tasks = [
  { id: "c", title: "任务 10", priority: 2, due_at: null, created_at: 300, updated_at: 350 },
  { id: "a", title: "任务 2", priority: 1, due_at: 200, created_at: 100, updated_at: 400 },
  { id: "b", title: "任务 1", priority: 3, due_at: 100, created_at: 200, updated_at: 200 },
  { id: "d", title: "任务 2", priority: 1, due_at: 200, created_at: 100, updated_at: 400 },
];

test("due date sorts ascending and keeps missing dates last", () => {
  assert.deepEqual(sortTasks(tasks, "due_at", "asc").map(task => task.id), ["b", "a", "d", "c"]);
});

test("descending due date still keeps missing dates last", () => {
  assert.deepEqual(sortTasks(tasks, "due_at", "desc").map(task => task.id), ["a", "d", "b", "c"]);
});

test("priority sorting respects direction and deterministic id tie-breaker", () => {
  assert.deepEqual(sortTasks(tasks, "priority", "asc").map(task => task.id), ["a", "d", "c", "b"]);
  assert.deepEqual(sortTasks(tasks, "priority", "desc").map(task => task.id), ["b", "c", "a", "d"]);
});

test("created and updated timestamps sort in either direction", () => {
  assert.deepEqual(sortTasks(tasks, "created_at", "asc").map(task => task.id), ["a", "d", "b", "c"]);
  assert.deepEqual(sortTasks(tasks, "updated_at", "desc").map(task => task.id), ["a", "d", "c", "b"]);
});

test("title sorting uses natural numeric ordering and stable ties", () => {
  assert.deepEqual(sortTasks(tasks, "title", "asc").map(task => task.id), ["b", "a", "d", "c"]);
});

test("sorting does not mutate the original task collection", () => {
  const originalIds = tasks.map(task => task.id);
  sortTasks(tasks, "priority", "desc");
  assert.deepEqual(tasks.map(task => task.id), originalIds);
});
