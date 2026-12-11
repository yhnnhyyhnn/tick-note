const test = require("node:test");
const assert = require("node:assert/strict");
const { getBackupRestoreStatus } = require("../.test-build/backupRestoreStatus.js");

test("reports clean backup restore success", () => {
  assert.equal(
    getBackupRestoreStatus([]),
    "备份恢复成功，便签、任务、分类、标签和提醒数据已刷新。"
  );
});

test("reports partial window recovery as success with warnings", () => {
  const status = getBackupRestoreStatus(["note-a: webview creation failed"]);
  assert.match(status, /^备份数据已恢复/);
  assert.match(status, /note-a: webview creation failed/);
  assert.doesNotMatch(status, /恢复失败/);
});
