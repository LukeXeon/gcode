# GCode 开发与自举迭代指南

本文件会在 GCode 会话第一轮由 `context` 自动加载。当你正在 **通过 GCode 自身开发和迭代 GCode** 时，请严格遵守以下标准流程。

## 1. 自举开发的核心约束

- **禁止在开发/测试过程中直接杀掉或重启正在运行的 `/Applications/GCode.app`**。当前对话的 MCP 服务运行在它里面，直接结束进程会导致本轮通信立即断开。
- **不要在自举开发时运行 `pnpm tauri dev`**。GCode 启用了 `tauri-plugin-single-instance`，直接拉起新实例不会替换旧进程，还可能干扰端口或窗口焦点。
- **修改完成后先做静态检查与单元测试，只在用户明确要求打包/重启时再执行无缝重启流程**。

## 2. 标准开发与验证步骤

1. **后端共享类型变更**：如果修改了 `src-tauri/src/core/types.rs` 中的结构体或枚举，先重新生成 TypeScript 绑定：
   ```bash
   pnpm bindings
   ```
2. **前端检查与测试**：
   ```bash
   pnpm exec tsc --noEmit && pnpm test -- --run
   ```
3. **后端检查与测试**：
   ```bash
   cd src-tauri && cargo test --lib && cargo check --features probe --bin gcode-probe
   ```
   涉及 MCP 协议层或大改动时，补跑完整测试 `cargo test`（含 `mcp_http` 端到端测试）。

## 3. 标准打包与无缝重启流程

当用户要求“打包重启”查看新版时，按以下顺序执行：

1. **（可选）提交并推送改动**：如果用户要求 commit/push，先在构建前完成。
2. **构建签名版 `.app`**：
   ```bash
   pnpm tauri build --bundles app
   ```
   产物路径：`src-tauri/target/release/bundle/macos/GCode.app`（`--bundles app` 跳过 DMG 打包，速度最快）。
3. **执行无缝替换与延迟重启**：
   直接运行项目自带脚本（如果前面刚构建完，可加 `--no-build` 跳过重复构建）：
   ```bash
   ./scripts/restart-app.sh --no-build
   ```
   脚本内部的标准机制：
   - 先用 `ditto` 将新版 `.app` 预拷贝到 `/Applications/GCode.app.new`（保留代码签名且不破坏正在运行的 `/Applications/GCode.app`）。
   - 通过 `perl -MPOSIX=setsid` 派生**完全脱离当前进程组与会话**的后台守护进程，避免旧 GCode 退出清理子进程时把重启脚本一起杀掉。
   - 守护进程先 `sleep 2`（让当前工具调用返回并把最终回复送达用户），再依次执行：
     1. `osascript -e 'tell application "GCode" to quit'` 优雅退出旧进程（等待最多 4 秒，超时再依次 `SIGTERM` / `SIGKILL` 兜底）；
     2. `rm -rf /Applications/GCode.app` 并将 `/Applications/GCode.app.new` 原子重命名为 `/Applications/GCode.app`；
     3. `open -a /Applications/GCode.app` 启动新版。
