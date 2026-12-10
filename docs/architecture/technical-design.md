# Tick Note 技术架构设计

## 1. 架构目标

在 Windows 上提供稳定的多窗口桌面体验，同时保证任务、提醒和业务数据不依赖前端窗口存活。采用 Tauri 2 + Vue 3 + TypeScript + Rust + SQLite。

## 2. 总体分层

```text
┌─────────────────────────────────────────────────────────┐
│                    Windows Desktop                     │
│  Tray / Global shortcuts / Notifications / Autostart   │
└──────────────────────────────┬──────────────────────────┘
                               │
┌──────────────────────────────▼──────────────────────────┐
│                    Tauri + Rust Core                   │
│ App lifecycle | Window manager | Reminder scheduler    │
│ Commands/events | Notification adapter | Backup        │
└───────────────┬──────────────────────────────┬──────────┘
                │                              │
┌───────────────▼──────────────┐  ┌────────────▼─────────┐
│        Domain Services       │  │   Persistence       │
│ Notes / Tasks / Reminders    │  │ SQLite / migrations │
│ Categories / Analytics      │  │ repositories        │
└───────────────┬──────────────┘  └──────────────────────┘
                │ typed commands/events
┌───────────────▼─────────────────────────────────────────┐
│ Vue 3 + TypeScript                                      │
│ Note windows | Management center | Settings | Insights  │
└─────────────────────────────────────────────────────────┘
```

## 3. 进程与窗口模型

- 一个 Tauri 应用进程；Rust 后端服务与提醒调度器常驻。
- 管理中心：固定 label（例如 `manager`），单实例；托盘和快捷键重复触发时 show、unminimize、focus。
- 便签：每张便签对应一个受控窗口 label（例如 `note-{uuid}`），窗口状态由 NoteWindow 持久化。
- 设置/提醒弹窗：优先复用已有窗口或使用短生命周期窗口，不创建第二个管理中心。
- 关闭管理中心：prevent-close 后隐藏；显式退出命令才关闭所有窗口并终止进程。
- 关闭便签窗口：默认隐藏并保存状态；删除必须走业务命令。
- 窗口位置恢复时按当前显示器工作区约束坐标；原显示器不存在时回退到主显示器可见区域。

## 4. Rust 模块边界

建议按领域组织，而非按零散 Tauri command 堆叠：

- `app`: 初始化、生命周期、单实例、退出协调。
- `windows`: 管理中心/便签窗口创建、状态恢复、DPI 与屏幕约束。
- `tray`: 托盘图标、菜单、点击事件。
- `shortcuts`: 全局快捷键注册、冲突反馈、动态更新。
- `domain/note`: Note 业务逻辑。
- `domain/task`: Task 状态转换和事件。
- `reminders`: 计算下一次触发、调度、去重、恢复补偿。
- `notifications`: Windows 通知适配与点击路由。
- `storage`: SQLite 连接、迁移、repository、事务。
- `analytics`: 统计查询与指标口径。
- `backup`: 一致性备份、校验、恢复。
- `commands`: 对前端暴露的 DTO 和 command；不在 command 内直接堆业务逻辑。

## 5. 前端模块边界

- `features/notes`: 便签编辑、主题、迷你模式。
- `features/tasks`: 任务表单、清单、列表/看板/日历。
- `features/reminders`: 提醒设置与提醒状态。
- `features/dashboard`: 总览。
- `features/analytics`: 图表和指标解释。
- `features/settings`: 外观、快捷键、启动、备份。
- `shared`: UI primitives、DTO、错误处理、格式化。
- 状态管理只保存 UI 状态和短期缓存；SQLite 是业务事实来源。

## 6. 数据模型草案

所有实体使用 UUID 主键；时间统一 UTC 存储，展示和周期统计使用用户时区。

### notes
- id, title, content, note_type, color_theme, opacity, font_size
- created_at, updated_at, archived_at, deleted_at

### note_windows
- id, note_id (unique FK), x, y, width, height
- monitor_id, always_on_top, is_hidden, display_mode
- created_at, updated_at

### tasks
- id, title, description, status, priority
- category_id, due_at, completed_at
- created_at, updated_at, archived_at, deleted_at

### note_tasks
- note_id, task_id, sort_order; unique(note_id, task_id)

### categories
- id, name, color, sort_order, created_at, updated_at

### tags / task_tags
- tags(id, name, color)
- task_tags(task_id, tag_id), composite primary key

### reminders
- id, task_id, kind, trigger_at, lead_minutes
- recurrence_rule, timezone, is_enabled
- next_fire_at, last_fired_at, created_at, updated_at

### reminder_executions
- id, reminder_id, occurrence_key, scheduled_at, fired_at
- delivery_status, error_code
- unique(reminder_id, occurrence_key)

### task_events
- id, task_id, event_type, occurred_at, payload_json
- 用于延期、状态变化和历史统计；payload 不保存不必要的正文内容。

### app_settings
- key, value_json, updated_at

索引至少覆盖 tasks(status, due_at)、tasks(completed_at)、tasks(category_id)、notes(updated_at)、reminders(next_fire_at)、task_events(task_id, occurred_at)。

## 7. 提醒调度设计

- Rust 后端维护单一调度服务；SQLite reminders 是持久化来源。
- 启动时加载 due reminders，计算并校正 next_fire_at。
- 到期时先在事务内 claim occurrence（通过唯一 occurrence_key 防止重复），再调用通知适配器；记录成功/失败结果。
- 重试策略必须有限且可观察，不能无限弹窗。
- 系统恢复、时区变化、系统时间跳变时执行 reconciliation。
- 重复规则需明确处理 DST 缺失时间和重复时间；第一版建议使用用户本地 IANA/Windows 时区映射，并在测试中覆盖边界。
- 电脑关机期间无法保证即时提醒；重新启动后按产品策略补发仍有意义的提醒，过期很久的提醒应汇总而不是连续轰炸。
- 通知点击携带 task_id/note_id 深链，前端尚未初始化时由 Rust 暂存路由请求。

## 8. 数据一致性与事件

- 所有业务写入经过 Rust domain service 和 repository。
- 多表操作使用 SQLite transaction。
- TaskEvent 与任务状态变更在同一事务写入。
- 前端收到领域事件后刷新对应查询；事件丢失时可重新从数据库读取。
- 自动保存采用 debounce + 显式 flush；应用退出前等待有限时间完成持久化。

## 9. 安全与隐私

- 不暴露任意 SQL command。
- Tauri capabilities 仅授权窗口所需命令。
- 前端输入通过 Rust DTO 校验。
- 日志只记录实体 ID、错误码和技术上下文，不记录便签正文。
- 备份文件应在用户指定位置创建；恢复前校验 schema version 和 SQLite integrity_check。

## 10. 技术验证与选型约束

正式实现前需用当前稳定版 Tauri 2 API 验证：
- 多窗口透明/无边框和拖动区域行为。
- Windows 任务栏/托盘图标交互。
- 单实例和全局快捷键插件行为。
- Windows 通知点击回调。
- Windows 自启动注册与卸载清理。
- WebView2 安装和离线安装包策略。

所有依赖版本必须锁定；不在设计文档中虚构 API 名称。实现时以所选版本的官方文档和编译结果为准。
