# CPR 哨兵（`cpr-sentinel`）开发日志

## 2026-12-28 (Asia/Shanghai) — Phase 1：自定义题库探针、容错时间线与 30 格色条主表

- **需求**：解除 `gpt-6.3-astra` 硬编码，新增自定义题库检测方法（内置糖果推理，支持 `tibo 探针` 等自由配置），实现可容忍 1–2 次偶发概率错误的 RLE 时间线与 30 轮色条存储，并升级账户主表、参数配置与检测报告界面。
- **改动**：
  - 后端：
    - `plugin.json`：新增 `health` 私有状态命名空间（64 条 / 16 MiB / 单条 256 KiB）。
    - `backend/src/probe.rs`：新增自定义题库模型（`ProbeCase`、`ProbeRole`、`ProbeMatchMode`、`ProbeCaseResult`）、内置糖果推理题、答案校验（数字/包含/精确/正则）与单元测试。
    - `backend/src/health.rs`：新增 32 分片 `HealthStore`（含 `index` 索引记录按需加载）、容错时间线投影 `project_timeline`（默认 `tolerantErrors=2`，正常期间偶发 1–2 次异常后续正常自动归入 `blips` 不打断「连续正常」，支持 `streakIgnoreHours`）与每探针最近 30 轮 `ProbeBar` 记录及单元测试。
    - `backend/src/domain.rs`、`backend/src/host.rs`、`backend/src/manager.rs`、`backend/src/progress.rs`、`backend/src/main.rs`：新增 `DetectionMethod::Probe`、可配置 `probeModel`、`timeline` 与 `probeCases` 校验和快照、题库多题逐题执行与观察题失败容错、任务完成后自动写入 `HealthStore`、暴露 `GET api/health` 并在 `api/progress` 附带 `healthRevision`。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补全题库、时间线与健康状态类型及 `api.health()`。
    - `frontend/src/components/HealthCell.vue`：新增账户行健康单元格（`全部正常 / 已降智 / 偶发观察`、`正常 X/Y 套`、`状态时长`、`连续正常` + 容错徽标、各探针 30 格胶囊色条与悬停详情）。
    - `frontend/src/components/Settings.vue`、`frontend/src/App.vue`、`frontend/src/style.css`：新增「检测请求 → 探针默认模型」、「降智检测 → 2×2 四方法卡片」、独立「题库与时间线」配置区（容错参数 + 题目增删改排序）、账户表 `<HealthCell>` 集成与报告「题库逐题判定」区块；修复浏览器实测发现的「题库与时间线」图标缺失（补 `.probes --icon-color`）及侧栏选中项 hover 对比度问题。
- **验证**：
  - 前端 `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过，产物输出 `dist/index.html`、`dist/app.css`、`dist/app.js`。
  - `node scripts/api_smoke.mjs` 通过。
  - 浏览器模拟实测（本地模拟 `codexProxyPlugin` 桥接，1440×900 桌面端与 390×780 移动端）：验证了 4 类账户状态（全部正常+容错1+双30格色条、长邮箱降智、偶发观察 1/3、未检测）、报告逐题判定弹窗、参数配置 2×2 方法卡片、探针默认模型、新增自定义题目并保存全流程，零控制台报错；发现并修复了 `.probes` 图标色和选中态 hover 对比度缺陷后重新构建通过。
- **未验证项 / 限制**：当前本机未安装 Rust 工具链（`cargo`/`rustc` 不可用），尚未执行 `cargo test`、`cargo clippy`、`protocol_smoke.py` 运行时回归与 Linux 目标打包；已在代码层完整核对 `DetectionMethod` 分支与字段一致性，需在含 Rust 环境或推送到 GitHub 后由 `.github/workflows/build.yml` 完成编译与打包验证。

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
