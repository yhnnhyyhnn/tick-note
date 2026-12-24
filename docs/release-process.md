# Windows Release 流程

本项目将自动化构建、Windows 真机验收和正式发布分开管理。Release workflow **只创建 Draft（草稿）Release，不会自动公开发布**。

## 发布前门禁

1. 确认目标 commit 已合入 `main`，并且该精确 commit 已通过完整 CI（前端测试/构建、Rust check/tests、NSIS/MSI 构建和产物上传）。
2. 在真实 Windows 设备完成 [Windows 验收清单](../windows-acceptance-checklist.md) 中适用的安装、升级、卸载、托盘、便签、通知、启动、DPI、多显示器、睡眠唤醒和备份恢复测试。记录 Windows build、设备/显示器/DPI、commit、结果及证据。
3. 修复所有阻断发布的问题；明确记录未解决的非阻断问题和兼容性限制。
4. 将 `CHANGELOG.md` 的 `Unreleased` 内容整理为带日期的版本章节，例如 `## [0.1.0] — 2026-12-24`，并保留新的空 `Unreleased` 区域。
5. 确认 `package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml` 的版本一致，并将对应版本 tag（例如 `v0.1.0`）指向已验收的 commit。

## 创建 Release 草稿

1. 推送并核对版本 tag。
2. 打开 GitHub Actions → **Draft Windows Release** → Run workflow。
3. 在 **Use workflow from** 中选择刚创建的版本 tag（不是 `main`），输入相同的 `tag_name`，例如 `v0.1.0`。
4. Workflow 会校验 tag/ref、三处版本号和已日期化的 changelog，然后执行 `npm ci`、前端构建/测试、Rust 检查/测试、NSIS/MSI 构建。
5. 成功后创建一个 GitHub Draft Release，并附加 NSIS `.exe`、MSI `.msi` 和 `SHA256SUMS.txt`。校验和针对各安装包文件本身。
6. 人工检查草稿中的版本、生成的说明、安装包、哈希和真机验收记录；确认后再在 GitHub Release 页面点击 **Publish release**。

## 安全与当前限制

- Workflow 要求 tag 已存在且必须从该 tag 启动；不会替用户创建或移动 tag。
- Workflow 创建 Draft，不会自动发布公开 Release。
- 当前 workflow 不对安装包进行 Authenticode 代码签名；如决定签名，需先配置受保护的证书/签名服务与时间戳，再将签名校验纳入发布门禁。
- GitHub Actions 构建成功不能替代 Windows 真机验收。当前验收清单仍未完成时，不应将草稿升级为正式发布。
- 若 Release workflow 或真机验收失败，修复后应创建新的版本候选 tag，不要移动已用于构建的 tag。
