# CPR 哨兵（`cpr-sentinel`）项目说明

## 项目定位

- **仓库目录**：`cpr-sentinel/`（独立 Git 仓库，不跟上游同步）
- **二开基线**：基于 `Victor-Tau/cpr-jzjc` `v3.7.2`（`ff08985`，MIT）独立分叉初始化
- **插件标识**：
  - `publisher`: `personal`
  - `name`: `cpr-sentinel`（插件 ID：`personal.cpr-sentinel`）
  - `displayName`: `CPR 哨兵`
  - `main`: `bin/cpr-sentinel`
  - 兼容导入原版 `modeltrace-health-config`（`personal.modeltrace-health`）配置备份 JSON
- **宿主兼容**：Codex Proxy RS（CPR）`>=3.70.0-rc.4, <=3.70.0`（RPC v9，`middleware v7`）

## 目录结构

- `plugin.json`：CPR 插件清单与私有状态命名空间声明
- `backend/`：Rust 后端（`cpr-sentinel`）与内置 `lm-detector`（`lmfpd`）评分内核
- `frontend/`：Vue 3 + TypeScript + Vite 管理前端（`@codex-proxy/ui`）
- `scripts/`：打包（`package.sh`）、产物校验（`verify_artifact.py`）、协议/升级/UI 冒烟测试
- `vendor/lmfpd/`：内置指纹参考库与许可证声明
- `legal/`：第三方组件声明（`NOTICE.md`、`THIRD_PARTY.txt`）
- `docs/`：使用指南与历史设计/验证文档

## 构建与校验

- 后端单测与检查：`cargo fmt --manifest-path backend/Cargo.toml --check`、`cargo test --manifest-path backend/Cargo.toml --locked`、`cargo clippy --manifest-path backend/Cargo.toml --locked --all-targets -- -D warnings`
- 前端检查与构建：`pnpm --dir frontend build`
- 协议冒烟：`python3 scripts/protocol_smoke.py -v`
- 打包（Linux 目标）：`bash scripts/package.sh`（默认 `x86_64-unknown-linux-gnu`，需要 `cargo-zigbuild` 或目标平台原生编译 + `cpr-plugin`）
