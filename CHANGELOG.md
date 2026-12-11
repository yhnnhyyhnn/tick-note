# Changelog

## [Unreleased]

### Fixed
- Abort tray show/hide-all when any native note-window visibility query fails, avoiding an unintended bulk show/hide decision based on an unknown state.

### Fixed
- Abort backup restoration when a native note-window visibility check fails, rather than treating an unknown visibility state as hidden.

### Fixed
- Prepare new note records and their initial hidden floating-window state in one SQLite transaction, avoiding incomplete notes when window-state persistence fails.

### Fixed
- Restore notes from the recycle bin atomically with their floating-window hidden state, preventing partial restores when the window-state update fails.
- Record single-instance management-window activation and close-to-tray hide failures in the shared app diagnostics log.
- Report Windows autostart registry deletion failures instead of falsely confirming that sign-in startup was disabled.
- Record native note-window position restoration and save-before-hide event delivery failures in the shared app diagnostics log.
- Record reminder popup show/focus/build and management UI event delivery failures without changing OS notification delivery or retry semantics.
- Record tray menu, tray click, global shortcut, and notification navigation failures in the shared app diagnostics log instead of silently discarding errors.
- Distinguish management-center cache refresh errors from database restore failures so a committed restore is never reported as failed.
- Fix Rust query-row temporary lifetimes in the reminder scheduler so due/ready reminder rows are fully collected before prepared statements are dropped.
- Refresh management-center data after a successful backup restore even when some floating-note windows report recovery warnings; distinguish partial success from restore failure.
- Persist native note-window recovery, geometry, tray, and reminder-scheduler diagnostics in one rotating app-data log for Windows GUI sessions without a console.
- Keep persisted note visibility hidden until the native window is successfully shown; roll back native visibility when persistence fails.
- Report partial floating-note window cleanup/recreation failures after backup data has been restored, while continuing to recover other notes.
- Make reminder occurrence creation, recurrence advancement, and retry scheduling one rollback-safe SQLite transaction; persist scheduler failures for diagnosis.
- Report startup note-window restore failures and continue restoring other visible notes instead of silently dropping failures.

### Fixed
- Keep tray bulk-show visibility consistent with SQLite: only persist visible state after native show succeeds, and roll back to hidden if persistence fails.

### Fixed
- Preserve the last valid note-window geometry when native geometry reads or SQLite persistence fail; reject invalid snapshots and report persistence errors.

### Fixed
- Keep note pin and compact controls consistent with persisted preferences when a database update fails.

### Fixed
- Keep note windows visible and report an error when persisting their hidden state fails; avoid closing the surface as a fallback.

### Fixed
- Replace verified backup files atomically on the same volume, keeping the previous backup at its destination if the replacement operation fails.

### Improved
- Explain skipped/cancelled reminder deliveries in the management center instead of leaving the latest delivery state blank.

### Fixed
- Cancel already-queued notification retries and snoozes when a reminder is paused or rescheduled, without affecting other reminders on the same task.

### Fixed
- Cancel pending reminder executions and snoozes when tasks are completed or cancelled, and recheck queued notices before native delivery to prevent stale notifications after task state changes.

### Fixed
- Preserve manually paused reminder schedules when restoring deleted tasks; expire overdue schedules and cancel pending deliveries on deletion.

### Fixed
- Recover hidden note-window positions against connected monitor work areas before tray bulk-show, matching the single-note reopen path.

### Fixed
- Keep all workspace navigation icons and the Settings shortcut available when the management sidebar collapses at narrow viewport widths.
- Render the dashboard's fixed weekly trend period as a non-interactive label rather than an inert select button.
- Remove inactive theme and overflow buttons from the management-center toolbar until their actions are implemented.
- Show the correct Settings label in the management-center breadcrumb instead of falling back to Analytics.
- Remove only Tick Note's Windows Run-key autostart value during a full MSI uninstall while preserving the preference during MSI major upgrades.
- Suppress due and pending reminder delivery for archived tasks; unarchiving an active task restores eligibility.
- Restore note windows inside connected monitor work areas when a saved display is disconnected or the window is partially off-screen; retain monitor identity and DPI scale across restarts.
- Allow snoozing a fired one-shot reminder even though its parent schedule is automatically disabled; paused recurring reminders remain ineligible.


本文件记录开发过程中的用户可见变化。当前条目属于 0.1.0 开发基线，不表示该版本已正式发布。

## 0.1.0 — Unreleased

### Added
- Draggable desktop sticky notes with quick editing and automatic saving.
- Task management with list, board, and calendar views.
- Direct task editing from board cards and calendar entries.
- Task sorting by due date, priority, creation time, update time, and title, with ascending/descending direction.
- Categories and tags for tasks and notes.
- Global search across notes and tasks.
- Reminder management, recurring schedules, bounded delivery retries, and durable snooze actions.
- Dashboard metrics, weekly trend, recent notes, and date-range analytics.
- Durable task-state history and historical completion/overdue trends, with an explicit migration-time baseline for existing tasks.
- Recycle bins for notes and tasks.
- SQLite backup and restore workflows.

### Improved
- Monthly recurrence remains anchored to the original schedule date.
- Analytics and weekly summaries use local-calendar boundaries and deterministic daylight-saving-time handling.
- Historical completion counts record each transition into completed; daily overdue counts use the latest task state at the local day boundary. Pre-migration history is not fabricated.
- Restoring a backup refreshes management data and recreates visible note windows.

### Verification status
- Frontend build and automated Rust checks/tests run in CI.
- Windows NSIS/MSI installer packaging runs in CI.
- Real Windows runtime acceptance (install/upgrade/uninstall, WebView2, tray, notifications, multi-monitor/DPI, sleep/resume, and backup/restore) is still pending. See the Windows acceptance checklist.
