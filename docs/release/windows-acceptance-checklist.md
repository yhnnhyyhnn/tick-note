# Windows Release Acceptance Checklist

## Latest CI installer artifact (2026-12-24)

- Workflow run: [51515912071](https://github.com/yhnnhyyhnn/tick-note/actions/runs/51515912071)
- Verified main commit: `35f30bbecc023ac8b3011cd024422ad03eb6546b`
- Artifact: `tick-note-windows-installers`
- Artifact size: 7,455,619 bytes
- Artifact SHA-256: `b7258961a72f35bf2e5d99ed0161598bc0f9037afa83ec2efdbb31aa037de322`
- Artifact expires: 2027-01-07 05:25:37 UTC
- The artifact contains the CI-built Windows NSIS and MSI installers. The checksum above is for the downloaded artifact archive, not for either installer file individually.

The workflow passed frontend tests/build, Rust `cargo check`, Rust tests (146 passed, 0 failed), Windows NSIS/MSI packaging, and artifact upload. This confirms build/test/package success only. It does not prove interactive installation, upgrade, uninstall, or runtime acceptance on a physical Windows device.

Download the artifact from the workflow run above. After downloading, record the exact installer filename and calculate its individual SHA-256 before running the tests. Do not reuse checksums from older artifacts.

Use this checklist with the NSIS and MSI artifacts produced by GitHub Actions. Record the exact artifact name, commit SHA, Windows edition/build, display scaling, monitor layout, and timezone for each test run.


Use this checklist with the NSIS and MSI artifacts produced by GitHub Actions. Record the exact artifact name, commit SHA, Windows edition/build, display scaling, monitor layout, and timezone for each test run.

## Test environment

- Windows edition/build:
- Architecture:
- Tick Note version / commit:
- Installer type and artifact:
- WebView2 Runtime version:
- Display count and scaling:
- Time zone:
- Tester / date:

## Installation and lifecycle

- [ ] Install from a clean Windows user profile with the NSIS installer.
- [ ] Install from a clean Windows user profile with the MSI installer.
- [ ] Launch from Start Menu and confirm the manager appears once.
- [ ] Enable launch at sign-in, sign out/in, and confirm the app starts in the background.
- [ ] Disable launch at sign-in and confirm the startup registration is removed.
- [ ] Close the manager and confirm it hides to the tray without terminating reminders.
- [ ] Use the tray left-click to show/focus the manager.
- [ ] Use the tray right-click menu to open the manager, tasks, settings, create a note, toggle notes, and explicitly quit.
- [ ] Launch a second process and confirm the intended single-instance behavior.
- [ ] Upgrade an existing installation and confirm user data is preserved.
- [ ] Uninstall and confirm the app can be removed cleanly; document the expected data-retention behavior.

## Desktop notes

- [ ] Create multiple notes and edit titles and bodies.
- [ ] Type text and immediately use the note's hide button; reopen and verify the last keystrokes are present.
- [ ] Move and resize notes, restart the app, and verify position and size restoration.
- [ ] Toggle always-on-top and compact mode; restart and verify both preferences are restored.
- [ ] Hide one note, restart, and verify it remains hidden; reopen it and restart again to verify it remains visible.
- [ ] Disconnect a monitor or change display scaling; verify notes are recovered into the visible desktop area.
- [ ] Verify note placement on mixed-DPI monitors.

## Tasks and reminders

- [ ] Move a desktop note to the recycle bin; verify its visible note window must be hidden (and autosaved) first.
- [ ] Restore a deleted note and reopen its floating window; verify content, appearance, and window state are retained.
- [ ] Permanently delete a note and verify it disappears from the recycle bin; linked tasks must remain intact.
- [ ] Verify a deleted note cannot be reopened from stale note-window actions.

- [ ] Create, rename, and delete tags in Settings; verify deleting a tag leaves tasks intact.
- [ ] Assign multiple tags to a task, save, restart, and verify tag associations persist in task list and board views.
- [ ] Verify deleting a tag removes its task associations without deleting task records.

- [ ] Open reminder management; verify task title, next trigger, recurrence, lead time, and enabled state.
- [ ] Pause a reminder and verify it no longer fires; resume it and verify the next future occurrence fires.
- [ ] Delete a reminder and verify it no longer appears or fires.
- [ ] Search tasks by title and description; combine search with each status filter in list and board views.
- [ ] Create, edit, and save a task title, description, status, priority, category, and due date; restart and verify persistence.
- [ ] Move a task to the recycle bin, verify its reminders stop and are excluded from reminder management, restore it, and verify it returns to the active list.
- [ ] Permanently delete a task from the recycle bin and verify it cannot be restored.
- [ ] Create a task with a one-time reminder and verify delivery.
- [ ] Create daily, weekly, and monthly reminders and verify the next occurrence.
- [ ] Test a monthly reminder anchored on the 29th, 30th, and 31st.
- [ ] Test a reminder across a daylight-saving spring-forward gap and fall-back overlap in a DST-observing timezone.
- [ ] Suspend/resume Windows across a scheduled reminder and verify stale occurrences are skipped without losing the next future occurrence.
- [ ] Confirm duplicate notifications are not delivered for the same occurrence.
- [ ] Click a notification and verify it opens the exact task in the manager.
- [ ] Complete or cancel a task and verify its reminders stop.

## Data safety and analytics

- [ ] Export a backup, create additional records, restore the backup, and verify a full round-trip.
- [ ] Attempt to restore a corrupt or unsupported backup and verify the live database remains intact.
- [ ] Verify the completion-rate metric excludes cancelled tasks.
- [ ] Verify categories, task status, due dates, and note contents survive restart and upgrade.

## Release evidence

For every failed or blocked item, record reproduction steps, expected behavior, actual behavior, logs/screenshots, and the artifact commit SHA. Do not mark a release as Windows-verified while any applicable P0 item remains unchecked.
