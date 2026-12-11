# Tick Note

Tick Note is a Windows desktop sticky-note and lightweight task-management application.

The product is designed around four connected experiences:

- **Desktop notes** — beautiful, draggable floating cards with quick editing and automatic saving.
- **Tasks and reminders** — deadlines, advance reminders, recurring reminders, and overdue handling.
- **Management center** — a single place to organize notes, tasks, categories, and tags.
- **Insights** — completion trends, overdue metrics, and task statistics.

## Product principles

1. Local-first storage; user data remains on the device by default.
2. Notes and tasks are related but distinct concepts. A note can be free-form, represent one task, or contain a task checklist.
3. Hiding a note or closing the management-center window never means deleting data or exiting the app.
4. Reminder scheduling must not depend on a visible frontend window.
5. Windows-native behavior (tray, global shortcuts, notifications, window lifecycle) belongs in the Rust/Tauri layer.
6. Product claims are only considered complete after implementation and repeatable verification.

## Planned technology

- Tauri 2
- Vue 3 + TypeScript + Vite
- Rust
- SQLite

## Repository map

- `docs/product/` — product requirements and interaction specifications
- `docs/architecture/` — architecture decisions, data model, and Windows integration
- `docs/development/` — milestones, verification, and release planning
- `src/` — Vue frontend (to be scaffolded)
- `src-tauri/` — Rust/Tauri backend (to be scaffolded)

## Delivery approach

Development is milestone-based. Each milestone must include code, automated checks where practical, a Windows verification checklist, and a concise record of known limitations. The initial technical spikes focus on:

1. Transparent, frameless, draggable multi-window notes.
2. Tray menu, single-instance management-center activation, and global shortcuts.
3. Background reminders, Windows notifications, and resume-from-sleep reconciliation.

See [the product specification](docs/product/requirements.md), [technical architecture](docs/architecture/technical-design.md), [prototype validation plan](docs/architecture/prototype-validation.md), and [roadmap](docs/development/roadmap.md).

## User and release documentation

- [User guide](docs/user-guide.md)
- [Changelog](CHANGELOG.md)
- [Windows acceptance checklist](docs/windows-acceptance-checklist.md)

The checklist distinguishes automated CI packaging from real Windows runtime acceptance; unchecked items must not be treated as verified.
