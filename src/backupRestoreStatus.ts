export interface BackupRestoreResult {
  warnings: string[];
}

export function getBackupRestoreStatus(
  warnings: string[],
  refreshError?: string
): string {
  const messages = [...warnings];
  if (refreshError) {
    messages.push(`管理中心数据刷新失败：${refreshError}`);
  }
  if (messages.length > 0) {
    return `备份数据已恢复，但${messages.join("；")}`;
  }
  return "备份恢复成功，便签、任务、分类、标签和提醒数据已刷新。";
}
