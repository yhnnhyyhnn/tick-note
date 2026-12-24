# Tick Note

Tick Note 是一款面向 Windows 的桌面便签与轻量任务管理应用，采用本地优先设计。桌面浮动便签是快速记录入口，管理中心负责任务、提醒、组织和统计。

## 当前功能

- **桌面便签**：多窗口浮动便签，支持拖动、缩放、置顶、主题、透明度、紧凑模式和自动保存。
- **任务管理**：任务状态、优先级、截止时间、分类、标签、便签清单、回收站和历史统计。
- **提醒**：一次性、提前和周期提醒；持久化执行记录、稍后提醒、失败重试及 Windows 通知。
- **管理中心**：总览、便签、任务、日历/看板、提醒、统计和设置。
- **Windows 集成**：系统托盘、单实例唤起、全局快捷键、开机后台启动。
- **数据安全**：SQLite 本地存储、版本化迁移、备份校验与恢复。

## 技术栈

- Tauri 2：Windows 桌面窗口、托盘和系统集成
- Vue 3 + TypeScript + Vite：管理中心与便签界面
- Rust：桌面生命周期、任务/提醒调度和数据访问
- SQLite：本地持久化、迁移和统计数据

## 仓库结构

- `src/` — Vue 前端应用与样式
- `src-tauri/src/` — Rust/Tauri 命令、窗口生命周期、提醒调度和存储逻辑
- `src-tauri/migrations/` — SQLite 版本迁移脚本
- `src-tauri/capabilities/` — Tauri 权限配置
- `src-tauri/windows/fragments/` — Windows MSI 安装/卸载集成片段
- `src-tauri/icons/` — 应用图标
- `tests/` — 前端纯逻辑回归测试
- `docs/product/` — 产品需求与交互规格
- `docs/architecture/` — 技术架构与原型验证资料
- `docs/development/` — 开发路线与交付记录
- `docs/user-guide.md` — 用户指南
- `docs/windows-acceptance-checklist.md` — Windows 真机验收清单

## 本地开发

环境要求：Node.js 22、Rust stable、Windows 10/11 和可用的 Microsoft WebView2 Runtime。

```powershell
npm ci
npm run tauri -- dev
```

前端单独开发：

```powershell
npm run dev
```

## 自动化验证

```powershell
npm run build
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```

Windows 安装包由 Tauri 构建：

```powershell
npm run tauri -- build --bundles nsis,msi
```

GitHub Actions 的完整 CI 包含前端构建、Windows Rust 检查/测试、NSIS/MSI 安装包构建和产物上传。为减少每个 PR 都运行完整 CI 的频率，仓库当前采用**累计合并 5 个 PR 后触发一次完整 CI**；需要紧急验证时仍可从 Actions 手动触发。

## 交付状态与验收原则

CI 构建成功只证明代码通过自动化检查并能生成安装包，**不等于 Windows 真机验收通过，也不等于正式发布**。安装、升级、卸载、托盘、通知、开机启动、单实例、多显示器/DPI、睡眠唤醒、备份恢复等项目必须按 [Windows 验收清单](docs/windows-acceptance-checklist.md) 在实际 Windows 设备上逐项验证并记录。

## 文档

- [产品需求规格](docs/product/requirements.md)
- [技术架构](docs/architecture/technical-design.md)
- [原型验证计划](docs/architecture/prototype-validation.md)
- [开发路线图](docs/development/roadmap.md)
- [用户指南](docs/user-guide.md)
- [变更记录](CHANGELOG.md)
- [Windows 验收清单](docs/windows-acceptance-checklist.md)
- [Windows Release 流程](docs/release-process.md)
