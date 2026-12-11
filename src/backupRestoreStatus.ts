export interface BackupRestoreResult {
  warnings: string[];
}

export function getBackupRestoreStatus(warnings: string[]): string {
  if (warnings.length > 0) {
    return `备份数据已恢复，但部分便签窗口未能完全恢复：${warnings.join("；")}`;
  }
  return "备份恢复成功，便签、任务、分类、标签和提醒数据已刷新。";
}
