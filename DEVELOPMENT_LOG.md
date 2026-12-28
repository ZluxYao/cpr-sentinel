# CPR 哨兵（`cpr-sentinel`）开发日志

## 2026-12-28 (Asia/Shanghai) — 独立仓库初始化（v0.1.0）

- **需求**：从 `https://github.com/Victor-Tau/cpr-jzjc` 克隆并以独立仓库 `cpr-sentinel`（显示名「CPR 哨兵」）开启二次开发，不与上游同步，可与原版插件在 CPR 共存。
- **改动**：
  - 将克隆目录重命名为 `cpr-sentinel/`，移除原上游 `.git` 并全新初始化本地 Git 仓库（`main` 分支，基线来自 `Victor-Tau/cpr-jzjc` `v3.7.2` / `ff08985`）。
  - 更新插件标识与版本为 `v0.1.0`：`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`backend/src/main.rs`、`backend/src/banks.rs`、`frontend/package.json`、`frontend/index.html`、`frontend/src/components/PassiveHelp.vue`。
  - 更新 `frontend/src/components/Settings.vue`：默认导出 `cpr-sentinel-config.json`（`format: 'cpr-sentinel-config'`、`pluginId: 'personal.cpr-sentinel'`），导入时同时兼容新版与原版 `modeltrace-health-config` 备份。
  - 更新打包与冒烟脚本及 CI：`scripts/package.sh`、`scripts/protocol_smoke.py`、`scripts/verify_artifact.py`、`scripts/upgrade_smoke.py`、`scripts/ui_smoke.mjs`、`.github/workflows/build.yml`。
  - 保留 MIT `LICENSE` 与 `legal/` 声明，在 `legal/NOTICE.md` 和 `README.md` 注明分叉来源；新增 `PROJECT.md`、`TASKS.md`、`DEVELOPMENT_LOG.md`。
- **验证**：
  - `plugin.json` / `backend/Cargo.toml` / `backend/Cargo.lock` / `frontend/package.json` 版本与插件 ID 一致性校验通过（`cpr-sentinel` / `0.1.0`）。
  - 全局静态排查：除 `frontend/src/components/Settings.vue` 中刻意保留的原版配置导入兼容分支外，代码、脚本与 CI 中无残留旧标识。
  - `node scripts/api_smoke.mjs` 通过。
  - `python3 -m py_compile scripts/protocol_smoke.py scripts/verify_artifact.py scripts/upgrade_smoke.py` 语法检查通过。
  - 未执行项：当前沙箱环境未访问本机 Rust 工具链与前端依赖安装网络，尚未执行 `cargo test`、`pnpm build`、`protocol_smoke.py` 运行时测试及 Linux 目标打包。
- **限制**：尚未绑定远程仓库 `origin`；尚未进行 Rust/前端完整编译、Linux 打包或 CPR 宿主机实测。
