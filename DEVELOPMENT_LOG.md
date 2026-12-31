# CPR 哨兵（`cpr-sentinel`）开发日志

## 2026-12-31 (Asia/Shanghai) — `v0.1.47`：「Fast 加速」新增一键将 CPR 的 Fast 档位设为 1x 标准价与恢复默认

- **需求 / 核查**：
  - 用户开启 Team 免费 Fast 后发现 CPR 计费账本与哨兵已用金额按官方 `fast` 价目算成了双倍（`2x`），希望开启免费 Fast 时全部按 `1x` 计费。
  - 核查 CPR 源码（[calculate.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/providers/openai/src/billing/calculate.rs#L178-L265)、[pricing.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-core/src/metering/pricing.rs#L53-L88)、[settings.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-api/src/admin/settings.rs#L340-L455)）：CPR 定价覆盖按 `(provider, model, band)` 全局生效，支持将每个 OpenAI 模型的 `fast / long_fast` 档位单价覆盖为与 `standard / long_standard` 一致（从而 `multiplier = 100%`），且无法按账号套餐单独设价。
- **改动**：
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs) & [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：
    - 新增 `FastPricingStatus`、`analyze_openai_fast_pricing`、`plan_openai_fast_pricing_1x`、`plan_openai_fast_pricing_restore`、`get_pricing_catalog` 与 `update_pricing_models`；
    - 新增无锁管理路由 `POST api/fast-mode/pricing`（总路由 57/64），支持 `status`（查询当前 OpenAI Fast 模型 1x 覆盖进度）、`apply_1x`（将所有含 `fast / long_fast` 档位的 OpenAI 模型覆盖为对应的 `standard / long_standard`，可选含 `ultrafast / long_ultrafast`，保留既有自定义 `standard` 单价与 `multiplierBps`）及 `restore`（仅移除 `fast` 相关档位覆盖，无其他自定义项时 `reset` 还原）；
    - 新增单元测试 `fast_pricing_1x_plan_and_restore_preserve_custom_bands_and_multiplier` 并更新路由单测；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)、[style.css](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/style.css)：
    - 「Fast 加速」弹窗打开时自动读取并展示当前 1x 覆盖进度，提供「一键将 Fast 设为 1x 标准价」「恢复官方 Fast 价格」与「同时含 Ultrafast」选项；
    - 新增推荐预设 **「仅 Team 开 Fast + 其他禁 Fast（推荐）」**，确保只有免费 Fast 的 Team 走 `priority`，其他付费套餐不会被客户端主动传 `priority` 扣掉双倍真实额度；
  - 版本与文档：补丁版本号递增至 `0.1.47`（[plugin.json](file:///Users/zlux/subPlugin/cpr-sentinel/plugin.json)、[Cargo.toml](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.toml)、[Cargo.lock](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.lock)、[package.json](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/package.json)），新增 [v0.1.47.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.47.md)，更新 [TASKS.md](file:///Users/zlux/subPlugin/cpr-sentinel/TASKS.md)。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，790ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo test --locked --offline`（91 项单测 + 1 项宿主兼容测试，92/92 全部通过）。
- **未验证项**：未在独立浏览器实机打开弹窗，也尚未在真实 CPR 宿主机实测调用 `/api/admin/settings/pricing/update` 后的实时账单效果，待推送发版后由用户验证。

## 2026-12-31 (Asia/Shanghai) — `v0.1.46`：新增「跨上游加密推理（`encrypted_content`）兼容处理」三档 `attempt` 中间件开关

- **问题 / 需求**：
  - 用户反馈多轮对话跨上游切换至本 CPR 时触发 OpenAI `HTTP 400 invalid_encrypted_content`，希望在**不误剥正常对话内容**的前提下自动剥离无法解密的加密推理块。
  - 核查 CPR 源码（[request.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/providers/openai/src/compat/request.rs#L84-L122)）：CPR 仅在同实例感知 `account_switched == true` 时移除 `reasoning.encrypted_content`，对外部上游带入的密文不感知。
- **改动**：
  - 后端 [domain.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/domain.rs)：新增 `EncryptedReasoningMode`（`off / cross_upstream / always`，默认 `off`）及 `Config.strip_encrypted_reasoning`；
  - 后端 [reasoning_guard.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/reasoning_guard.rs)（新增）、[manager.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/manager.rs)、[main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：
    - 实现 `ReasoningGuard` 挂载于 `attempt` 中间件链首位（位于 `fast_mode` 与 `passive` 之前，关闭时原子短路零开销，冷启动自动按需热读 `control/main`）；
    - `cross_upstream` 模式追踪 `session_key → (last_account_id, ts)`（支持请求头 `x-session-id` / `session-id` / `conversation-id` 及正文 `prompt_cache_key` / `session_id` / `conversation_id`，2 小时 TTL + 8192 条上限自动清理）：本 CPR 同账号正常续聊直接原字节放行，仅在会话未曾由本 CPR 服务（外部上游带入）、切换账号或无会话标识时触发剥离；
    - `strip_encrypted_reasoning_items` 严格仅移除 `type == "reasoning"`、含非空 `encrypted_content` 且未被 `item_reference` 引用的项，绝不触碰用户/助手消息、工具调用/输出及 `compaction` 压缩块，无移除项时返回 `None` 保留原字节；
    - 新增 3 项单元测试验证精准剥离、无改动保原样与跨上游/同号/换号会话状态机；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts) & [Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue)：在「参数配置 → 降智处理」Fast 加速策略下方新增「跨上游加密推理（`encrypted_content`）兼容处理」三档选择下拉与清晰说明；
  - 版本与文档：补丁版本号递增至 `0.1.46`（[plugin.json](file:///Users/zlux/subPlugin/cpr-sentinel/plugin.json)、[Cargo.toml](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.toml)、[Cargo.lock](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.lock)、[package.json](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/package.json)），新增 [v0.1.46.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.46.md)，更新 [TASKS.md](file:///Users/zlux/subPlugin/cpr-sentinel/TASKS.md)。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，774ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo test --locked --offline`（90 项单测 + 1 项宿主兼容测试，91/91 全部通过）。
- **未验证项**：未在独立浏览器实机打开设置页，也尚未在真实 CPR 宿主机跨上游对话实测，待推送发版后由用户开启验证。

## 2026-12-31 (Asia/Shanghai) — `v0.1.45`：「开始账户检测」新增「自定义提示词直测」（当场同步返回完整回复与报错）

- **需求**：用户截图「开始账户检测」弹窗，希望在此直接输入自己的自定义提示词发给选定账号并当场看到返回结果。
- **改动**：
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs) & [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：
    - 新增管理路由 `POST api/accounts/prompt-test`（总路由 56/64）与无副作用直调函数 `host::prompt_test_one`：支持单次 1–10 个账号并行发测（5 路分批）、自定义 User Prompt（上限 16,000 字）、可选 System Prompt（`instructions`）、自定义请求模型、推理深度（`reasoning.effort`）与最大输出 Token（16–16,384）；优先走 `host.model.execute` 缓冲执行并在超限时自动回退流式，结合 `host.remaining_budget()` 预留安全边际防超时；
    - 扩展 `StreamResponse` 捕获未裁切原始回复正文 `raw_text()`、思考过程 `raw_reasoning()`、实际返回 `upstream_model`、`usage`（入/出/缓存/思考 Token）及流内/HTTP 原始报错 `raw_error`；全程不建 `Job`、不写 `HealthStore`、不触发移组改名；
    - 新增单元测试 `stream_response_preserves_raw_text_reasoning_usage_and_model_for_prompt_test` 并更新路由注册单测；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)、[style.css](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/style.css)：
    - 「开始账户检测」弹窗顶部新增「常规检测 / 自定义提示词直测」双模式切换（切至直测自动平滑加宽至 `44rem`），批量选择栏新增「提示词直测」快捷入口（即使常规检测点了「不再弹出」也能直达）；
    - 直测表单支持模型输入 + 懒加载 `datalist` 自动补全、推理深度选择、最大输出 Token、`Ctrl/Cmd + Enter` 快捷发送、可选折叠 System 提示词及 `localStorage` 草稿自动记忆；
    - 弹窗内当场展示每个账号的状态胶囊（`HTTP 200 / 已截断 / 失败 HTTP xxx`）、耗时、实际返回模型、Token 用量、可折叠思考过程、完整回答正文（带一键复制）及失败时的上游原始报错，支持修改提示词后直接「再次测试」；
  - 版本与文档：补丁版本号递增至 `0.1.45`（[plugin.json](file:///Users/zlux/subPlugin/cpr-sentinel/plugin.json)、[Cargo.toml](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.toml)、[Cargo.lock](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.lock)、[package.json](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/package.json)），新增 [v0.1.45.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.45.md)，更新 [TASKS.md](file:///Users/zlux/subPlugin/cpr-sentinel/TASKS.md)。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，664ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo test --locked --offline`（87 项单测 + 1 项宿主兼容测试，88/88 全部通过）。
- **未验证项**：未在独立浏览器实机渲染 CPR 沙箱界面，待推送触发 GitHub Actions 发版后在真实 CPR 宿主机实测自定义提示词当场返回效果。

## 2026-12-31 (Asia/Shanghai) — `v0.1.44`：放开 CPR 宿主版本上限至 `>=3.70.0-rc.4`，支持 CPR 升级后无感自动重启

- **问题 / 根因**：
  - 用户将 CPR 升级至 `3.71.0` 时，因 [plugin.json](file:///Users/zlux/subPlugin/cpr-sentinel/plugin.json) 声明了 `>=3.70.0-rc.4, <=3.70.0`，CPR 重启后拒绝自动启动插件并要求手动确认风险。
  - 核查 CPR 宿主校验源码（[manifest.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-plugin/sdk/src/manifest.rs#L426-L428) 与 [plugins/mod.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-admin/src/model/plugins/mod.rs#L68-L107)）：CPR 仅禁止裸通配符 `*`（`comparators.is_empty()`），允许单下界 `>=3.70.0-rc.4`，且运行时仍严格校验 `manifest v2` / `RPC v9` / 能力版本。
- **改动**：
  - [plugin.json](file:///Users/zlux/subPlugin/cpr-sentinel/plugin.json)：`engines.codex-proxy-rs` 改为 `>=3.70.0-rc.4`，版本递增至 `0.1.44`（同步更新 [Cargo.toml](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.toml)、[Cargo.lock](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.lock)、[package.json](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/package.json)）；
  - [host_compatibility.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/tests/host_compatibility.rs)：补充 `!requirement.comparators.is_empty()` 断言并将 `3.70.1 / 3.71.0 / 3.99.0 / 4.0.0` 纳入支持版本测试；
  - 新增 [v0.1.44.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.44.md)，同步更新 [PROJECT.md](file:///Users/zlux/subPlugin/cpr-sentinel/PROJECT.md) 与 [TASKS.md](file:///Users/zlux/subPlugin/cpr-sentinel/TASKS.md)。
- **验证**：`cargo fmt --check` 与 `cargo test --locked --offline --test host_compatibility`（1/1）通过。
- **未验证项**：待 GitHub Actions 发包后在真实 CPR `3.71.0` 宿主机升级并验证重启自动启动。

## 2026-12-31 (Asia/Shanghai) — `v0.1.43`：「请求日志」诊断详情补全上游原始报错正文、上下游状态码与下游返回信息

- **需求 / 核查**：
  - 用户在「上下游全链路诊断详情」弹窗截图反馈希望更清晰地看到**上游原始报错与状态码**，以及**返回给下游的原始信息**。
  - 核查 CPR 3.70 宿主源码（[wire.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-api/src/admin/observability/wire.rs)、[presenter.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-api/src/admin/observability/presenter.rs#L697) 与 [export/mod.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-api/src/admin/observability/export/mod.rs#L144)）：
    - CPR `/api/admin/usage/records/detail` 仅返回摘要字段（`clientStatusCode`、`upstreamStatusCode`、`websocketCloseCode`、`errorKind`、`errorCode`、`message`、`upstreamError`），不包含完整上游原始报错响应正文；
    - 完整受控错误正文（上游原始错误 JSON 与本地原因链 `errorDetails`）存储在 CPR `/api/admin/operations/errors?requestId=...`；
    - **宿主真实限制**：CPR 不落库返回给下游客户端的完整响应正文 JSON（尤其 SSE 场景已先下发 `HTTP 200` 响应头，错误经流内事件下发），数据库仅留存 `clientStatusCode`、`errorKind`、`errorCode`、`message` 及尝试级 `downstreamCommitted`。
- **改动**：
  - 后端 [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs#L437-L473)：
    - 增强 `GET api/logs/detail`：当记录为异常结局、多轮尝试（`attemptCount > 1`）或存在 `upstreamError` 时，自动按 `requestId` 并联调用 `host::ops_errors`（30 天范围、最多 50 条）并将结果挂载至响应的 `opsErrors` 字段（查询失败或无数据时降级为 `[]`，不影响主详情加载）。
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts#L632-L696) & [LogsView.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/LogsView.vue)：
    - 顶部状态条新增 `下游 HTTP <clientStatusCode> → 上游 HTTP <upstreamStatusCode>`（含 `WS <websocketCloseCode>`）直观状态流；
    - 左侧「下游部分」新增独立「返回给下游的信息」卡片，集中展示 `HTTP 状态码`、`errorKind`、`errorCode`、`message` 与一键复制；当 `HTTP 200` 且请求失败/未完成时明确标注 SSE 流头已先返回 200、错误经流内事件下发，并如实注明 CPR 不落库完整下游响应正文 JSON；
    - 右侧「上游部分」完整展开 `upstreamStatusCode`、`websocketCloseCode` 及 `upstreamError` 全部字段（`code`、`errorType`、`message`、`param`、`lastEventType`、`closeReason`）并支持一键复制；
    - 新增「上游原始报错正文与本地原因链」专区，将 `opsErrors[].errorDetails` 自动美化格式化为可滚动代码块并支持逐条复制；多轮尝试时在「上游尝试轨迹」中按 `attemptIndex` 关联对应原始报错；
    - 弹窗底部新增可折叠「查看详情原始 JSON」抽屉与一键复制按钮。
  - 版本与文档：补丁版本号递增至 `0.1.43`（[plugin.json](file:///Users/zlux/subPlugin/cpr-sentinel/plugin.json)、[Cargo.toml](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.toml)、[Cargo.lock](file:///Users/zlux/subPlugin/cpr-sentinel/backend/Cargo.lock)、[package.json](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/package.json)），新增 [v0.1.43.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.43.md)，同步更新 [TASKS.md](file:///Users/zlux/subPlugin/cpr-sentinel/TASKS.md)。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，740ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo test --locked --offline`（86 项单测 + 1 项宿主兼容测试，87/87 全部通过）。
- **未验证项**：
  - 未在独立浏览器实机打开 CPR 沙箱 iframe 渲染页面（该插件依赖 CPR `window.codexProxyPlugin` v2 宿主桥接），待推送触发 GitHub Actions 打包并在真实 CPR 宿主机验证实际弹窗视觉效果与真实 `opsErrors` 原始正文渲染。

## 2026-12-31 (Asia/Shanghai) — `v0.1.42`：修复「请求日志」排除测试 Key 先分页再隐藏导致每页仅剩几条与总数虚高

- **问题 / 根因**：
  - 用户截图反馈在「请求日志」选「今日 + 仅失败 + 排除测试 Key」时，`30 条/页` 仅显示 3 条（已隐 27），`100 条/页` 仅显示 10 条（已隐 90），且总数仍显示包含测试 Key 的 `669 条` / 23 页。
  - 核查 [LogsView.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/LogsView.vue) 与 CPR `/api/admin/usage/records` 源码（[query.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-api/src/admin/observability/query.rs#L33-L46)）：CPR 原生接口不支持反向排除某个 Key，旧实现先按 `pageSize=30` 拉 1 页再在前端隐藏测试 Key，导致当 90% 失败来自探针 Key 时每页严重残缺、页数与总数失真。
- **改动**：
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs) & [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：
    - 新增 `collect_filtered_log_page`、`usage_records_excluding_key` 与 `ops_errors_excluding_key`，并在 `GET api/logs/requests` 与 `GET api/logs/upstream-errors` 接入 `excludeProbeKey=1` 参数；
    - 后端按 CPR 最大页宽（`100` 条/页、4 路并发、上限 25 页）过滤测试 Key 并**补齐完整的 `pageSize` 条真实业务记录**；当窗口原始总量 `≤ 1,200` 条时全量扫完返回**精确 `total` 与精确 `hiddenProbeCount`**，超过阈值时凑满当前页即停并按实测非探针占比估算返回 `totalApproximate: true`；页码越界自动钳制至末页；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[LogsView.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/LogsView.vue)：
    - 两个日志视角均将 `excludeProbeKey: hideProbeKey` 透传给后端，切换「排除测试 Key」自动回到第 1 页重新向后端补齐拉取；
    - 总数展示按 `totalApproximate` 区分「共 N 条」与「约 N 条」，测试 Key 开关旁显示后端返回的 `已排 N`；同步用 `suppressPageWatch` 避免钳制回写 `page` 触发重复请求；
  - 测试与版本：在 `host.rs` 新增 `collect_filtered_log_page_backfills_full_pages_and_exact_total` 单元测试（模拟用户截图同款 669 条含 90% 探针数据，验证第 1 页补满 30 条、总数精确 67、第 3 页 7 条及越界钳制）；版本号递增至 `0.1.42`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 [v0.1.42.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.42.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，822ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo test --locked --offline`（86 项单测 + 1 项宿主兼容测试，87/87 全部通过）。
- **未验证项**：尚未推送触发 GitHub Actions 发版，待推送升级后在真实 CPR 宿主机验证「今日 + 仅失败 + 排除测试 Key」满页与精确总数表现。

## 2026-12-31 (Asia/Shanghai) — `v0.1.41`：新增按套餐 / 单号自动 Fast / Ultrafast 加速（`attempt` 中间件无侵入注入，用户照常走「正常」分组）

- **需求 / 背景**：
  - 用户希望仅给 Team 账号开启 Fast（或 Ultrafast，因 Team Fast 免费），同时让所有下游用户继续只走「正常」分组而不必修改任何用户 API Key 的分组授权，也不影响同组内的 Plus / Pro 账号。
  - 核对 CPR 宿主源码（[scope.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-core/src/account/scope.rs#L448-L462) 与 [provider/mod.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/providers/openai/src/provider/mod.rs#L924-L1005)）：CPR 原生分组 `fast_mode` 仅合并当前 Key 授权范围内的分组，且 OpenAI `attempt` 中间件执行在选定 `account_id` 之后、发往上游之前，可精准按选中账号改写正文 `service_tier`。
- **改动**：
  - 后端 [domain.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/domain.rs)：新增 `FastModeTier`（`default / fast / ultrafast / disabled`）与 `FastModeConfig`（`enabled` 默认 `false`、`defaultMode`、按套餐规则 `tiers` 默认 `team5x/team=fast` 其余 `default`、单号覆盖 `accounts`）并挂入 `Config.fast_mode` 与校验逻辑；
  - 后端 [fast_mode.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/fast_mode.rs)（新增）：实现线程安全 `FastModeController`（未开启时原子短路零开销、内存缓存 `account_id -> plan_type` 并带 30s 冷却自动刷新新号、跳过内部探测/`/admin/`/`audio-probe-`/`guardian_housekeeper`）及零依赖保序顶层 JSON 补丁器 `patch_service_tier_preserving_order`（仅改写或追加顶层 `service_tier`，完整保留原始请求体字段顺序与嵌套结构）；
  - 后端 [manager.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/manager.rs) & [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：将 `FastModeController` 挂载到 `Manager`/`Runtime` 与 `.middleware(...)`（位于 `passive.inspect` 之前），在配置加载/保存与账户目录拉取时热更新，新增 `POST api/fast-mode/account` 管理路由（总路由 55 条 ≤ 64 上限）并补齐路由单测；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)、[style.css](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/style.css)：
    - 主页工具栏新增「Fast 加速」按钮与弹窗（总开关、3 个一键预设「仅 Team 开 Fast」「仅 Team 开 Ultrafast」「全部关闭」、8 档套餐下拉与实时生效账号数预览）；
    - 主表「状态 / 负载」列权重下方在生效时展示紧凑加速胶囊（`Fast` / `Ultrafast` / `禁Fast`），点击直达该号设置；
    - 单号「账户设置」弹窗新增「Fast / Ultrafast 加速覆盖」下拉；「参数配置 → 降智处理」同步展示完整套餐 Fast 配置与一键清空单号覆盖；
  - 测试与版本：新增 6 项 Rust 单元测试与 `protocol_smoke.py` 端到端二进制中间件回归 `test_fast_mode_attempt_middleware_injects_team_and_per_account_override`；版本号递增至 `0.1.41`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 [v0.1.41.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.41.md)，同步更新 `TASKS.md`。
- **验证**：
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo test --locked --offline`（85 项单测 + 1 项宿主兼容测试，86/86 全部通过）；
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，714ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 端到端冒烟：`protocol_smoke.py` 新增 `test_fast_mode_attempt_middleware_injects_team_and_per_account_override` 针对真实编译二进制验证 Team 注入 `priority`、Plus 原样 `preserve`、单号覆盖 `ultrafast` 与清空恢复全部通过（`2.716s`）。
- **未验证项**：
  - 尚未在独立浏览器页面走查新版 Vue 界面（该插件前端运行在 CPR 宿主的 `window.codexProxyPlugin` v2 沙箱协议内），也尚未推送至 GitHub Actions 打包 Linux 产物并在真实 CPR 宿主机实测。

## 2026-12-31 (Asia/Shanghai) — `v0.1.40`：智能自适应流式/缓冲执行切换，并修复 `main` 分支 CI 模拟宿主校验

- **问题 / 根因**：
  - 推送 `v0.1.39` 后，`v0.1.39` 标签发布构建（`Build plugin #85`）全部通过并成功发布 Release，但 `main` 分支构建（`Build plugin #86`）在 `scripts/verify_artifact.py` 步骤失败。
  - 本地复现确认根因：`main` 构建设置了 `CPR_RELEASE_BUILD=0`，会额外运行 `verify_artifact.py` 用本地模拟宿主 `scripts/protocol_smoke.py` 跑一次端到端探测；`v0.1.39` 将 `default_max_concurrency()` 改为 `0` 后默认调用 `host.model.execute`，而 `protocol_smoke.py` 的模拟宿主此前仅实现了 `host.model.execute_stream`，直接抛出 `AssertionError: Unhandled host callback: host.model.execute`。
  - 同时核对 CPR 3.70 宿主源码（[callback/dispatch.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-plugin/runtime/src/callback/dispatch.rs#L195) 与 [callback/model.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-plugin/runtime/src/callback/model.rs#L129-L438)）：真实宿主原生支持 `host.model.execute` 且权限与 `execute_stream` 一致，因此已发布的 `v0.1.39` 在真实 CPR 上可用；但单账号或小批量（≤16 账号）探测走流式更能保留实时字节进度与超时截断正文抢救。
- **改动**：
  - 后端 [manager.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/manager.rs) & [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs)：改为按本波实际并发数自适应切换（`let prefer_buffered = limit > 16;` 通过 `ExecuteOverrides.prefer_buffered` 传入）——本波同时探测 `≤ 16` 个账号保持 `host.model.execute_stream`（实时字节进度 + 超时正文抢救），`> 16` 个账号并发自动切 `host.model.execute`（突破 16 路流句柄限制，最高 100 路全并发，超 1 MiB 自动回退流式）；
  - 前端 [Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue)：更新「并行检测数」悬停说明以准确反映自适应流式/缓冲机制；
  - 测试 [protocol_smoke.py](file:///Users/zlux/subPlugin/cpr-sentinel/scripts/protocol_smoke.py)：为模拟宿主补齐 `host.model.execute` 实现与延迟支持，修正默认并行数断言，并新增 `test_high_concurrency_wave_uses_buffered_execute_and_falls_back_on_capacity` 回归测试（20 账号全并发 + `capacity` 回退流式）；
  - 版本与文档：升级至 `0.1.40`，新增 [v0.1.40.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.40.md)，同步更新 `TASKS.md`。
- **验证**：
  - 后端：`cargo fmt --check` 通过、`cargo test --locked --offline`（80/80 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo build --locked --offline` 通过；
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，684ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 端到端冒烟：`protocol_smoke.py` 4 项关键回归（含 20 路高并发缓冲执行与 `capacity` 回退流式）及 `verify_artifact.py` 模拟宿主单测路径全部通过；CI 版本一致性脚本检查通过。
- **未验证项**：待推送后复核 GitHub Actions `main` + `v0.1.40` 双构建绿灯，并在真实 CPR 宿主机实测大批量并发探测。

## 2026-12-31 (Asia/Shanghai) — `v0.1.39`：突破 16 路并发流限制，支持「不限排队（0）」或自定义 `1–100` 并行检测数

- **需求 / 问题**：用户反馈检测排队太慢，希望像此前 `sub2api` 插件一样可不排队或自由设置高并发数。
- **调研结论**：
  - `sub2api/plugins/account-monitor` 手动测试支持 `1–100` 并发且自动检测独立并行；
  - 核对 CPR `3.70.0` 宿主源码（[callback/model.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-plugin/runtime/src/callback/model.rs#L39) 与 [rpc/contract.rs](file:///Users/zlux/subPlugin/refs/codex-proxy-rs-zyycn/backend/crates/gateway-plugin/runtime/src/rpc/contract.rs#L35-L42)）：只有 `host.model.execute_stream` 受限于 `MAX_MODEL_STREAMS_PER_CALL = 16`，而缓冲执行接口 **`host.model.execute`** 不占用 `model_streams` 槽位（单次回调允许 320 个宿主调用、1 MiB 缓冲），完全可支撑 100 路同时探测。
- **改动**：
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs)：`execute` 对题库 / 音频 / `top_p` 及高并发（`max_concurrency == 0 || > 16`）自动改用 `host.model.execute` 缓冲执行（共用 `ModelEventBatch` 解码逻辑），若返回 `"requires streaming"` 自动回退 `host.model.execute_stream`；低并发指纹检测保持流式以保留超时部分正文抢救与现有冒烟兼容；
  - 后端 [domain.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/domain.rs) & [manager.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/manager.rs)：`max_concurrency` 放开至 `0..=100`（`0` 表示不限排队，实际并发上限 `MAX_PROBE_CONCURRENCY = 100`；新配置默认值改为 `0`）；
  - 前端 [Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue) & [App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)：「并行检测数」输入放开至 `0–100` 并更新说明；主页「检测队列」概览卡展示当前并行上限胶囊，队列条新增「调整并行数」快捷跳转；
  - 版本与文档：升级至 `0.1.39`，新增 [v0.1.39.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.39.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，607ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo test --offline`（80/80 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo fmt --check` 通过。
- **未验证项**：待推送并在真实 CPR `3.70.0` 宿主机升级 `v0.1.39`、将「并行检测数」设为 `0`（不限排队）或 `50–100` 实测大批量同时检测耗时与宿主稳定性。

## 2026-12-31 (Asia/Shanghai) — `v0.1.38`：修复请求日志将 `running` 误显为「失败」与成功行误显「未分类」，默认筛选改为「近 3 小时 + 仅失败」

- **问题 / 需求**：用户实测 `v0.1.37`「请求日志」截图反馈：正在进行的 HTTP 200 请求被误标为红色「失败 · 未分类」，成功行也带「未分类」；希望默认筛选改为「近 3 小时 + 仅失败」，且优化最右侧「用量 / 耗时」列避免裁切。
- **根因**：
  1. CPR `RequestOutcome` 包含 `"running"`（进行中），旧 `outcomeBadge` 未匹配该值而落入默认分支返回「失败」；
  2. CPR `UsageListRecord::error_origin()` 无错误证据时恒返回 `"unknown"`，旧 `originBadge` 未判断终态导致成功/进行中行也展示「未分类」。
- **改动**：
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs)：`append_time_range_query` 新增 `"3h"`（3 小时）窗口支持并更新单测；
  - 前端 [LogsView.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/LogsView.vue)：
    - `outcomeBadge` 补充 `"running"` → 蓝色脉冲「进行中」；新增 `isErrorOutcome` 仅在 `failed | incomplete | rejected` 时显示 `originBadge` 与行首红条；
    - 默认筛选改为 `range = '3h'`（近 3 小时）+ `statusFilter = 'error'`（仅失败）；
    - 收紧表头与四列最小宽度避免桌面端右侧「用量 / 耗时」列裁切；
  - 版本与文档：升级至 `0.1.38`，新增 [v0.1.38.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.38.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo test --offline`（80/80 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo fmt --check` 通过。
- **未验证项**：待推送并在真实 CPR 宿主机升级 `v0.1.38` 后复核进行中请求显示与默认 3h 仅失败列表。

## 2026-12-31 (Asia/Shanghai) — `v0.1.37`：新增「请求日志（上下游全链路）」页面，清晰拆解下游与上游视图

- **需求**：用户反馈原版日志查看不够清晰，希望新增日志模块并明确拆分为「下游部分」与「上游部分」。
- **改动**：
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs) & [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：
    - 新增无锁管理路由 `GET api/logs/requests`（透传 CPR `/api/admin/usage/records` 并附带 `probeKeyName` 供前端一键排除检测 Key 探针日志）、`GET api/logs/detail`（透传 `/api/admin/usage/records/detail` 获取完整上下游明细与 `attempts[]` 重试轨迹）、`GET api/logs/upstream-errors`（透传 `/api/admin/operations/errors` 专注上游中间失败与换号重试）；总路由 54 条（≤ 64 上限），并新增查询参数校验单测确保严守 CPR `deny_unknown_fields` 与时间/状态互斥规则；
  - 前端 [LogsView.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/LogsView.vue)（新增）、[types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)：
    - 顶部导航新增「请求日志」页，支持「上下游全链路」与「仅看上游异常」双视角、时间范围（1h/今日/24h/7d）、状态、故障归属、账号/Key/模型筛选、默认排除检测 Key 与 10 秒自动刷新；
    - 列表页明确左右分栏展示「↓ 下游部分（客户端 → 网关）」与「↑ 上游部分（网关 → 账号池）」以及用量/耗时/TPS/缓存率；
    - 点击行弹出「上下游全链路诊断详情」弹窗：左右双卡对比下游与上游全字段、阶段耗时瀑布条、上游原始错误结构及每次上游尝试 `attempts[]` 时间线；
  - 版本与文档：递增补丁版本至 `0.1.37`（`plugin.json`、`backend/Cargo.toml`、`frontend/package.json`），新增 [v0.1.37.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.37.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo test --offline`（79 项单测 + 1 项 `host_compatibility`，80/80 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo fmt --check` 通过。
- **未验证项**：待推送并在真实 CPR `3.70.0` 宿主机升级 `v0.1.37` 后验证真实请求日志上下游分栏与详情弹窗表现。

## 2026-12-31 (Asia/Shanghai) — `v0.1.36`：主表每号新增实时「平均 TPS」与「错误率」（近 1 小时滑动窗口 + 当日持久化回退）

- **需求**：用户希望在主页面每个账号行直接看到平均 TPS（输出速率）与错误率，便于直观对比单号质量与稳定性。
- **改动**：
  - 后端 [domain.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/domain.rs) & [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs)：`Account` 新增可选字段 `avgTps`、`errorRate`、`statsRequests`、`statsFailed`、`statsWindow`；
  - 后端 [metrics.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/metrics.rs)：
    - 新增 `compute_decode_ms`（从 `upstream_response_ms`/`latency_ms` 扣除 TTFT 得到纯解码耗时）；
    - `RuntimeMetrics` 新增每号近 1 小时（上限 512 样本）已完成请求窗口，在 `observe_completed` 中先于 RPM 去重记录样本，按输出 Token 加权计算平均 TPS，并按 CPR `observability.rs` 同口径（`Failed | Incomplete` 占比，剔除 `Cancelled`）计算错误率；补齐单测覆盖加权 TPS、剔除取消与 1 小时过期；
  - 后端 [lifecycle.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/lifecycle.rs) & [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：`DailyLifecycleStat` 新增 `decodeMsSum` / `decodeOutputTokens`（向后兼容旧记录）并提供 `enrich_today_perf_fallback`，当账号尚无近 1 小时内存样本时自动以今日持久化/待落盘统计补全 TPS 与错误率（零额外 RPC）；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)、[style.css](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/style.css)、[clipboard.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/clipboard.ts)、[SiwcAccountModal.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/SiwcAccountModal.vue)：
    - 主表「状态 / 负载」列新增 `TPS` 与 `错误率` 紧凑行（按阈值绿/橙/红着色，无样本显示 `—`），悬停提示展示窗口口径、加权速率与 `失败 / 共 N 次` 明细；
    - 修复 `style.css` 中 `tr:has(input:checked)` 误命中调度 `ZSwitch` 导致全部启用行整行变蓝（收窄为 `tr:has(> td:first-child input:checked)`）；
    - 修复 `clipboard.ts` 在 `document.body` `-9999px` 挂载并 `focus()` 导致 `ZDialog` 焦点陷阱与 iframe 滚动闪烁（改为挂载在 `[aria-modal="true"]` 内并 `focus({ preventScroll: true })` 恢复焦点）；
    - 修复 SIWC 授权完成后触发 `cpr-siwc` 热重载期间 `loadSiwcStatus` 短暂返回 `detected: false` 导致列宽/按钮跳变错乱（改为先即时局部合并槽位、900ms 防抖刷新，遇瞬时掉线自动保留视图并 1 秒静默重试）；
  - 版本与文档：递增补丁版本至 `0.1.36`（`plugin.json`、`backend/Cargo.toml`、`frontend/package.json`），新增 [v0.1.36.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.36.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，588ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo test --offline`（78 项单测 + 1 项 `host_compatibility`，79/79 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo fmt --check` 通过。
- **未验证项**：待推送并在真实 CPR `3.70.0` 宿主机升级 `v0.1.36` 后观察真实流量下的每号 TPS 与错误率显示效果。

## 2026-12-31 (Asia/Shanghai) — `v0.1.35`：修复沙箱 iframe 复制失败、主页新增调度启停开关（停调即停测）与操作列宽度自适应

- **需求 / 问题**：
  1. 用户在 CPR 沙箱 iframe 内点击 SIWC 弹窗「复制链接」报「自动复制失败，请手动选中上方链接复制」；
  2. 用户希望主页直接提供开关控制账户停止调度/开启调度，且停止调度后同步停止测试；
  3. 排查用户截图发现开启 SIWC 联动后，主表「操作」列固定宽度 `402px` 导致最右侧设置/删除图标轻微裁切；同时帮用户定位 `405 Method Not Allowed: url: https://codex.zlux.top/responses` 根因是客户端 `base_url` 缺少 `/v1`（命中 CPR 静态 SPA `ServeDir`）。
- **改动**：
  - 前端 [clipboard.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/clipboard.ts)（新增）、[SiwcAccountModal.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/SiwcAccountModal.vue)、[Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue)、[LifecycleView.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/LifecycleView.vue)、[TimelineModal.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/TimelineModal.vue)：所有复制入口统一改用 `copyText`（`navigator.clipboard.writeText` 失败时自动回退 `textarea + document.execCommand('copy')`），SIWC 授权链接框新增点击一键全选；
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs)、[manager.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/manager.rs)、[main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：新增 `set_accounts_enabled`、`cancel_accounts` 与 `POST api/accounts/enabled`（总路由 51 条 ≤ 64 上限），停止调度时调用 CPR `batch-update` 停用并立即取消对应账户的运行中/排队检测任务，后续定时/被动/日志/手动检测均自动跳过 `!enabled` 账户；
  - 前端 [api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)、[style.css](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/style.css)：主表「状态 / 负载」列状态胶囊旁新增紧凑 `ZSwitch` 单号一键启停调度与检测，勾选行时选择栏显示批量「停止调度 / 开启调度」，`canSelect` 放开选择停用账号（`检测所选` 仍仅测 `canDetect` 账号），「操作」列宽随 `siwcActive` 动态调整至 `458px` 修复图标裁切；
  - 版本与文档：递增补丁版本至 `0.1.35`（`plugin.json`、`backend/Cargo.toml`、`frontend/package.json`），新增 [v0.1.35.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.35.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，640ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo test --offline`（78/78 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo fmt --check` 通过。
- **未验证项**：待推送发版并在真实 CPR `3.70.0` 宿主机升级后验证沙箱 iframe 复制按钮、单号/批量调度启停开关与立即停止检测任务效果。

## 2026-12-30 (Asia/Shanghai) — `v0.1.34`：移除 SIWC 联动页与弹窗中冗余的 `encryptionKey` 橙色提醒条

- **需求**：用户实测 `v0.1.33` 成功检测到 `cpr-siwc` 并开启联动后，反馈 `encryptionKey` 橙色提醒条没有必要（`cpr-siwc` 默认基于实例 ID 派生 AES-256-GCM 密钥即可正常安全运行）。
- **改动**：
  - 前端 [Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue) & [SiwcAccountModal.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/SiwcAccountModal.vue)：移除 `!siwcStatus.hasCustomEncryptionKey` 橙色提醒条；
  - 版本与文档：递增补丁版本至 `0.1.34`（`plugin.json`、`backend/Cargo.toml`、`frontend/package.json`），新增 [v0.1.34.md](file:///Users/zlux/subPlugin/cpr-sentinel/docs/releases/v0.1.34.md)，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，597ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 后端：`cargo test --offline`（77 项单测 + 1 项 `host_compatibility`，78/78 通过）、`cargo clippy --locked --offline --all-targets -- -D warnings`（0 警告）、`cargo fmt --check` 通过。
- **未验证项**：待推送并在真实 CPR `3.70.0` 宿主机升级 `v0.1.34` 与 `cpr-siwc v0.1.6` 验证实际页面与跨插件授权联调。

## 2026-12-30 (Asia/Shanghai) — `v0.1.33`：新增 SIWC 双授权插件可选联动（设置页检测开启 + 行内徽章/筛选/授权弹窗透传 `cpr-siwc`）

- **需求**：用户希望保留 `cpr-sentinel` 与 `cpr-siwc` 双插件隔离优势的同时，在哨兵主页面直接看到哪些账号开启了 SIWC 模式并能就地授权/验证/切换通道；且采用 **方式 A（默认关闭，需去「参数配置 → SIWC 联动」检测到 `personal.cpr-siwc` 插件运行中后手动开启）**，对未装 `cpr-siwc` 的用户零打扰。
- **改动**：
  - 后端 [domain.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/domain.rs)：`Config` 新增 `siwc_integration: bool`（默认 `false`，关闭时序列化省略兼容旧配置）；
  - 后端 [host.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/host.rs)：新增 `discover_siwc_extension`（通过 `/api/admin/plugins/extensions` 按页面 ID `cpr-siwc` 与路由精确发现运行中的 `personal.cpr-siwc` 实例）与 `call_siwc_extension`（通过 `/api/admin/plugins/extensions/{instanceId}/{artifactSha256}/{revision}/api/{path}` 透明透传调用，遇热重载 404/409/503 自动 450ms 重试最多 3 次，30s 超时）；
  - 后端 [main.rs](file:///Users/zlux/subPlugin/cpr-sentinel/backend/src/main.rs)：新增 `GET api/siwc/status` 与 `POST api/siwc/action`（总路由 50 条 ≤ 64 上限），支持透传 `begin`/`complete`（含可选 `autoVerify` + `autoEnable` 一键验证通过自动开启，403 自动拦住）/`verify`/`toggle`/`refresh`/`unbind`/`sync`，且不阻塞检测队列锁；
  - 前端 [types.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/types.ts)、[api.ts](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/api.ts)、[Settings.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/Settings.vue)、[SiwcAccountModal.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/components/SiwcAccountModal.vue)、[App.vue](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/App.vue)、[style.css](file:///Users/zlux/subPlugin/cpr-sentinel/frontend/src/style.css)：
    - 「参数配置 → SIWC 联动」实时显示插件检测状态、支持「重新检测插件」与一键「补全 upstream 绑定」，未检测到插件时开关禁用；
    - 仅当 `config.siwcIntegration && siwcStatus.detected` 同时成立时，主列表才显示通道筛选器、账号行 `SIWC`/`SIWC 备`/`SIWC 待验`/`SIWC 403` 徽章与行内 `SIWC` 按钮；
    - 独立弹窗支持针对当前账号行完成两步授权（默认勾选「保存后自动验证资格，验证通过自动开启 SIWC 通道」）、热切换通道、验证资格、刷令牌、重授权与解绑；
  - 版本与文档：递增补丁版本至 `0.1.33`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.33.md`，同步更新 `TASKS.md`。
- **验证**：
  - 后端：`cargo test --offline` **78/78 通过**（77 项单测 + 1 项 `host_compatibility`）、`cargo clippy --locked --offline --all-targets -- -D warnings` **0 警告**、`cargo fmt --check` 通过；
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，648ms）通过、`node scripts/api_smoke.mjs` 通过；
  - 清单一致性：`plugin.json`、`frontend/package.json`、`backend/Cargo.toml` 与 `docs/releases/v0.1.33.md` 均一致为 `0.1.33`；核查 `Settings.vue` `dirty`/`save` 正确追踪并持久化 `siwcIntegration`。
- **未验证项 / 限制**：待推送发版并在真实 CPR `3.70.0` 宿主机升级 `cpr-sentinel v0.1.33` 与运行中的 `cpr-siwc v0.1.5` 做真实跨插件透传联调。

## 2026-12-30 (Asia/Shanghai) — `v0.1.32`：7d 配额重置时间改为「剩余几天几小时」倒计时显示

- **需求**：用户希望主表 `7d` 配额条右侧不再显示 `01-06 11:28` 绝对日期，而是统一按剩余时间倒计时显示「还有几天」（如 `6天19h` / `3天`）。
- **改动**：
  - 前端 `frontend/src/App.vue`：`formatResetShort` 在剩余时长 `>= 24h` 时改为返回 `${days}天${remH}h`（整天返回 `${days}天`），悬停 `title` 保留精确重置时间。
  - 版本与文档：递增补丁版本至 `0.1.32`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.32.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，588ms）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法均一致为 `0.1.32`；
  - 后端：仅递增 `Cargo.toml`/`Cargo.lock` 版本号，无 Rust 逻辑变更。
- **未验证项 / 限制**：待推送发版并在 CPR 宿主升级后确认 `7d` 行倒计时显示效果。

## 2026-12-30 (Asia/Shanghai) — `v0.1.31`：主页面全量展示所有账户权重（高优青绿胶囊高亮 + 点击直改）

- **需求**：用户希望在主页面明确看到每个账户的调度权重（此前 `v0.1.30` 隐藏了默认权重 `1`，仅非 `1` 账号显示，且点击会误跳并发/限额弹窗）。
- **改动**：
  - 前端 `frontend/src/App.vue`、`frontend/src/style.css`：
    - 「状态 / 负载」列移除 `row.weight !== 1` 隐藏条件，对所有账户常驻展示 `权重 {{ row.weight ?? 1 }}`；
    - 权重 `> 1` 以青绿色胶囊高亮（`tone-weight-high`），默认权重 `1` 以次级灰字展示（`tone-weight-default`）；
    - 将权重行拆为独立可点按钮 `lm-weight-btn`：点击直接打开该账户设置弹窗修改权重，点击 `并发 / 会话 / RPM` 保持打开并发/限额弹窗，并更新悬停提示与移动端换行样式。
  - 版本与文档：递增补丁版本至 `0.1.31`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.31.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，671ms）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法均一致为 `0.1.31`；
  - 后端：仅递增 `Cargo.toml`/`Cargo.lock` 版本号，无 Rust 逻辑变更。
- **未验证项 / 限制**：待推送发版并在 CPR 宿主升级后确认主表每行权重显示与点击直改交互。

## 2026-12-30 (Asia/Shanghai) — `v0.1.30`：修复「一键改权重」`weight 字段不合法`（严格对齐 CPR `1–100` / 默认 `1`）及弹窗样式

- **问题**：用户升级 `v0.1.29` 后点击「一键改权重」将 Team 5x 设为 `200` 报错 `修改权重失败：weight 字段不合法`，同时主表所有默认账号显示 `权重 1`，且弹窗内预设按钮与数字输入框缺少全局样式（呈现无边框纯文本）。
- **根因**：
  1. 复核 CPR 宿主 `refs/codex-proxy-rs-zyycn/backend/crates/gateway-core/src/account/model.rs:109-121`（`AccountWeight::DEFAULT = NonZeroU16::MIN` 即 `1`、`AccountWeight::MAX = 100`）与宿主前端 i18n（`权重必须是 1 到 100 的整数`），确认 CPR 真实权重范围为 **`1..=100`**、默认值为 **`1`**（此前误以为默认 `100` / 上限 `65535`）；
  2. `App.vue` 弹窗复用的 `.region-presets` / `.region-preset-btn` 与 `.control` 类仅在组件 scoped CSS 定义，未写入全局 `style.css`。
- **改动**：
  - 后端 `backend/src/domain.rs`、`backend/src/host.rs`、`backend/src/main.rs`、`backend/src/manager.rs`：
    - 新增常量 `MAX_ACCOUNT_WEIGHT = 100`，`WeightConfig` 默认值改为 `default_weight = 1`、`team5x = 100`、`team = 100`、其余套餐 = `1`，校验范围统一收口为 `1..=100`；
    - 新增 `WeightConfig::migrate_legacy_defaults()` 并在 `Manager::load` 自动执行，将 `v0.1.29` 保存的 `200/100` 旧默认或越界权重平滑迁移/截断回 `1..=100`；
    - 同步修正 `host::batch_update_weights`、`host::rename_account`、`host::build_update_account_payload` 及 `main.rs` `api/accounts/update` 的权重默认回退（`1`）与 `1..=100` 校验；补齐单测覆盖上限 `101` 拒绝、旧默认迁移与自定义越界截断。
  - 前端 `frontend/src/App.vue`、`frontend/src/components/Settings.vue`、`frontend/src/style.css`：
    - 权重默认值、校验范围、3 套快捷预设（`Team 100 / 其他 1`、`全部恢复默认 1`、`按档位递进 Team 100 / Pro500 50 / Pro200 20`）、单号设置弹窗及设置页文案全部同步为 `1–100`（默认 `1`）；
    - 主表「状态 / 负载」列改为仅 `weight != 1` 时显示青绿色 `权重 N`，消除默认账号满屏 `权重 1`；
    - `style.css` 补全 `.region-presets` / `.region-preset-btn` 胶囊按钮样式（同时修复「删除账号」弹窗归档原因快选按钮）与 `.wt-input` 带边框输入框样式（支持深浅色主题与聚焦高亮）。
  - 版本与文档：递增补丁版本至 `0.1.30`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.30.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`，1.08s）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法均一致为 `0.1.30`；
  - 后端：`cargo fmt --check` 通过、`cargo test --offline`（77 项单元测试含 `weight_config_prioritizes_team_and_validates_bounds` 上限与迁移校验 + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送构建并在 CPR 宿主机升级到 `v0.1.30` 后，实测一键将 Team 5x 设为 `100` 并核验宿主返回成功与界面展示。

## 2026-12-30 (Asia/Shanghai) — `v0.1.29`：新增「一键改权重（CPR 调度优先级）」（默认 Team 200 最高、其他 100，可自定义保存）

- **需求**：确认 CPR 宿主的 `weight` 字段即严格分层优先级（越大越优先、默认 `100`）后，用户需要在 CPR 哨兵增加「一键改权重」功能——默认 Team 优先级最高、其他默认，并支持按套餐自由设置保存。
- **改动**：
  - 后端 `backend/src/domain.rs`、`backend/src/host.rs`、`backend/src/main.rs`：
    - `domain.rs` 新增 `WeightConfig`（默认 `team5x = 200`、`team = 200`、`其他 = 100`，`1..=65535` 校验与 `weight_for_plan`）及单元测试 `weight_config_prioritizes_team_and_validates_bounds`；
    - `host.rs` 新增 `batch_update_weights` 对接 CPR `POST /api/admin/accounts/batch-update` 按目标权重聚合批更；
    - `main.rs` 注册并实现无锁路由 `POST api/weights/apply`（支持单次覆盖、持久化 `saveRule`、按选定 `accountIds` 或全量 OpenAI 账户更新，自动跳过已符合权重账号并返回 `updatedWeights`），补齐路由注册断言。
  - 前端 `frontend/src/types.ts`、`frontend/src/api.ts`、`frontend/src/App.vue`、`frontend/src/components/Settings.vue`、`frontend/src/style.css`：
    - 「账户检测」工具栏在「一键改名」旁新增「**一键改权重**」按钮与紧凑弹窗：内置 `Team 最高（200 / 其他 100）`、`全部恢复默认（100）`、`按档位递进` 预设，展示各套餐当前号数与预计修改人数，支持「保存规则并应用」即时更新本地列表与持久化规则；
    - 主表「状态 / 负载」列对 `weight != 100` 的账号展示紧凑 `权重 N` 指标；
    - 「参数配置 → 降智处理」同步新增「套餐调度权重（CPR 优先级）」配置区与一键应用按钮。
  - 版本与文档：递增补丁版本至 `0.1.29`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.29.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo test --offline`（77 项单元测试含 `weight_config_prioritizes_team_and_validates_bounds` 与路由注册校验 + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送发版并在 CPR 宿主机更新插件后，实测点击「一键改权重」将 Team 5x / Team 1x 设为 200 并核验主表 `权重 200` 展示。

## 2026-12-30 (Asia/Shanghai) — `v0.1.28`：全链路自动跳过「额度暂停 / 额度耗尽」账号检测，消除排队拥堵与黄色报错条

- **问题**：触发 5h/7d 使用额度上限进入 `quota_paused`（额度暂停）的账号仍不断被定时计划与触发器送入检测队列，每次重试 5 次报 `no_available_provider`，拖慢队列（排队 200+ 秒）并在 30 格色条写满黄色失败格；用户希望要么突破限制要么直接不测。
- **源码核查**：核查 CPR 宿主 `gateway-plugin/sdk/src/call/host.rs`（`ModelExecuteRequest`）与 `providers/openai/src/credential/selector/scheduling.rs:365`，确认 `host.model.execute_stream` 强制运行在 `AccountEligibilityPolicy::Enforce` 下，无插件级绕过参数（`BypassForDiagnostic` 仅限宿主内部诊断路由），因此「自动跳过额度暂停/耗尽账号，待窗口重置后自动恢复检测」是最准确干净的方案。
- **改动**：
  - 后端 `backend/src/domain.rs`、`backend/src/manager/schedules.rs`、`backend/src/manager.rs`：
    - `Account` 新增 `is_quota_blocked(&self) -> bool`（覆盖 `quota_limit_reached`、`quota_paused` 与 `quota_exhausted`）及单元测试 `quota_blocked_accounts_are_detected`；
    - 定时计划 `enqueue_plan` 自动跳过 `is_quota_blocked()` 账号（并新增 `ScheduleState.skipped_quota`）；
    - 被动触发与日志触发 `poll_triggers` 自动过滤 `is_quota_blocked()` 账号；
    - `submit_from` 对单个手动提交返回明确提示、对批量/自动提交自动跳过额度暂停账号；
    - `begin_probe` 开测前核查缓存账户状态，若排队期间（或升级前遗留队列中）已进入额度暂停则直接干净跳过取消，不发必败请求也不污染 30 格探针色条。
  - 前端 `frontend/src/App.vue`：
    - `canDetect` 排除 `isQuotaBlocked(a)`，单行「检测」按钮自动置灰并展示悬停提示，批量「检测所选」自动过滤额度暂停账号（仍允许勾选用于移组/改限额/删除）；顶部「全部账户」概览卡补充 `额度暂停 N` 实时计数。
  - 版本与文档：递增补丁版本至 `0.1.28`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.28.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo test --offline`（76 项单元测试含 `quota_blocked_accounts_are_detected` + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送构建并在 CPR 宿主机更新插件后，观察下一轮定时计划中额度暂停账号被直接跳过、不再堆积排队与黄格。

## 2026-12-30 (Asia/Shanghai) — `v0.1.27`：「账户检测」新增直接从 CPR 删除账号功能（单删 / 批量删 + 自动归档生命周期）

- **需求**：用户希望在「账户检测」页直接删除已到期的 Go / Free 等过期账号，无需跳回 CPR 宿主后台逐个查找删除。
- **接口核查**：已核查 CPR 宿主 `gateway-api/src/admin/accounts/{handlers,credentials,mod}.rs`，确认删除接口为 `POST /api/admin/accounts/delete`（请求体 `{"provider":"<provider>","accountIds":["acct_..."]}`，`deny_unknown_fields`，单批上限 `MAX_ACCOUNT_DELETE_BATCH = 200`）。
- **改动**：
  - 后端 `backend/src/host.rs`、`backend/src/lifecycle.rs`、`backend/src/main.rs`：
    - `host.rs` 新增 `group_delete_batches_by_provider`（去重校验 `acct_`、按 `provider` 分组并按 200 分片）与 `delete_accounts`（调用 CPR `POST /api/admin/accounts/delete` 并透出明确报错）；新增单元测试 `groups_account_deletes_by_provider_and_chunks_200`。
    - `lifecycle.rs` 新增 `archive_deleted_accounts`，删除后立刻将账号元数据、产额与健康轨迹归入 `LifecycleStage::Archived` 并写入归档原因（永不丢历史）。
    - `main.rs` 注册并实现无锁路由 `POST api/accounts/delete`（不等待探测队列锁，删除后立即失效账户缓存并触发归档），同步补齐路由注册单测断言。
  - 前端 `frontend/src/api.ts`、`frontend/src/App.vue`、`frontend/src/style.css`：
    - 新增 3 处删除入口：行操作列紧凑删除图标、勾选账号时选择栏自动浮现「删除所选（N）」按钮、以及「账户设置」弹窗底部左侧「删除账号」按钮；
    - 新增「确认从 CPR 删除账号」弹窗：展示待删账号名单、套餐与到期状态，若所选账号均已到期自动预选归档原因「已到期删除」（提供快选标签并可编辑），明确提示将从 CPR 永久删除且历史自动归档至生命周期，报错固定显示在底部按钮正上方；删除后本地即时移除行并更新勾选态。
  - 版本与文档：递增补丁版本至 `0.1.27`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.27.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo test --offline`（75 项单元测试含 `groups_account_deletes_by_provider_and_chunks_200` 与路由注册校验 + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送发版并在 CPR 宿主机更新插件后，实测删除已到期账号的宿主接口返回及生命周期自动归档联动。

## 2026-12-30 (Asia/Shanghai) — `v0.1.26`：Team（`team5x` / `team`）默认改名档位码统一为 `0`（`0-0-...`）+ 参数配置开放档位码可视化编辑

- **需求**：用户希望 Team 账号（5x Team 与 1x Team）默认命名都是 `0-0-...`（即正常态状态码 `0` + 档位码 `0`）。
- **改动**：
  - 后端 `backend/src/naming.rs`、`backend/src/manager.rs`：
    - `default_tiers()` 将 `team5x` 与 `team` 的默认 `{档位码}` 统一设为 `"0"`（`unknown` 调整为 `"8"` 避免撞码），正常态默认渲染 `0-0-team5x-<邮箱>` 与 `0-0-team-<邮箱>`；
    - 新增 `NamingConfig::migrate_legacy_defaults()` 并在 `manager.rs` 加载配置时自动调用，对此前未开放编辑时的旧默认 `team: "5"` / `team5x: "3"`（或缺失）平滑迁移至 `"0"`；
    - 更新 `renders_three_state_names` 并新增 `migrates_legacy_team_tier_codes_to_zero` 单元测试。
  - 前端 `frontend/src/components/Settings.vue`：
    - 同步默认 `naming.tiers`（`team5x`/`team` 为 `0`、`unknown` 为 `8`）；
    - 在「参数配置 → 降智处理 → 三态自动改名」新增「各套餐档位码与名称映射」紧凑网格（支持直接修改所有套餐的 `{档位码}` 与 `{套餐}`），并在实时预览区增加 `Team 正常` 示例。
  - 模板与版本：同步更新 `config.example.json`；递增补丁版本至 `0.1.26`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.26.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验 `plugin.json`/`package.json`/`config.example.json`/`Cargo.toml` 语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo test --offline`（74 项单元测试含 `migrates_legacy_team_tier_codes_to_zero` + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送构建并在 CPR 宿主机更新插件后，点击「一键改名」实测 Team 账号自动命名为 `0-0-team5x-...` / `0-0-team-...`。

## 2026-12-30 (Asia/Shanghai) — `v0.1.25`：修复 5x Team（`self_serve_business_prolite`）误判为 `Pro 100` 并正式拆分 `Team 5x` / `Team 1x`

- **问题**：用户接入 5x Team 账号后，主表显示为 `Pro 100` 且 7 天预估额度落成 `$1.1K`；实际 Team 分为 **5x Team**（`self_serve_business_prolite`）与 **1x Team**（`team` / `self_serve_business_usage_based`）。
- **根因**：
  1. `frontend/src/plans.ts` 的 `proTierKey` 直接判断 `raw.includes('prolite')`，命中了 `self_serve_business_prolite`，将其误判为个人 `Pro 100`。
  2. `frontend/src/App.vue`、`QuotaSummaryStrip.vue` 与 `backend/src/naming.rs` 均在判断 `business`/`team` 前先匹配了 `raw.includes('pro')` / `raw.includes('prolite')`，导致 `self_serve_business_prolite` 被归进 `pro`（`$1100`）或 `pro100`（`$550`），且被计入 Pro 账号而非 Team。
- **改动**：
  - 后端 `backend/src/naming.rs`、`backend/src/health.rs`、`backend/src/wecom.rs`、`backend/src/main.rs`：
    - `normalize_plan_key` 改为优先识别 `business` / `team`：`self_serve_business_prolite` / `business_premium` / `team5x` / `5xteam` → `team5x`；普通 `team` / `self_serve_business_usage_based` / `1xteam` → `team`；个人 `prolite` / `pro100` 保持 `pro100`。
    - `naming::default_tiers` 新增 `team5x`（默认码 `3`、标签 `team5x`，旧配置缺键时自动回退 `team`），`health::default_plan_quota` 新增 `team5x: 350.0`（`wecom.rs` 与前端旧配置缺 `team5x` 时亦自动回退 `$350`）；并发统计 `compute_normal_concurrency` 拆分 `Team 5x` 与 `Team 1x` 展示。
    - 新增单元测试 `distinguishes_5x_team_1x_team_and_personal_pro_tiers` 并扩充 `renders_three_state_names`。
  - 前端 `frontend/src/plans.ts`、`frontend/src/style.css`、`frontend/src/App.vue`、`frontend/src/components/QuotaSummaryStrip.vue`、`frontend/src/components/Settings.vue`、`frontend/src/components/LifecycleView.vue`：
    - 抽离唯一规范函数 `normalizePlanTier` 供徽章、额度预估、顶部统计条、并发浮层与批量按等级改并发/限额共用，消除前后端与多组件口径分叉；
    - 正式拆分 **`Team 5x`**（翡翠青渐变徽章）与 **`Team 1x`**（青绿徽章）视觉样式（深浅双色适配），并在设置页新增 `team5x (5x)` 7 天额度基准与三态命名档位（自动补齐旧配置缺键）、生命周期套餐下拉新增 `Team 5x` / `Team 1x`。
  - 版本与文档：递增补丁版本至 `0.1.25`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.25.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、Python 严格校验三份清单语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo test --offline`（73 项单元测试含 `distinguishes_5x_team_1x_team_and_personal_pro_tiers` + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送发版并在 CPR 宿主机更新插件后，核验真实 5x Team / 1x Team 账号徽章、`$350`/`$70` 默认预估与批量按等级修改效果。

## 2026-12-29 (Asia/Shanghai) — `v0.1.24`：生命周期支持手动删除 + 一键「清空并从 CPR 重建」+ 修复 `Pro 200 → Pro 200` 重复套餐

- **需求与问题**：
  1. 用户需要手动删除不需要的生命周期历史归档记录（单删 + 批量删）；
  2. 迁入旧 `sub2api` 数据后与 CPR 数据出现口径冲突（且出现 `Pro 200 → Pro 200` 重复套餐阶段），用户希望放弃迁入历史，一键清空并按当前 CPR 重建纯净数据。
- **根因与改动**：
  - 后端 `backend/src/lifecycle.rs`、`backend/src/manager.rs`、`backend/src/main.rs`：
    - `LifecycleStore` 新增 `delete_in_memory` / `delete_profiles`（`POST api/lifecycle/delete`，单次最多 500 条）与 `clear_in_memory` / `reset_all`（`POST api/lifecycle/reset`，清空全部分片后立即按当前 CPR 现存账号 + 当期周期重建纯净档案）；
    - 新增 `canonical_lifecycle_plan` 将 CPR 的 `pro` 别名规范为 `pro200`，并在 `record_plan` 自动合并相邻相同套餐步骤，根治 `Pro 200 → Pro 200`；
    - 在 `registration()` 与 `handle()` 补齐 `POST api/lifecycle/delete` 与 `POST api/lifecycle/reset`，更新 `tracks_plan_evolution_without_duplicates`（覆盖 `pro200` + `pro` 去重）并新增 `delete_profiles_removes_selected_and_keeps_others`。
  - 前端 `frontend/src/api.ts`、`frontend/src/components/LifecycleView.vue`：
    - 新增勾选列、批量选择栏（`删除所选（N）` + `清空并从 CPR 重建`）、行内快捷删除图标与档案弹窗底部「删除档案」按钮，并配独立二次确认弹窗（明确说明不影响 CPR 账号本身）。
  - 版本与文档：递增补丁版本至 `0.1.24`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.24.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过，`node scripts/api_smoke.mjs` 通过，Python 严格校验 `plugin.json` / `package.json` / `Cargo.toml` 语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo test --locked --offline`（72 项单元测试含 `delete_profiles_removes_selected_and_keeps_others`、`tracks_plan_evolution_without_duplicates` 与路由注册断言 + 1 项宿主兼容测试）通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过。
- **未验证项 / 限制**：待推送构建并在 CPR 宿主机更新插件后，实测「清空并从 CPR 重建」与勾选批量删除交互。

## 2026-12-29 (Asia/Shanghai) — `v0.1.23`：生命周期非 CPR 账号一律归档 +「一键整理」+ 默认「正常使用中」

- **问题与需求**：用户从 `sub2api-z` 迁入生命周期数据后，原 `sub2api` 中不在当前 CPR 账户池里的账号（如外部 API 账号 `000 cpr`、`00 team fast` 等）仍被标为「正常使用中」，且生命周期页默认未筛选「正常使用中」；需要「不在 CPR 的账号一律算已删除归档」、提供「一键整理」功能，并默认显示「正常使用中」。
- **根因**：
  1. `backend/src/lifecycle.rs` 的 `apply_migration` 在未匹配到当前 CPR 账号（`matched.is_none()`）时沿用了导入 JSON 的 `item.stage.unwrap_or(LifecycleStage::Archived)`，导致 `sub2api` 中仍为 `active` 的非 CPR 账号落成了 `Active`。
  2. `frontend/src/components/LifecycleView.vue` 的 `stageFilter` 默认值为 `''`（全部沉淀档案），而非 `'active'`（正常使用中），且缺少独立的即时整理入口。
- **改动**：
  - 后端 `backend/src/lifecycle.rs`、`backend/src/manager.rs`、`backend/src/main.rs`：
    - 修复 `apply_migration`：未匹配到当前 CPR 现存账号的导入记录强制归为 `LifecycleStage::Archived`、`cpr_account_id = None`、默认归档原因 `不在当前 CPR 账户池`，历史产额与轨迹完整保留。
    - 重构 `reconcile_in_memory` + `merge_profile_into` + `ReconcileStats`：比对当前 CPR 实时账户池，不在 CPR 中的档案一律自动归入 `Archived`（永不删除历史数据），回到 CPR 的档案自动恢复 `Active`，同账号重复档案安全合并（保留最大历史产额/日历/周期/套餐历程/事件流）。
    - 新增并注册路由 `POST api/lifecycle/reconcile`（「一键整理」，即时核对并返还新归档/恢复/合并统计，无需等待全池周期产额查询）；`POST api/lifecycle/sync` 与后台定时同步复用同一核对合并逻辑。
    - 新增单元测试 `reconcile_archives_missing_cpr_accounts_and_merges_duplicates` 与路由注册断言。
  - 前端 `frontend/src/components/LifecycleView.vue`、`frontend/src/api.ts`、`frontend/src/types.ts`：
    - `stageFilter` 默认值改为 `'active'`（正常使用中）；
    - 将状态筛选升级为 `正常使用中 / 已删除归档 / 全部` 三态快切标签（带实时数量），顶部第一张概览卡对齐「正常使用中」，切换到「已删除归档」时展示永久沉淀说明横幅；
    - 工具栏新增「**一键整理**」按钮（调用 `POST api/lifecycle/reconcile` 并在 Toast 汇报具体新归档/恢复/合并数量）。
  - 版本与文档：递增补丁版本至 `0.1.23`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.23.md`，同步更新 `TASKS.md`。
- **验证**：
  - 前端：`npm run build`（`vue-tsc --noEmit && vite build`）通过，`node scripts/api_smoke.mjs` 通过，Python 严格校验 `plugin.json` / `package.json` / `Cargo.toml` 语法通过。
  - 后端：`cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（71 项单元测试含 `reconcile_archives_missing_cpr_accounts_and_merges_duplicates` 与路由注册校验 + 1 项宿主兼容测试）全部通过。
- **未验证项 / 限制**：本次未在本地模拟浏览器截图走查与真实 CPR 宿主机实测「一键整理」对 96 条真实档案的归档效果，待推送发版并更新插件后在 CPR 中直接点击「一键整理」验证。

## 2026-12-29 (Asia/Shanghai) — `v0.1.22`：修复 Antigravity（Gemini）账号保存无反应及同类弹窗保存/校验隐患

- **问题**：用户反馈 Antigravity（Gemini）账号在设置窗口点击保存无反应，同时希望排查并修复同类问题。
- **排查与根因**（已逐行核查 CPR `gateway-api/src/admin/accounts/credentials.rs`、`gateway-store/src/postgres/provider_accounts/repository.rs` 与 `providers/antigravity/src/admin/provider.rs`）：
  1. Antigravity OAuth 账号在 CPR 中通常 `name == ""`（显示邮箱），而前端 `submitAccountSettings` 强校验 `if (!name)` 直接返回，且错误提示位于长弹窗滚动区底部之外，导致点击「保存设置」毫无反应。
  2. Antigravity 账号拥有 `quota.windows`（`capabilities.quota == true`）但 `capabilities.quotaSettingsSupported == false`，此前「账户设置」未判断 `quotaSettingsSupported`，导致 5h/7d 上限框可编辑并在提交时被宿主拒绝。
  3. 后端 `host::update_account_settings` 与 `host::rename_account` 遗漏 `platformIcon`（CPR `set_platform_icon` 无条件覆盖，会清空 Gemini 等自定义图标）；清空备注传 `null` 导致 CPR 保留旧值而非清空；未允许传空名称 `""`。
  4. 三个弹窗（账户设置、批量改并发/限额、设置筛选天数）存在数字输入框直接 `.trim()` 的类型隐患，且接口异常落入弹窗背后的全局 Toast 导致弹窗内无报错反馈。
- **改动**：
  - 后端 `backend/src/host.rs`：提取 `build_update_account_payload`，支持空 `name`、清空 `notes` 传 `""`、在 `update_account_settings` 与 `rename_account` 中保留 `platformIcon`、修改限额前校验 `capabilities.quotaSettingsSupported`，并新增单元测试 `build_update_account_payload_supports_antigravity_empty_name_clear_notes_and_platform_icon`。
  - 前端 `frontend/src/App.vue`、`frontend/src/style.css`：允许账户名称留空显示邮箱；按 `quotaSettingsSupported` 禁用不支持平台的 5h/7d 上限输入（提示「该平台暂不支持限额设置」）；统一 `trimInput` 避免数字输入 `.trim()` 崩溃；账户设置分组列表自动合并账号现有分组；三个弹窗的校验/后端报错统一固定展示在底部操作按钮正上方（`.dlg-footer-stack`）。
  - 版本与文档：递增补丁版本至 `0.1.22`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.22.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check`、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（70 项单元测试含新增 Antigravity payload 单测 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900 深色模式）：验证空名称 `gemini-anti@example.com`（`provider: antigravity`、`quotaSettingsSupported: false`）打开设置弹窗后 5h/7d 上限自动禁用、保留 `Gemini专用组`、填非法权重 `0` 在底部按钮正上方立即显红错、保持空名称改并发 `6` + `美区` + 清空备注后成功保存并关闭弹窗，表格行即时刷新为 `美区` 与 `1/6`。
- **未验证项 / 限制**：真实 CPR 宿主机上 Antigravity / Gemini 线上账号实测保存与 `platformIcon` 保留待用户推送构建并更新插件后确认。

## 2026-12-29 (Asia/Shanghai) — `v0.1.21`：完善与 CPR 宿主深浅色模式及主题配色的原生联动 + 深色高对比度适配

- **问题**：用户反馈插件界面与 CPR 系统的深色/浅色主题联动体验不佳。
- **排查与根因**（已核查 CPR 宿主 `plugin-management-frame/bridge-runtime.ts`、`frame.ts` 与 `usePluginFrameSession.ts`）：
  1. `frontend/src/main.ts` 监听 `codex-proxy-themechange` 时未读取 `event.detail.theme`，且若桥接对象未就绪会直接将 `html[data-theme]` 覆写为 `'light'`，同时未同步 `style.colorScheme` 与 `.dark` 类名。
  2. `frontend/src/tokens.css` 仅读取了 `--z-color-bg-layout`，而将 `--surface`（`#ffffff` / `#1c1c1e`）、`--surface-raised`、`--surface-fill`、`--label*`、`--separator*`、`--accent` 及 `--z-button-primary-bg`（`#0071e3`）全部写死并在 `body` 上覆盖了宿主注入的 `--z-color-*`，导致深色模式下出现暖灰卡片浮在 CPR 深海蓝底色上的割裂感，且不跟随 CPR 自定义主题色。
  3. 顶部统计条、账户主表、健康单元格、生命周期页、时间线弹窗与设置页中存在 40+ 处硬编码浅色深字（如 `#0f766e`、`#0f8a5f`、`#0369a1`、`#b45309`、`#dc2626`、未定义的 `--c-muted` / `--tint` 及深色上限刻度线 `rgba(15,23,42,0.45)`），深色模式下明显发暗甚至不可见。
- **改动**：
  - `frontend/src/main.ts`：重构 `applyHostTheme`，按 `event.detail.theme → window.codexProxyPlugin.theme → html[data-theme] → prefers-color-scheme` 优先级同步 `dataset.theme`、`style.colorScheme` 与 `.dark` 类名。
  - `frontend/src/tokens.css`：`:root` 与 `:root[data-theme=dark]` 全面继承 CPR 宿主 `--z-color-bg-container` / `--z-color-bg-elevated` / `--z-color-fill-alter` / `--z-color-text*` / `--z-color-border*` / `--z-color-primary*`，`--z-button-primary-bg` 绑定 `var(--accent)`，并定义深浅两套高对比度语义文字色（`--green-text`、`--teal-text`、`--info-text`、`--orange-text`、`--red-text`）。
  - `frontend/src/components/QuotaSummaryStrip.vue`、`frontend/src/style.css`、`frontend/src/components/HealthCell.vue`、`frontend/src/components/LifecycleView.vue`、`frontend/src/components/TimelineModal.vue`、`frontend/src/components/Settings.vue`：将 40+ 处硬编码深色文字、未定义变量与 7d 上限刻度线全面切换为语义变量。
  - 版本与文档：递增补丁版本至 `0.1.21`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.21.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、`cargo test --locked --offline --test host_compatibility` 通过。
  - 浏览器模拟实测（1440×900，注入 CPR 真实 `@codex-proxy/ui` 深/浅 `--z-color-*` Token）：验证深色模式（`?theme=dark`）下 `账户检测` 主表、`今日真实` 浮层与 `生命周期` 页全部无缝融合 CPR 深海蓝（`#0B111C` / `#111A29` / `#162133`）表面，绿/青/蓝/琥珀/红语义字色与上限刻度线清晰锐利；验证浅色模式（`?theme=light`）零回归，无控制台报错与水平溢出。
- **未验证项 / 限制**：真实 CPR 宿主机点击右上角明暗/配色切换按钮时的跨 iframe 实时热切换效果待用户推送构建并更新插件后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.20`：按限制额度口径接入 7d 调度上限 % 折算（顶部统计条 + 账户行 + 企微日报）

- **问题**：用户反馈在账号普遍设置 7d 调度上限（如 `限85%`）的情况下，顶部 `按限制最大额度` / `剩余可用（按限制）` 与不限数值几乎一致，单账号行内 `剩 $X` 及悬停提示仍按 `100% - 已用%` 计算，未扣除 7d 上限限制。
- **根因**：此前 `QuotaSummaryStrip.vue`、`App.vue`（`accountQuotaInfo`）与 `backend/src/wecom.rs`（`build_digest_vars`）的「按限制」分支仅过滤了 `enabled && status == "normal" && !quota_limit_reached`，未乘以单账号的 `quota7dLimitPercent / 100`。
- **改动**：
  - 前端 `frontend/src/components/QuotaSummaryStrip.vue`：在 `stats` 计算中读取 `a.quota7dLimitPercent`（`limitShare = quota7dLimitPercent / 100`），可调度账号按 `maxLimited += cap * limitShare`、`remainingLimited += cap * max(0, limitShare - share)` 累加，并统计设上限账号数与更新悬停卡片说明。
  - 前端 `frontend/src/App.vue`：`accountQuotaInfo(a)` 接入 `useLimit` 与 `quota7dLimitPercent`，开启按限制时单行 `剩 $X` 显示按 7d 上限与可调度状态折算后的剩余额度，并在悬停提示中同时列出 `限N%可用上限`、`按限制剩余` 与 `不限剩余`。
  - 前端 `frontend/src/components/Settings.vue`：更新「按限制计算可用额度」开关说明文案，明确包含 7d 上限 % 折算。
  - 后端 `backend/src/wecom.rs`：`build_digest_vars` 同步按 `acct.quota_7d_limit_percent` 计算 `quota_max_limited` 与 `quota_remaining_limited`，并新增单元测试 `digest_limited_quota_respects_7d_limit_percent`（覆盖 85% 限额正常号、超上限号与 `quota_paused` 号）。
  - 版本与文档：递增补丁版本至 `0.1.20`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.20.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（69 项单元测试含 `digest_limited_quota_respects_7d_limit_percent` + 1 项宿主兼容性测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证顶部 `不限最大额度 $3,464` vs `按限制最大额度 $3,177`、`剩余可用（不限） $3,288` vs `剩余可用（按限制） $3,001`，悬停提示完整展示设 7d 上限数量与折算说明；验证 `限90%` Pro 500 行显示 `剩 $2.5K`（tooltip `限90%可用上限 $2520.00 · 按限制剩余 $2464.00（不限剩余 $2744.00）`）、`限85%` Plus 行显示 `剩 $21.5`、`quota_paused` 行显示 `剩 $0`，零报错与零溢出。
- **未验证项 / 限制**：真实 CPR 宿主机线上 78 账号场景下的实测与企微日报真实发送待用户推送构建并更新插件后确认。

## 2026-12-29 (Asia/Shanghai) — `v0.1.19`：使用额度上限支持按付费等级单独设置 + 工具栏「一键改名」+ 账户默认按命名升序

- **需求**：批量修改使用额度上限（5h / 7d %）支持按不同付费套餐单独设置；主表工具栏增加「一键改名」快捷按钮；账户列表默认按三态账户名升序排列。
- **改动**：
  - 前端：`frontend/src/App.vue`、`frontend/src/style.css`：
    - 「使用额度上限（5h / 7d 调度上限 %）」升级为 4 段式模式（`不修改 / 统一上限 % / 按付费等级 / 不限制（清除）`），按 `Pro 500 → Pro 200 → Pro 100 → Plus` 降序展示各档位 5h / 7d 独立输入框（无 5h 窗口的 Pro 档位自动置灰 `无 5h`），并在 `submitLimits` 中与按付费等级改并发统一按 `(conc, q5, q7)` 归并批次并发提交。
    - 主表工具栏在「改并发/限额」旁新增「**一键改名**」按钮（勾选账户时仅改所选并显示数量，未勾选则全量按三态命名规则改名）。
    - `accountSort` 默认初始化为 `{ key: 'identity', direction: 'asc' }`，打开页面即按 `{状态码}-{档位码}-{套餐}-{邮箱}` 整齐排序。
  - 版本与文档：递增补丁版本至 `0.1.19`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.19.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过、`cargo test --locked --offline --test host_compatibility` 通过。
  - 浏览器模拟实测（1440×900）：验证默认排序按 `0-1-pro500 → 0-4-plus → 1-3-pro100 → 2-2-pro` 升序排列、工具栏「一键改名」点击返回 `批量改名完成：更新 4 个，跳过 1 个`、批量「使用额度上限 → 按付费等级」4 档位独立提交（Pro 500 7d=80 / Pro 200 7d=85 / Pro 100 5h=90,7d=90 / Plus 5h=85,7d=95）后全表 5 行即时更新为各自档位限额且 Pro 500 / Pro 200 5h 自动置灰 `无 5h`，零控制台报错与零溢出。
- **未验证项 / 限制**：真实 CPR 宿主机线上按套餐批量提交限额与全量改名耗时待推送更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.18`：企微日报切换真实业务用量 + 全部预设模板可编辑 + 一键「复制给 AI 改」

- **需求**：企微定时日报中的消费金额/请求数/Token 改为排除测试后的真实业务值；放开精简日报、标准汇总与自定义全部模板的直接编辑，并提供方便 AI 修改模板的快捷能力。
- **改动**：
  - 后端：`backend/src/wecom.rs`、`backend/src/main.rs`、`backend/src/manager.rs`：
    - `fetch_usage_pair` 接入 `config.key_id` 并行拉取昨日/今日全池用量与检测计量 Key 测试用量，通过 `build_real_window_stats` 自动扣除测试消耗，使 `usage_usd / usage_requests / usage_tokens / usage_cache_rate`（及 `yesterday_*` / `today_*`）默认输出真实业务值；同时新增 `usage_test_usd / usage_test_requests / usage_test_tokens / usage_all_usd` 等变量。
    - `WeComConfig` 新增持久化字段 `brief_template`、`standard_template`（校验 ≤3500 字符），`render_digest_markdown` 按计划自定义 → 对应风格用户覆盖 → 内置预设顺序渲染；补充单测覆盖真实扣减与精简模板覆盖。
  - 前端：`frontend/src/types.ts`、`frontend/src/components/Settings.vue`：
    - 企微设置页常驻 **`精简日报` | `标准汇总` | `自定义模板`** 三标签页模板编辑器，支持直接修改所有模板（修改后打蓝点标记并可一键「恢复默认」）、光标处点击插入全部 34 个变量（含真实缓存率/测试消费/全部消费）、0ms 实时联动下方预览（跟随当前编辑的模板标签页）；
    - 新增 **「复制给 AI 改」** 按钮，一键复制带当前模板、企微 Markdown 约束及全部 34 个变量与实时示例值的结构化提示词。
  - 版本与文档：递增补丁版本至 `0.1.18`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.18.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（68 项单元测试含企微真实扣减与预设覆盖单测 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证企微设置页常驻三标签页模板编辑器、晚报预览展示真实用量（`$2,950 / 24,180 次 / 3.00B`）、编辑精简日报插入 `{{usage_cache_rate}} / {{usage_test_usd}}` 后 0ms 渲染出 `缓存率：95.2% · 测试消耗：$31.42` 与蓝点/恢复默认按钮联动、点击「复制给 AI 改」弹出成功提示，零控制台报错与零溢出。
- **未验证项 / 限制**：真实 CPR 宿主机线上定时触发企微播报与实测推送样式待推送更新后验证。

## 2026-12-29 (Asia/Shanghai) — `v0.1.17`：「今日使用」三态口径拆分（`真实` / `全部` / `测试`，默认真实并可改默认）

- **需求**：今日使用量与 Token 区分开真实业务消耗与探针测试消耗，支持三态切换（`真实` / `全部` / `测试`），默认显示「真实用量」并允许用户随时更改默认口径。
- **改动**：
  - 后端：
    - `backend/src/health.rs` 在 `QuotaEstimateConfig` 新增持久化字段 `today_usage_mode`（默认 `"real"`，校验合法值 `"real" | "all" | "test"`）。
    - `backend/src/main.rs` 升级 `GET api/usage/today` 与 `query_global_usage(..., client_key_ref)`：配置了检测计量 Key（`config.key_id`）时通过 `tokio::join!` 并行拉取全池用量（`all`）与计量 Key 测试用量（`test`），新增 `subtract_usage_window` / `subtract_model_usage` 精准扣减算出 `real = all - test`（含各模型逐项扣减与重算缓存命中率），单次响应返回 `all / real / test` 三套完整明细（兼容旧顶层字段），并补充 `formats_today_usage_and_cache_hit_rate` 单元测试覆盖三态扣减逻辑。
  - 前端：`frontend/src/types.ts`、`frontend/src/components/QuotaSummaryStrip.vue`、`frontend/src/App.vue`、`frontend/src/components/Settings.vue`：
    - 顶部胶囊动态展示 `今日真实 / 今日全部 / 今日测试` 与对应口径金额和缓存率（测试态自动切换琥珀色区分）；
    - 「今日使用明细」浮层新增三段式切换栏（同屏显示 `真实 $X | 全部 $Y | 测试 $Z`），点击 0ms 切换 KPI、Token 构成与按模型消耗明细，右上角提供一键 **「设为默认」** 持久化至 `config.quotaEstimate.todayUsageMode`；
    - 设置页「额度统计条与到期提醒」同步新增「顶部今日使用默认口径」下拉项。
  - 版本与文档：递增补丁版本至 `0.1.17`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.17.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（68 项单元测试含 `all / real / test` 三态扣减断言 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证默认展示 `今日真实 $2,950` / `缓存率 95.2%` 与底部扣除测试说明、切至 `测试 $31.42` 0ms 变琥珀色并仅展示 2 个测试模型、切至 `全部 $2,981` 并点「设为默认」保存成功与切回「真实」恢复默认，零控制台报错与零失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机线上 `client_key_ref` 过滤查询实际扣减效果待推送更新后实测。

## 2026-12-29 (Asia/Shanghai) — 修复 GitHub Actions `main` 分支校验脚本 `protocol_smoke.py` 缺少 `/api/admin/proxies` 桩接口

- **问题**：`v0.1.9` 起所有 `v*` 发布标签构建均绿灯通过（正常生成并发布 Release），但同步触发的 `main` 分支 CI 构建全部报红。
- **根因**：`main` 分支构建（`CPR_RELEASE_BUILD=0`）会在 `scripts/verify_artifact.py` 中启动真实二进制对接 `scripts/protocol_smoke.py` 模拟宿主调用 `api/bootstrap`；`v0.1.9` 在 `api/bootstrap` 中接入了 `GET /api/admin/proxies?page=1&pageSize=100`，而模拟宿主未注册该路径导致 `AssertionError: /api/admin/proxies?page=1&pageSize=100`。
- **改动**：
  - `scripts/protocol_smoke.py` 模拟宿主补齐 `/api/admin/proxies?`、`/api/admin/account-groups/models?`、`/api/admin/accounts/models?` 三个只读管理接口的桩响应（纯 CI 测试脚本修复，不改动插件代码与版本号 `v0.1.16`）。
- **验证**：本地直接以真实编译产物 `backend/target/debug/cpr-sentinel` 完整执行 `scripts/verify_artifact.py` 全部运行时注册、bootstrap、配置保存、提交检测与评分断言，输出 `verify_artifact.py runtime check PASSED! models: 84 report: completed no_match`。

## 2026-12-29 (Asia/Shanghai) — `v0.1.16`：顶部浮层就近锚定定位 + 0ms 即时悬停提示 + 「今日使用明细（按模型）」展开面板

- **需求**：修复点击顶部统计条任意胶囊（如右侧「正常并发」）弹窗都固定出现在最左侧的问题；修复查看「今日使用」信息需要等浏览器原生 `title` 很久的问题（并排查同类慢提示）；点击「今日使用」展开后显示各个模型的使用额度明细。
- **改动**：
  - 后端：`backend/src/main.rs` 升级 `query_global_usage`（`batch_size: Some(256)` 单次 `UsageGrouping::Model` 查询遍历完整批次）与 `format_today_usage_payload`，在 `GET api/usage/today` 中除全局统计外同步返回 `models` 数组（`model / usd / sharePct / requests / succeeded / inputTokens / outputTokens / cachedTokens / cacheWriteTokens / totalTokens / cacheHitRate`，按消费金额降序排列）；更新单元测试 `formats_today_usage_and_cache_hit_rate` 校验多模型排序、占比与缓存率。
  - 前端：`frontend/src/types.ts`、`frontend/src/components/QuotaSummaryStrip.vue`：
    - 移除 `.qs-popover` / `.qs-popover-conc` 硬编码 `left: 0`，改为按被点击胶囊的 `getBoundingClientRect()` 动态计算 `top` 与 `left`（兼容折行与窗口 resize，右侧自动夹紧不溢出）。
    - 点击「今日使用」或「缓存率」改为 **0ms 即时展开**「今日使用明细」浮层（3 格 KPI、Token 构成条、带搜索框的按模型使用额度列表与手动刷新按钮），并移除慢速原生 `title`。
    - 将顶部其余静态胶囊（`不限最大额度 / 按限制最大额度 / 剩余可用 / 观察中 / 快到期`）的原生 `title` 统一替换为 0ms 即时悬停提示 `.qs-hover-tip`。
  - 版本与文档：递增补丁版本至 `0.1.16`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.16.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（68 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证 `正常 Pro`（`btn.left=246.29 → pop.left=245.91`）、`正常并发`（`btn.left=25.91 → pop.left=25.91`）、`今日使用`（`btn.left=157.20 → pop.left=156.91, top=144.00`）全部精准锚定在所点胶囊正下方且零右溢出；验证 `剩余可用（按限制）` 0ms 悬停卡片即时弹出；验证「今日使用明细」展示 3 格 KPI、Token 条与 6 个模型使用额度且输入 `sol` 实时筛出 2 个模型，零控制台报错与零失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机线上 `UsageGrouping::Model` 多模型返回名称与金额在推送更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.15`：批量 & 单号统一修改「使用额度上限（5h / 7d %）」+ 额度条上限标记 + 核实 85% 上限探针行为

- **需求**：在插件中支持批量与单号一起修改账户使用额度上限（CPR 额度桶 `limitPercent`，如 85%）；核实账户设置 85% 并达到 85% 后探针能否继续工作。
- **CPR 源码核实**：查阅 `refs/codex-proxy-rs-zyycn`（`providers/openai/src/credential/selector/scheduling.rs:359-372`、`gateway-core/src/engine/execution/service.rs:1324`、`gateway-core/src/account/selection.rs`、`gateway-admin/src/use_case/accounts/mod.rs:978-988`）：
  - 账户额度触及 `limitPercent` 后变为 `quota_paused`（额度暂停）；仅 CPR 管理端连通性测试（`BypassForDiagnostic`）绕过本地调度资格，插件探针走 `host.model.execute`（`AccountEligibilityPolicy::Enforce`），会被 CPR 本地拦截返回 `503 no_available_provider` 直至窗口重置（不会打到上游、不消耗预留额度）。
  - CPR `/api/admin/accounts/batch-update` 支持 `quotaSettings` 且严格要求仅修改已观测的通用额度桶（`accountWide`），`/api/admin/accounts/update` 不接收 `quotaSettings`。
- **改动**：
  - 后端：`backend/src/domain.rs` 为 `Account` 新增 `quota_5h_key / quota_5h_limit_percent / quota_7d_key / quota_7d_limit_percent / quota_settings_supported`；`backend/src/host.rs` 升级 `extract_quota_windows`、`extract_quota_limits`，新增纯函数 `build_next_quota_settings()`（完整保留原有 `warmup` 与未改动桶、对 Pro 等无 5h 窗口的账号安全跳过不炸批），升级 `update_accounts_limits` 按最终 `quotaSettings` 聚合调用 `/api/admin/accounts/batch-update` 并返回 `quotaUpdatedIds / skippedQuotaIds`，升级 `update_account_settings` 在单号更新后联动下发 `quotaSettings`；`backend/src/main.rs` 在 `POST api/accounts/limits` 与 `POST api/accounts/update` 接入 `quota5hLimitPercent / quota7dLimitPercent` 校验与缓存失效。新增单元测试 `build_next_quota_settings_preserves_warmup_and_skips_missing_windows`。
  - 前端：`frontend/src/types.ts`、`frontend/src/api.ts`、`frontend/src/App.vue`、`frontend/src/style.css`：主表 5h/7d 进度条新增上限刻度线与 `限N%` 徽章（达上限标琥珀色）；批量「改并发/限额」弹窗新增「使用额度上限（5h / 7d 调度上限 %）」分段设置与 `80% / 85% / 90% / 95%` 常用 7d 快选，支持与按付费等级改并发等一起提交；单号「账户设置」弹窗新增 `5h / 7d 额度上限 (%)`（无 5h 窗口自动置灰提示）；同步修复主表「分组 / 地区」列多分组（>2 自动折叠为可点击 `+N` 胶囊并悬停列全部分组）与超长分组名横向溢出遮挡「状态 / 负载」列的问题（改为列宽内自动换行 + 省略号截断，弹窗分组标签同步限宽）。
  - 版本与文档：递增补丁版本至 `0.1.15`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.15.md`，更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（68 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证主表 5h/7d 进度条刻度线与 `限90% / 限85%`（超限琥珀态）零溢出、单号 `账户设置`（Pro 500 5h 禁用提示 + 修改 7d `90→85` 即时生效）、批量 `改并发/限额`（`按付费等级` + `5h=80% / 7d=85%` 联合提交全表 5 个账号即时更新、Pro 账号安全跳过 5h）；进一步用 4 个分组（含 `test33333333` 与超长 `test2人人人人人人人人人人`）复现并实测修复结果：4 分组展示 2 个标签 + `+2` 胶囊（悬停列全名、点击开账户设置）、超长分组名按省略号截断于列内（`pill.right=564.33 <= cell.right=576.33`），与「状态 / 负载」零重叠、零控制台报错与零失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机线上 `batch-update` 修改 `quotaSettings` 后立即触发/解除 `quota_paused` 状态同步待推送更新后实测。

## 2026-12-29 (Asia/Shanghai) — 新增脱敏推荐配置模板 `config.example.json` 并补充 `README.md` 导入说明

- **需求**：将用户当前线上实战配置去除隐私并关闭企微 Webhook 后，以规范模板文件名纳入仓库供直接复用（含三态自动改名等完整策略），并在 `README.md` 写明导入后需要手动选择哪些分组与开关。
- **改动**：
  - 新增仓库根目录脱敏配置模板 [config.example.json](config.example.json)（完整复用 `tibo 探针` + 指纹复核、10 路并发 + 1500ms 错峰、8 小时复活观察、三态自动改名 `{状态码}-{档位码}-{套餐}-{邮箱}`、7 天额度基准、10 个账单地区标签、正常 35 分钟 / 降智 2 分钟定时模板与企微早晚报模板；清空 `keyId`、`normalGroupId`、`targetGroupId`、`schedules[*].schedule.filter.groups`、`wecom.webhookUrl`，并将依赖环境 ID/Key 的 `autoMoveGroup`、`passive.enabled`、`schedules[*].schedule.enabled`、`wecom.enabled` 设为 `false`，确保通过 `POST api/config/preview` 全量后端校验且无隐私泄露）。
  - 更新 [README.md](README.md) 新增「快速导入推荐配置（`config.example.json`）」章节与逐项清单表格，明确标注计量 Key、正常分组、降智隔离分组、两条定时计划分组范围与企微 Webhook 的手动补选与开启顺序。
  - 纯模板与文档变更，未改动插件代码与版本号（仍为 `v0.1.14`）。
- **验证**：
  - Node 脚本校验 `config.example.json` 合法 JSON、封装格式（`format: "cpr-sentinel-config"`、`version: 1`、`pluginId: "personal.cpr-sentinel"`），并正则核查零 `key_*` / `grp_*` / 企微 Webhook / 邮箱等隐私残留，通过。
  - 通过 `scripts/protocol_smoke.py` 启动真实 Rust 插件进程 `backend/target/debug/cpr-sentinel`，调用 `POST api/config/preview` 实测导入 `config.example.json`，返回 HTTP 200 且全部字段通过内置指纹库与后端校验。

## 2026-12-29 (Asia/Shanghai) — `v0.1.14`：顶部「今日使用 / 缓存率」+ 批量「按付费等级」设置并发

- **需求**：在顶部统计条增加全池「今日使用额度」和「缓存率」；在批量「改并发」弹窗支持按不同付费等级（`Pro 500 / Pro 200 / Pro 100 / Plus` 等）一次性分别设置并发上限。
- **改动**：
  - 后端：`backend/src/main.rs` 注册并实现完全无锁路由 `GET api/usage/today`（15 秒内存缓存 + `?refresh=1` 强刷），通过 `query_global_usage` 对接 CPR `host.query_usage_statistics` 统计配置时区今日 `00:00` 至今的消费金额（USD）、请求数、成功数、输入/输出/缓存读取/缓存写入 Token 与缓存命中率（`cachedInputTokens / max(inputTokens, cachedInputTokens)`）；新增单元测试 `formats_today_usage_and_cache_hit_rate` 并补充路由注册覆盖断言。
  - 前端：`frontend/src/types.ts`、`frontend/src/api.ts`、`frontend/src/components/QuotaSummaryStrip.vue` 在顶部统计条「正常并发」右侧新增 **`今日使用`** 与 **`缓存率`** 双胶囊（≥60% 亮青绿、30–60% 亮蓝），悬停显示今日金额、请求数与完整 Token 构成，点击刷新并每 60 秒自动同步；`frontend/src/App.vue`、`frontend/src/style.css` 在批量「改并发」弹窗新增 **`按付费等级`** 分段模式（多套餐时自动默认选中），按等级展示档位徽章、账号数与独立并发输入框（留空跳过），并发分批调用 `POST api/accounts/limits` 并清晰处理部分失败。
  - 版本与文档：递增补丁版本至 `0.1.14`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.14.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（67 项单元测试含 `formats_today_usage_and_cache_hit_rate` 与 `GET api/usage/today` 路由注册断言 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证顶部 `今日使用 $143`、`缓存率 75.3%` 与点击刷新；验证点击工具栏「改并发」自动进入「按付费等级」并列出 `Pro 500 / Pro 200 / Pro 100 / Plus` 四个档位，分别设为 `8 / 6 / 3 / 1` 提交后全表对应档位账号的并发小格子与数字全部即时更新、零报错。
- **未验证项 / 限制**：真实 CPR 宿主机线上 `CachedInputTokens / InputTokens` 实际数值展示待推送更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.13`：充值账单地区常用标签可自定义编辑（默认新增「黑充」）+ 并发小格子可视化

- **需求**：让「充值账单地区」的常用快选标签支持用户自定义增删编辑并默认加上「黑充」；将账户行「状态 / 负载」内的并发由纯数字改为最多 8 格的小格子可视化指示器（超出 8 路按比例折算）。
- **改动**：
  - 后端：`backend/src/domain.rs` 在 `Config` 新增 `region_presets`（默认 `美区 / 菲区 / 智利 / 埃及 / 土区 / 印度 / 巴西 / 尼日利亚 / 加拿大 / 黑充`），并在 `Config::validate()` 校验最多 30 个、单标签 1–20 字符且去重，随插件配置与全量快照持久化。
  - 前端：`frontend/src/types.ts`、`frontend/src/App.vue`、`frontend/src/components/LifecycleView.vue`、`frontend/src/style.css`：将静态预设升级为响应 `config.regionPresets` 的可编辑标签组；在单号「账户设置」与批量「改并发」弹窗的「充值账单地区」右侧新增「编辑标签 / 完成编辑」行内管理（支持逐项点 `×` 删除、回车/点击添加新标签、一键恢复默认），输入未收录标签时自动提供「+ 存为标签」快捷按钮，并同步透传至「生命周期」充值周期表单；同时将「状态 / 负载」的并发指标升级为最多 8 格小格子（`<=8` 每格=1 并发，`>8` 固定 8 格等比点亮，按空闲/正常青绿/≥75%琥珀/满载红变色）+ 紧凑 `used/total`。
  - 版本与文档：递增补丁版本至 `0.1.13`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.13.md`，同步更新 `README.md` 与 `TASKS.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（66 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证默认显示含「黑充」的 10 个常用标签、编辑标签增删/存为标签/恢复默认，以及主表并发小格子（`2/5` 5 格亮 2 绿、`0/10` 8 格全灰、`4/4` 4 格全红、`3/10` 8 格按比例亮 2 绿）无溢出与零控制台报错。
- **未验证项 / 限制**：真实 CPR 宿主机线上重启后 `config.regionPresets` 持久化读回待推送更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.12`：正常分组各模型可用并发、账单地区与代理 IP 地区双展示、新增「加拿大」预设与 README 截图

- **需求**：在面板显示正常分组可用并发及每个模型的可用并发；账户列表同时区分显示「账单地区」与「代理 IP 地区」；充值地区快选新增「加拿大」；在 `README.md` 补充模拟数据界面预览截图。
- **改动**：
  - 后端：
    - `backend/src/domain.rs`、`backend/src/host.rs`：`Account` 补充解析 CPR `/api/admin/accounts` 的 `modelAccess.mode / models` 与 `quota.modelRateLimits`（过滤已过期冷却）；新增 `host::group_models`（`/api/admin/account-groups/models?id=`）与 `host::account_models`（`/api/admin/accounts/models?accountId=`，6s 超时）。
    - `backend/src/main.rs`：注册并实现完全无锁路由 `GET api/concurrency/models`（10 分钟内存模型目录缓存 + 8 路并发拉取 + `?refresh=1` 强刷），新增 `compute_normal_concurrency()` 聚合正常分组总可用并发、按套餐档位并发与按每个模型可用并发（综合组模型目录、账号目录、黑白名单与单模型限流冷却）；新增单元测试 `computes_normal_group_and_per_model_concurrency` 并更新路由覆盖断言。
    - `backend/src/lifecycle.rs`：同步 `CAD → 加拿大` 自动币种映射。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`、`frontend/src/components/QuotaSummaryStrip.vue`：顶部统计条新增「**正常并发 可用/总并发 ▾**」胶囊（0ms 即时计算，按余量自动配色），点击展开「正常分组可用并发」浮层（3 格总览、按套餐档位、按每个模型可用并发进度条 + 冷却号标记 + 关键词筛选与刷新按钮）。
    - `frontend/src/App.vue`、`frontend/src/components/LifecycleView.vue`、`frontend/src/style.css`：主表「分组 / 地区」列同时展示**充值账单地区**徽章（青/蓝/虚线）与**代理 IP 地区**徽章（国旗代码 / 直连 / 已停用代理提示）；常用充值地区快选新增「**加拿大**」（同步更新 `CAD → 加拿大`）。
  - 文档与版本：递增补丁版本至 `0.1.12`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.12.md`，拷贝两张模拟数据预览图至 `docs/screenshots/accounts.png` 与 `docs/screenshots/lifecycle.png` 并嵌入 `README.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（66 项单元测试含 `computes_normal_group_and_per_model_concurrency` 与 `GET api/concurrency/models` 路由注册断言 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证了主表每行同时清晰展示账单地区与代理 IP 地区、`账户设置` 显示第 9 个 `加拿大` 快选标签、顶部 `正常并发` 胶囊点击展开 3 格总览 + 套餐档位 + 7 个模型可用并发与冷却标识、输入 `pro` 即时筛选 2 个模型、零控制台报错、零失败请求与零横向溢出；并根据截图复核精简列标题消除省略号截断、将浮层左对齐胶囊。
- **未验证项 / 限制**：真实 CPR 宿主机线上 `/api/admin/account-groups/models` 与 `/api/admin/accounts/models` 汇总耗时及模型覆盖待推送 `v0.1.12` 并更新后实测。

## 2026-12-29 (Asia/Shanghai) — 文档更新：重写 `README.md` 并推送 `v0.1.10` / `v0.1.11`

- **需求**：更新项目 `README.md` 对齐当前 `CPR 哨兵`（`v0.1.11`）全部实际功能与仓库链接，并推送 `main` 与 `v0.1.10` / `v0.1.11` 标签触发 GitHub Actions 构建发布。
- **改动**：重写 `README.md`，移除遗留原版 `v3.7.2` 旧链接与旧流程说明，补充四合一智商检测、容错时间线、复活观察期、三态改名、7 天额度预估、自动刷令牌、充值账单地区、实时负载、统一账户设置、永久沉淀生命周期与周期回本、企微多条定时日报、安装升级及 `v0.1.0`–`v0.1.11` 版本记录。
- **验证**：纯文档变更，核对所有相对路径（`docs/releases/v0.1.*.md`、`scripts/export_from_sub2api.py`、`TASKS.md`、`DEVELOPMENT_LOG.md`、`docs/usage.md`、`docs/development.md`）与仓库链接均存在有效。

## 2026-12-29 (Asia/Shanghai) — `v0.1.11`：生命周期永久沉淀、每充值周期产额与回本分析、全新「账号生命周期档案」

- **需求**：参考 `sub2api-z`「账号生命周期档案」升级生命周期页与详情弹窗；增加每个账号**每个充值周期产生的额度与回本分析**；确保账号从 CPR 删除后生命周期数据永不删除、持续沉淀，只区分「正常使用中」与「已删除归档」。
- **改动**：
  - 后端：
    - `backend/src/lifecycle.rs`：
      - 扩展 `LifecycleProfile` 永久沉淀快照字段（`registered_at`、`first_used_at`、`last_used_at`、`billing_region`、`snapshot_proxy_name`、`snapshot_groups`、`recent_bars`、`billing_period`、`billing_cycles`、`daily_stats`），删号仅置 `stage = archived` 永不删除，分片瘦身优先裁剪旧日表/事件而不丢弃周期与产出。
      - 升级 `UsageAccumulator` 按 `(account_id, Asia/Shanghai YYYY-MM-DD)` 采集全终态（产额、Input/Output/CacheRead/CacheWrite/Total Token、成功/失败/取消、401/403/429/503/5xx/Other 错误拆解、TTFT/总耗时），并由 `sync_accounts` 同步每日智商探测轮次与 30 格色条。
      - 新增 `BillingCycle` 自动建期与续费滚动（`ensure_billing_cycles`）、`query_account_usage` 对接 CPR `host.query_usage_statistics(account_ref, [start_ms, end_ms))` 拉取单账号窗口权威产额并结合本地日表兜底、`refresh_profile_cycles` / `refresh_active_current_cycles`、回本倍数（CNY 按 7.2 折算 USD）、双轨日历 `build_daily_health`、主线 `<1h` 抖动合并 `merge_mainline_segments`、套餐阶段产额 `build_plan_journey`、区间统计 `build_range_stats` 与同邮箱历史关联 `relatedProfiles`；新增 2 项单元测试。
      - 扩展 `ProfileUpdatePatch` 支持整条套餐历程替换（`replacePlanHistory`）、充值周期增删改（`upsertCycle` / `deleteCycleId`）、注册日期与账单地区更新。
    - `backend/src/manager.rs`、`backend/src/main.rs`：在 `finish_tick` 空闲维护加入每 10 分钟自动 `auto_sync_lifecycle` 防止漏沉淀；手动「同步账户与周期」并发刷新活跃账号当前周期产额；新增无锁管理路由 `POST api/lifecycle/detail` 并加入 `fn registration()` 与路由覆盖单测；修改账单地区时同步写入生命周期档案。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补充周期回本、双轨日历、主线分段、区间统计与同邮箱关联类型及 `api.lifecycleDetail()`。
    - `frontend/src/components/LifecycleView.vue`：
      - 列表页升级为「全部沉淀档案（正常使用中 / 已删除归档永不删除）」「累计总产出」「综合回本倍数」「已删除沉淀 / 正常率」四卡概览，新增「地区筛选」与「充值周期 & 回本」主表列。
      - 重构「账号生命周期档案」弹窗：顶部身份与 6 格里程碑（无截断 `YYYY-MM-DD HH:mm`）、核心「充值周期产额与回本分析」卡片（进度条、倍数、净盈亏、刷新产额与行内增删改周期表单）、「全生命周期轨迹」（套餐升级历程行内编辑 + 双轨日历视图 + 主线/原始分段切换 + 30 格 0ms 悬浮色条）、同邮箱历史服役切换、`今日 / 近 7 天 / 近 30 天 / 全生命周期 / 自定义` 区间 4 卡统计（官方标准产额、Token 构成与缓存命中率、有效成功率与 TTFT、上游错误拆解）、分类事件时间线与复盘备注编辑。
  - 版本与发布：递增补丁版本至 `0.1.11`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.11.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（65 项单元测试含周期回本/抖动合并/路由注册断言 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：验证了列表页四卡与「正常使用中 / 已删除归档」两态沉淀、点开活跃号与已删除归档号档案弹窗、新增第 3 期充值周期并即时计算 `1.53x` 回本与综合 `3.23x`、套餐升级历程卡片、双轨日历悬停读数联动、主线/原始分段切换、切换「近 7 天」更新 4 张区间统计卡、零控制台报错、零失败请求与零横向溢出；并根据截图复核进一步优化了 6 格里程碑日期格式消除省略号截断及周期标题按钮排版。
- **未验证项 / 限制**：真实 CPR 宿主机线上 `query_usage_statistics(account_ref)` 按账号周期窗口返回数据与后台 10 分钟自动归档实测待推送 `v0.1.11` 并更新后验证。

## 2026-12-29 (Asia/Shanghai) — `v0.1.10`：「地区」正式对齐为充值账单地区（自动识别账单币种 + 手动快选覆盖 + 动态地区筛选）

- **需求**：澄清「地区」应为订阅**充值账单地区**（延续此前 `sub2api-z` 的 `美区 / 菲区 / 智利 / 埃及 / 土区 / 印度 / 巴西 / 尼日利亚` + 自定义输入与「全部地区」筛选设计），而非出口代理所在国家；出口代理仍可在账户设置中独立配置。
- **改动**：
  - 后端：
    - `backend/src/host.rs`：`host::personal_info()` 解析 CPR `/api/admin/accounts/personal-info` 已返回的 `subscription.billingCurrency`（转大写）写入 `SubscriptionCache.billing_currency`。
    - `backend/src/health.rs`、`backend/src/lifecycle.rs`、`backend/src/manager.rs`：`SubscriptionCache` 新增 `billing_currency`、`AccountHealthRecord` / `AccountHealthView` / `AccountTimelineDetail` 新增 `region_override`（自动纳入 `health` 状态与全量快照导入/导出）；新增 `HealthStore::set_region_overrides()` 与 `Manager::set_account_regions()` 支持单号与批量保存或清空回退自动识别。
    - `backend/src/main.rs`：在 `registration()` 注册 `POST api/health/region`（并更新 `registration_exposes_all_account_and_management_routes` 单元测试覆盖），在无队列锁分支处理单号/批量地区保存（1–20 字符校验）。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补充 `SubscriptionCache.billingCurrency`、`AccountHealthView.regionOverride` 与 `api.setRegions()`。
    - `frontend/src/App.vue`、`frontend/src/style.css`：新增 `REGION_PRESETS` 8 常用充值地区与 `CURRENCY_REGION_MAP`（覆盖 20 种常见币种）；主表「分组 / 地区」列改为展示账单地区徽章（手动青色 `.is-manual` > 币种自动识别蓝色 `.is-auto` > 未设虚线 `.is-unset`「设地区」），悬停提示同时保留出口代理与 IP 信息；筛选栏新增动态「全部地区」下拉（统计各地区账号数与「未设置地区」），搜索框支持检索账单地区；单号「账户设置」弹窗与批量「改并发」弹窗新增「充值账单地区」8 快选标签 + 自定义输入 + 自动识别币种提示，保存时与账户设置/批量限流并行落库。
  - 版本与发布：递增补丁版本至 `0.1.10`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.10.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（63 项单元测试 + 1 项宿主兼容测试，含 `POST api/health/region` 注册断言）全部通过。
  - 浏览器模拟实测（1440×900）：验证了主表手动青色（`土区`、`美区`）、自动蓝色（`美区`、`智利`）与未设虚线（`设地区`）区分展示；验证了工具栏「全部地区」下拉计数（`美区 (2) / 智利 (1) / 土区 (1) / 未设置地区 (1)`）与筛选/重置；验证了点击「设地区」打开「账户设置」8 快选标签选 `菲区` 保存后原地更新；验证了 `TRY` 自动识别提示与零控制台报错、零失败请求、零横向溢出。
- **未验证项 / 限制**：真实 CPR 宿主机下各订阅账号 `personal-info` 返回的 `billingCurrency` 实际覆盖率及持久化落库待推送 `v0.1.10` 并更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.9`：快捷升级/到期筛选条、账号地区展示与单号/批量账户设置弹窗

- **需求**：在账户列表增加「付费 | 可升级 ≥ N 天 | 观察中 < N 天 | 快到期 ≤ M 天 | 设置天数」快捷筛选条；展示每个账号的出口地区/代理；支持在插件内直接打开每个账号的设置弹窗（名称、备注、启停、代理、并发/RPM、权重、分组）。
- **改动**：
  - 后端：
    - `backend/src/domain.rs`、`backend/src/host.rs`：`Account` 补充 `notes`、`weight`、`outboundProxyId`、`outboundProxyName`、`outboundProxyEndpoint`、`proxyCountry`、`proxyRegion`、`proxyCity`、`proxyExitIp`，新增 `OutboundProxy` 与 `host::proxies()`（读取 CPR `/api/admin/proxies`）；新增 `host::update_account_settings()` 对接 CPR `/api/admin/accounts/detail` + `/api/admin/accounts/update`（并修复 `rename_account` 保留 `outboundProxyId`）；`host::update_accounts_limits()` 支持可选批量修改 `outboundProxyId`。
    - `backend/src/passive.rs`、`backend/src/main.rs`：注册并实现无锁路由 `POST api/accounts/update`（更新单测路由覆盖列表）；`GET api/bootstrap` 并发附带 `proxies`；`POST api/accounts/limits` 扩展支持批量修改 `outboundProxyId`。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补充 `OutboundProxy`、账号地区/备注/权重字段与 `api.updateAccountSettings()`。
    - `frontend/src/App.vue`、`frontend/src/style.css`：在 `.selection-bar` 新增胶囊式「付费 | 可升级 ≥ N 天 | 观察中 < N 天 | 快到期 ≤ M 天 | 设置天数」快捷筛选条与天数设置弹窗（同步更新 `quotaEstimate.expiryWarnDays`、`wecom.expiringDays` 与 `wecom.upgradeStreakDays`）；「分组」列升级为「分组 / 地区」，展示国旗地区/代理名或「直连」并支持点击直达设置；操作列新增紧凑设置图标按钮，打开单号「账户设置」弹窗（改名、启停、出口代理、并发/RPM、权重、分组、备注），同时批量「改并发」弹窗支持批量绑定/解除出口代理；搜索框支持按地区/代理名/备注检索。
  - 版本与发布：递增补丁版本至 `0.1.9`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.9.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（63 项单元测试 + 1 项宿主兼容测试，含 `POST api/accounts/update` 注册校验）全部通过。
  - 浏览器模拟实测（1440×900 与 390×780）：验证了快捷筛选条点击筛选与清除、「设置天数」持久化即时更新胶囊数值、「分组 / 地区」国旗显示与直连切换代理、单号「账户设置」保存并原地刷新地区与并发、7 控件操作列单行零溢出（`-7px` 余量）以及移动端弹窗与筛选条无横向溢出，零控制台报错与失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机 `/api/admin/proxies` 与 `/api/admin/accounts/update` 落库待推送 `v0.1.9` 并更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.8`：缺失到期日期账户自动刷令牌补齐与 6 路并发同步到期

- **需求**：部分已付费账号在 CPR 中未显示订阅到期日期（`personal-info` 返回空），需在缺少到期日期时自动刷新一次 OAuth 令牌再拉取。
- **改动**：
  - 后端：
    - `backend/src/health.rs`：新增 `subscription_missing_expiry()` 与 `subscription_needs_sync(normal_ttl=12h, missing_ttl=30m)`，使缺失到期日的账号每 30 分钟可重试一次而已有日期的账号保持 12 小时周期，并新增对应单元测试。
    - `backend/src/manager.rs`：新增共享辅助函数 `fetch_subscription_with_auto_refresh()`（先查 `personal_info`，若缺失 `expiresAt` 或失败且账号支持凭据刷新且非 `free`，自动调用 `refresh_account_token` 更新缓存后重查 `personal_info`）；`sync_subscriptions` 升级为 6 路并发 `JoinSet` 并返回 `refreshed` 计数；后台 `sync_stale_subscriptions` 优先调度缺到期日的付费账号并将单轮上限由 3 提至 5。
    - `backend/src/main.rs`：单号 `POST api/accounts/refresh` 刷令牌成功后顺带尽力拉取 `personal_info` 写入 `health` 并随响应返回 `subscription`。
  - 前端：
    - `frontend/src/api.ts`、`frontend/src/App.vue`：适配 `syncSubscriptions` 返回的 `refreshed` 计数（提示自动刷令牌数量并在有刷新时静默刷新账户缓存）与单号 `refreshAccountToken` 返回的 `subscription` 即时回填到表格行。
    - `frontend/src/plans.ts`、`frontend/src/style.css`、`frontend/src/App.vue`、`frontend/src/components/LifecycleView.vue`、`frontend/src/components/QuotaSummaryStrip.vue`：新增 `planDisplayName()`、`planTierClass()`、`planSortRank()`，将 `prolite` / `pro` / `promax` 统一展示为 `Pro 100` / `Pro 200` / `Pro 500`，并设计浅/深色主题通用的递进质感徽章（`Plus` 清新蓝 < `Pro 100` 星云蓝紫渐变 < `Pro 200` 皇家紫红渐变白字 < `Pro 500` 黑金至尊渐变香槟金字），同步覆盖主表、筛选下拉、排序、顶部统计浮层与生命周期页。
  - 版本与发布：递增补丁版本至 `0.1.8`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.8.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（63 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：同屏验证了 `Plus`、`Pro 100`、`Pro 200`、`Pro 500` 四档徽章文案与递进渐变视觉对比、顶部统计浮层套餐明细与零控制台报错。
- **未验证项 / 限制**：真实 CPR 宿主机缺到期日期账号自动刷令牌回填效果待推送 `v0.1.8` 并更新后线上实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.7`：修复刷令牌路由注册、根治「回正常」队列锁阻塞、新增统一「改并发 / RPM」

- **问题与需求（来自 `v0.1.6` 线上实测反馈）**：
  1. 点击「刷令牌」提示「请求未在当前插件版本中注册」。
  2. 点击「回正常」依然需要等很久。
  3. 希望在插件内直接统一批量/单号修改账户并发上限（及 RPM 上限）。
- **根因**：
  1. `backend/src/main.rs` 中 `fn registration()` 遗漏声明 `POST api/accounts/refresh`，请求在宿主管理网关层即被拦截。
  2. `backend/src/main.rs` `handle()` 对除 `api/config` 外的所有 POST 请求默认获取 `runtime.queue.lock().await`，而 `run_queue()` 在整个探测网络等待周期（最长 120s）一直持有 `runtime.queue` 锁（尽管 `probe_ready` 已主动释放 `runtime.state` 锁），导致点击「回正常 / 移隔离」被迫苦等当前探测波次跑完；且前端单行 `moveAccountGroup` 复用全局 `pending` 导致整页按钮灰掉。
- **改动**：
  - 后端：
    - `backend/src/main.rs`：在 `registration()` 注册 `POST api/accounts/refresh` 与 `POST api/accounts/limits`，新增单元测试 `registration_exposes_all_account_and_management_routes` 防止再次遗漏；收窄 `runtime.queue` 锁范围，仅队列/任务/指纹库/导入写操作获取 `runtime.queue`，手动移组、续订开关、改名、生命周期与企微测试仅用 `runtime.state`，彻底消除等待探测波次的阻塞；新增完全无锁路由 `POST api/accounts/limits`。
    - `backend/src/host.rs`、`backend/src/passive.rs`：新增 `host::update_accounts_limits()`（分批 1000 个调用 CPR `POST /api/admin/accounts/batch-update`，支持设值 / 恢复默认 `null` / 保持不变，透传宿主报错）及 `patch_cached_accounts_limits()` 原地更新内存缓存。
  - 前端：
    - `frontend/src/api.ts`、`frontend/src/App.vue`、`frontend/src/style.css`：新增 `api.updateAccountsLimits()`；工具栏新增「**改并发**」按钮，支持选择「已选账户」或「当前筛选全部账户」批量修改并发上限与 RPM 上限（三态分段控件：不修改 / 设为固定值 / 恢复全局默认），同时点击任意账户行「状态 / 负载」内的并发/RPM 区域可单号快改；单行 `moveAccountGroup` 改为行级 `movingAccounts` 状态，连续点击多行不锁整页。
  - 版本与发布：递增补丁版本至 `0.1.7`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.7.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（62 项单元测试 + 1 项宿主兼容测试，含新增路由注册断言）全部通过。
  - 浏览器模拟实测（1440×900 与 390×780）：验证了批量「改并发」（统一设并发 8 / RPM 40 即时更新全表）、点击单行负载区单改并发为 3、单行「回正常」即时更新分组、移动端弹窗无横向溢出，零控制台报错与失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机探测进行中点击「回正常」、线上 OAuth 刷令牌与批量 `batch-update` 落库待推送 `v0.1.7` 并在宿主机更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.6`：每号实时并发 / 会话 / RPM 展示与一键「刷令牌」

- **需求**：在账户主表中展示每个账号的并发、活跃会话数与 RPM，并支持直接在哨兵页面一键刷新 OAuth 访问令牌。
- **改动**：
  - 后端：
    - `backend/src/domain.rs`、`backend/src/host.rs`：`Account` 新增 `capacityUsed`、`capacityTotal`、`concurrencyLimit`、`rpmLimit`、`activeSessions`、`currentRpm`、`canRefreshToken`、`accessTokenExpiresAt`；`host::accounts()` 直接解析 CPR `GET /api/admin/accounts` 已返回的 `capacity.usedSlots/totalSlots`、`concurrencyLimit`、`rpmLimit`、`capabilities.credentialRefresh`、`hasRefreshToken` 与 `accessTokenExpiresAt`（零额外 RPC）；新增 `host::refresh_account_token()` 对接 CPR `POST /api/admin/accounts/refresh`（30s 超时并透传宿主错误消息）。
    - `backend/src/metrics.rs`（新增）：轻量纯内存 `RuntimeMetrics`（有界容量，零磁盘 IO），在 `middleware`（`attempt` 阶段）与 `OBSERVE`（`RequestCompleted`）实时采集单账号 60 秒滑动窗口 RPM（按 `request_id` 去重）与 15 分钟活跃会话数（优先解析 `session_id` / `x-session-id` / `conversation_id` 头与 `prompt_cache_key` / `previous_response_id` / `conversation` 正文字段，缺失时回退按 `client_key_id` 聚合，自动跳过内部/管理/探测请求）；新增 2 项单元测试覆盖滑动窗口裁剪、去重与正文会话键提取。
    - `backend/src/passive.rs`、`backend/src/main.rs`：将 `passive` 与 `metrics` 挂入 `Runtime`，`GET api/accounts` 返回前注入实时 RPM 与活跃会话数；新增 100% 无锁路由 `POST api/accounts/refresh`，刷新后调用 `patch_cached_account_token()` 原地更新内存缓存。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补充 `Account` 负载/令牌字段与 `api.refreshAccountToken()`。
    - `frontend/src/App.vue`、`frontend/src/style.css`：原「账户状态」列升级为「**状态 / 负载**」（在状态胶囊下方垂直对齐展示 `并发`、`会话`、`RPM`，活跃蓝字/满载红字，悬停显示完整说明与令牌到期时间；移动端窄屏横向流式排布）；操作列对 `canRefreshToken` 账号新增「**刷令牌**」按钮，支持单行独立加载态与原地更新状态/到期提示，并调整列宽确保 6 按钮行在 1440×900 桌面端单行无溢出。
    - `frontend/src/probeTooltip.ts`、`frontend/src/components/ProbeBarTooltip.vue`、`frontend/src/components/HealthCell.vue`、`frontend/src/components/TimelineModal.vue`：移除主表 30 格探针色条的慢速原生 `title`，改为 `Teleport` 单例 0ms 即时悬浮详情卡片（含状态徽章、耗时、时间、模型与回复/报错摘要，`pointer-events: none` 不挡点击，仅键盘 `:focus-visible` 时聚焦显示避免关闭弹窗误弹）；生命线弹窗内 30 格色条支持悬停即刻切换下方完整详情。
  - 版本与发布：递增补丁版本至 `0.1.6`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.6.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（61 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900 与 390×780）：验证了「状态 / 负载」展示（含满载红字与 `∞` 不限）、行 1–4 展示「刷令牌」且行 5 隐藏、点击行 2「刷令牌」即时弹窗提示到期时间并将状态由「异常」翻为「正常」、6 按钮行单行排版无溢出（`0px` 越界）、主表色条 0ms 悬浮卡片即时显示红/黄/绿详情且点击直达弹窗、弹窗内悬停色格即刻切换详情以及移动端无横向溢出，零控制台报错与失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机在线流量下的实时会话/RPM 观测与 OAuth 刷新响应待推送 `v0.1.6` 并在宿主机更新后验证；`会话` 与 `RPM` 为插件进程内滑动观测值（重启插件后从 0 重新累积），`并发` 与 `上限` 为 CPR 宿主实时权威值。

## 2026-12-29 (Asia/Shanghai) — `v0.1.5`：手动「回正常 / 移隔离」与自动改名响应提速

- **问题**：用户点击单行「回正常」后按钮长时间转圈且整页按钮灰掉，响应耗时 5–10 秒以上。
- **根因**：
  1. 后端 `after_manual_move` → `rename_single_account` 每次都在全局锁内调用 `self.passive.accounts(host)` 全量扫描 `/api/admin/accounts`（80+ 账号耗时数秒，批量移组甚至循环扫 N 次），且 `move_account_group` 串行调用 `runtime` 与 `account_groups`；
  2. 前端 `moveAccountGroup` 成功后又阻塞调用 `await loadAccounts('verify')` 再全量拉一次所有账号，期间整页按钮禁用。
- **改动**：
  - 后端：
    - `backend/src/passive.rs`：新增 `patch_cached_account()` 在改名或移组后原地更新内存缓存。
    - `backend/src/manager.rs`、`backend/src/main.rs`：`rename_single_account` 改为复用 `accounts_cached(host, 120_000, now())` 并返回新名称 `Option<String>`；`move_account_group` 使用 `tokio::join!` 并发核验 `runtime` 与 `account_groups`，并在 `POST api/move-normal` / `move-degraded` 响应中附带可选 `name` 字段。
  - 前端：
    - `frontend/src/api.ts`、`frontend/src/App.vue`：`moveAccountGroup` 收到成功响应后原地更新该账号的 `groups`、`name` 与 `healthAccounts[id].recovery.phase`，立即结束加载态释放操作按钮，并在后台静默触发 `loadHealth()`，彻底消除整表阻塞重拉。
  - 版本与发布：递增补丁版本至 `0.1.5`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.5.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（59 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900）：点击「回正常」立即本地切换分组与顶部计数且不触发整表 `api/accounts` 重载，零控制台报错。
- **未验证项 / 限制**：真实 CPR 宿主机延迟改善待推送 `v0.1.5` 并更新后实测。

## 2026-12-29 (Asia/Shanghai) — `v0.1.4`：纯按时长复活转正、企微多条定时日报（昨日/今日用量）与秒级预览、随机错峰高并发

- **需求（来自 `v0.1.3` 线上实测反馈）**：
  1. 复活观察期改为纯按「持续正常时长」转正常（不再卡 3 次测试门槛）；时间线按次数容错，移除多余的「短降智忽略时长（小时）」。
  2. 企微定时日报支持多条定时（如 08:30 发昨日全部使用量 + 当前账号情况，19:30 发今日截至当前使用量 + 当前账号情况），并修复 `降智总数` 与 `Plus+Pro` 口径不一致问题。
  3. 解决「刷新实时预览」慢卡问题。
  4. 缓解批量检测排队 4–5 分钟问题，支持高并发 + 随机错峰延迟。
- **改动**：
  - 后端：
    - `backend/src/health.rs`：`advance_recovery` 仅按 `elapsed >= observe_ms` 与 `observe_tolerant_errors` 判定毕业回归正常（保留 `min_pass_rounds` 字段反序列化兼容）；`TimelineConfig::default().streak_ignore_hours` 置 `0`。
    - `backend/src/domain.rs`、`backend/src/manager.rs`：默认 `max_concurrency` 由 `4` 提至 `12`（核实 CPR 宿主 `MAX_MODEL_STREAMS_PER_CALL = 16` 硬限制，范围保持 `1..=16`）；新增 `probe_jitter_max_ms`（`0..=30000`，默认 `1500`）并在 `ProbeTask::run()` 中通过 `getrandom` 无锁随机错峰休眠。
    - `backend/src/passive.rs`：`Monitor` 缓存最近拉取的账号快照并暴露 `accounts_cached(host, max_age_ms, now_ms)`。
    - `backend/src/wecom.rs`、`backend/src/main.rs`：
      - 新增 `WeComDigestSlot` 与 `WeComConfig.digest_schedules`（默认预置 08:30 昨日总结 + 19:30 今日播报，最多 12 条，完全兼容旧单条字段）；`WeComState` 按计划追踪 `schedule_dues` 并支持多计划到点依次推送；
      - 接入 CPR SDK `host.query_usage_statistics` 按时区并行查询昨日全天与今日截至当前真实消费金额、请求数与总 Token（`fetch_usage_pair`），新增 `usage_window_label`、`usage_usd`、`usage_requests`、`usage_tokens`、`yesterday_*`、`today_*`、`slot_name` 变量；修复 `degraded_total` 统计口径使其包含 `recovering_total` 与 `plus_degraded + pro_degraded` 对齐；
      - `POST api/wecom/preview` 提前在无锁路径下并行拉取 60 秒账号缓存与用量统计，消除锁竞争慢卡；`POST api/wecom/test` 支持按 `slotId` 发送指定日报。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`、`frontend/src/components/HealthCell.vue`、`frontend/src/components/TimelineModal.vue`、`frontend/src/components/Settings.vue`：
      - 复活观察胶囊精简为 `观察 X小时/24h`（去 `/3轮`）；「降智处理 → 复活观察期」精简为「持续正常时长（小时）」+「观察期偶发容错（次）」；「题库与时间线」移除「短降智忽略时长（小时）」；
      - 主表 `HealthCell.vue` 与 `TimelineModal.vue` 的 30 格探针色条反转为「左新右旧」（最左为最新一轮）；顶部 `QuotaSummaryStrip.vue`、`App.vue` 与 `wecom.rs` 将处于「复活观察中」且已通过 `≥ 3` 次正常探测的账号计入「正常」统计与额度容量（同时保留 `观察中` 提示，分组仍待满观察时长回归）；
      - 「检测请求」新增「随机错峰延迟（毫秒）」并说明宿主 16 路并发流上限；
      - 「企微通知」升级为多条定时日报计划管理卡片（新增/删除/独立启停/昨日或今日使用量/单条预览/单条立即发送），并基于缓存变量与预设实现 **0ms 本地即时预览**。
  - 版本与发布：递增补丁版本至 `0.1.4`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.4.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（59 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900 与 390×780）：验证了主表复活观察胶囊无 `/3轮`、`检测请求` 新增随机错峰延迟、`题库与时间线` 已移除短降智忽略时长、`降智处理` 已移除最少通过轮数，以及 `企微通知` 多条定时日报（08:30 昨日全天 / 19:30 今日当前）切换与 0ms 本地预览更新、新增与删除计划，零控制台报错与失败请求。
- **未验证项 / 限制**：真实 CPR 宿主机 `host.usage.statistics.query` 返回值与 `v0.1.4` Linux `x86_64` 打包发版待推送后在宿主机验证；单次维护回调最高并行数受 CPR 宿主 `MAX_MODEL_STREAMS_PER_CALL = 16` 限制。

## 2026-12-29 (Asia/Shanghai) — `v0.1.3`：修正额度默认基准与 3% 反推、探针完整回复/报错详情与排队状态数防抖

- **需求（来自 `v0.1.2` 线上实测截图反馈）**：
  1. 修正 7 天额度预估：`< 3%` 默认值更新为 `plus=70`、`pro100=550`、`pro200/pro=1100`、`pro500/promax=2800`，达到 `3%` 及以上即按「使用量 ÷ 百分比」反推；同时修复表格列内 7d 重置日期右侧被裁切的问题。
  2. 探针 30 格色条支持查看完整的模型回复答案或请求报错详情（而不仅是短 Tooltip）。
  3. 顶部「正常 Plus / 正常 Pro / 降智 Plus / 降智 Pro」只要账号当前状态未真正改变，排队/复测/观察期间保持数量不变，不再少算。
- **改动**：
  - 后端：
    - `backend/src/health.rs`：更新 `default_plan_quota()` 为 `plus=70 / team=70 / pro100=550 / pro200=1100 / pro=1100 / pro500=2800 / go=30`，新增 `QuotaEstimateConfig::migrate_legacy_defaults()` 自动平滑迁移未修改过的旧版默认值（附单元测试）；`ProbeBar` 新增可选 `job_id` 并将 `preview` 留存上限提升至 600 字；新增 `HealthStore::record_error_bar()`，任务失败时仅追加黄色报错格与报错文本，不改动正常/降智时间线与恢复阶段。
    - `backend/src/manager.rs`：`load()` 时调用 `migrate_legacy_defaults()`；`ProbeCaseResult.answer_preview` 上限提升至 800 字；任务 `failed` 收尾时写入 `record_error_bar()` 并递增 `healthRevision`。
    - `backend/src/wecom.rs`：反推阈值同步改为 `share >= 0.03`，并将 `recovering` 归入未恢复的 `degraded` 计数口径（同时保留独立 `recovering` 统计变量）。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/App.vue`、`frontend/src/components/QuotaSummaryStrip.vue`、`frontend/src/components/Settings.vue`、`frontend/src/style.css`：
      - 同步新版默认套餐额度与 `share >= 0.03` 反推逻辑及设置页文案；
      - `App.vue` 新增 `latestCompleted`（仅取最近已完成的 `degraded` / `no_match` 任务），`QuotaSummaryStrip.vue` 与 `accountResultCategory` 均不受排队中/运行中/待测试分组/复活观察期影响，保持当前状态数稳定；
      - 调整 `plan` 列最小宽至 `216px`、`.q-track` `min-width: 28px`，避免 `7d` 重置日期裁切。
    - `frontend/src/components/HealthCell.vue`、`frontend/src/components/TimelineModal.vue`：每颗探针色条改为可点击按钮，点击直达弹窗并高亮对应轮次，在 30 格色条下方新增「返回详情 / 报错内容」展示框（可完整滚动/选中、一键复制，支持跳转对应完整检测报告）。
  - 版本与发布：递增补丁版本至 `0.1.3`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.3.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（59 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900 桌面端与 390×780 移动端）：验证了 `pro 3% $71.7 → 预估 $2.4K / 剩 $2.3K`、`promax 2% → 默认 $2.8K`、`plus 2% → 默认 $70.0`、7d 重置日期零裁切、排队中与观察中账号不导致顶部正常/降智计数减少，以及点击红/黄探针色条弹出并复制完整回复与 HTTP 503 报错详情，零控制台报错。
- **未验证项 / 限制**：`v0.1.3` Linux `x86_64` 打包与线上 CPR 宿主机实测待推送 `v0.1.3` 标签后验证。

## 2026-12-29 (Asia/Shanghai) — `v0.1.2`：企业微信实时/定时通知、7d 主窗口识别修复、5h/7d 重置时间显示与正常分组移组保护

- **需求**：
  1. 新增企业微信机器人 Webhook 通知，支持状态变更实时告警与定时汇总报告（含预设与自定义模板）。
  2. 账户主表「订阅 / 额度 / 到期」列的 `5h` / `7d` 进度条直接显示重置时间，并修复实机截图中 Pro / ProMax 账号 7 天窗口未显示（被错归入 `5h`）的问题。
  3. 新增「仅自动迁移正常分组内的账号」保护开关，避免非正常分组账号在测出降智时被误移入隔离组。
- **改动**：
  - 后端：
    - `backend/src/wecom.rs`：新增企微通知模块（`WeComConfig`、`WeComState`、`PRESET_BRIEF`、`PRESET_STANDARD`、`build_digest_vars`、`render_digest_markdown`、`render_event_markdown`、`send_markdown`），通过 CPR 宿主托管出站 `host.http` 发送 Markdown 消息，附配置校验与模板渲染单元测试。
    - `backend/src/host.rs`：重构 `extract_quota_windows`，按 `accountWide` 优先（屏蔽单模型限流窗口覆盖），并严格先按 `windowSeconds` 时长（`518400..=691200` / `>=2d` 归 `7d`，`14400..=21600` 归 `5h`）判定窗口类型，彻底修复 OpenAI Pro/ProMax 单 7 天 `primary` 窗口误判为 `5h` 的根因；新增 `extract_quota_windows_respects_duration_and_account_wide_priority` 单元测试。
    - `backend/src/domain.rs`、`backend/src/manager.rs`、`backend/src/main.rs`：
      - `Config` 新增 `wecom: WeComConfig` 与 `only_move_from_normal_groups: bool`（含正常分组非空且与隔离组互斥校验）；
      - `apply_group_action` 在开启 `only_move_from_normal_groups` 时核验来源分组是否属于 `normal_groups()`，不属于则跳过移组（`group_state = "skipped"`，消息显示「未在正常分组，已保留原分组」），并在任务快照及 `prepare_test_group` 中保留所需 `normal_group_ids` / `original_group_ids`；新增 `only_move_from_normal_groups_validation_and_skip_message` 单元测试；
      - `Control` 新增 `wecom_state`，在 `set_config` 计算 DST 安全下次定时汇总时间，在 `start_tick` 驱动定时汇总，在 `on_job_completed` 驱动 3 类实时告警；新增 `POST api/wecom/preview`、`POST api/wecom/test` 并在 `GET api/bootstrap` 附带 `wecomState`。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`、`frontend/src/components/Settings.vue`：新增「企微通知」配置页（发送统计状态条、Webhook 掩码显隐、测试/立即汇总发送、3 类实时告警开关、每日/间隔调度与时区、精简/标准/自定义模板与 22 变量快捷胶囊、实时预览框）；在「降智处理 → 确认降智后」新增「仅自动迁移『正常分组』内的账号」开关与实时校验提示。
    - `frontend/src/App.vue`、`frontend/src/style.css`：新增 `formatResetShort(iso, now)`，在 `5h` / `7d` 进度条右侧直接显示短格式倒计时或日期时间（`<24h` 显示 `42m`/`3h15m`，`>=24h` 显示 `MM-DD HH:mm`），微调 `plan` 列最小宽至 `190px` 及 `.q-row b` 最小宽至 `32px`。
  - 版本与发布：递增补丁版本至 `0.1.2`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.2.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（58 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900 桌面端与 390×780 移动端）：验证了「企微通知」全交互、主表 `5h` / `7d`（含 `promax` 单 7 天窗口与 `100%` 间距）重置时间展示，以及「降智处理」中「仅自动迁移正常分组内的账号」开关与保存校验，零控制台报错与失败请求。
- **未验证项 / 限制**：真实企微机器人 Webhook 出站送达与 `v0.1.2` Linux `x86_64` 打包发布待推送 `v0.1.2` 标签后由 GitHub Actions 与 CPR 宿主机实测验证。

## 2026-12-29 (Asia/Shanghai) — `v0.1.1`：续订本地开关、单号已用/预估额度与完整健康生命线弹窗

- **需求**：
  1. 将账户行 `续订 / 不续` 改为可点击切换的本地标记开关，并支持按续订状态筛选整理。
  2. 在每个账号行直接展示单号的「使用额度」「预估额度」与「预计剩余」。
  3. 点击账户行「已降智 / 全部正常 / 状态时长」直接弹出完整健康生命线条与分段明细。
- **改动**：
  - 后端：
    - `backend/src/health.rs`：`AccountHealthRecord` 新增持久化 `renew_override: Option<bool>`（优先于上游自动同步，不被 `sync_subscriptions` 覆盖）；新增 `AccountTimelineDetail`、`build_timeline_detail()`、`HealthStore::set_renew_override()`、`HealthStore::timeline_of()`，并将快照内 `recent_segments` 保留条数提升至 24。
    - `backend/src/lifecycle.rs`：`sync_accounts` 优先同步 `renew_override`，新增 `set_subscription_renew()` 保持与生命周期档案同步。
    - `backend/src/host.rs`：`extract_usage_usd` 同时兼容 `usage.costs` 与 `usage.billingAmountUsd`。
    - `backend/src/manager.rs`、`backend/src/main.rs`：新增 `GET api/health/timeline?accountId=...` 与 `POST api/health/renew`。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补充 `renewOverride`、`AccountTimelineDetail`、`api.healthTimeline()` 与 `api.setRenew()`。
    - `frontend/src/components/TimelineModal.vue`：新增「健康生命线」弹窗（3 张 KPI 卡、按真实时长比例渲染的绿/红完整生命线条及交互聚焦条、探针最近 30 轮色条、由近到远分段明细、直达完整生命周期档案按钮）。
    - `frontend/src/components/HealthCell.vue`、`frontend/src/App.vue`、`frontend/src/style.css`：状态/时长区改为可点击按钮触发 `openTimeline`；`订阅 / 额度 / 到期` 列将续订升级为乐观更新开关（`续订 / 不续 / 未标`）并新增 `用 $X 预估 $Y 剩 $Z` 行；工具栏新增「全部续订」筛选下拉。
  - 版本与发布：递增补丁版本至 `0.1.1`（`plugin.json`、`backend/Cargo.toml`、`backend/Cargo.lock`、`frontend/package.json`），新增 `docs/releases/v0.1.1.md`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过、`node scripts/api_smoke.mjs` 通过。
  - `cargo fmt --check` 通过、`cargo clippy --locked --offline --all-targets -- -D warnings` 零警告通过、`cargo test --locked --offline`（54 项单元测试 + 1 项宿主兼容测试）全部通过。
  - 浏览器模拟实测（1440×900 桌面端与 390×780 移动端）：验证了续订开关点击切换与「全部续订」筛选、单号 `用/预估/剩` 额度展示（1440px 表格零横向滚动、操作列单行对齐）、点击 `已降智 / 状态时长` 弹出 4 段比例生命线弹窗与点击绿段更新聚焦详情、移动端卡片与弹窗零溢出零重叠，零控制台报错与失败请求。
- **未验证项 / 限制**：`v0.1.1` Linux `x86_64` 打包与线上 CPR 宿主机更新验证待推送 `v0.1.1` Tag 后由 GitHub Actions 完成发布。

## 2026-12-29 (Asia/Shanghai) — 发布 `v0.1.0` GitHub Release 支持 CPR 直接拉取更新

- **需求**：用户在 CPR「插件管理 → 安装插件 → GitHub」填写 `https://github.com/ZluxYao/cpr-sentinel` 直接获取与更新插件，需要发布正式 GitHub Release（`v0.1.0`）。
- **改动**：
  - 新增 `docs/releases/v0.1.0.md` 发布说明。
  - 创建并推送 `v0.1.0` 标签触发 `.github/workflows/build.yml` 自动构建并发布 `personal.cpr-sentinel-0.1.0-x86_64-unknown-linux-gnu.tar.gz` 与 `.sha256` 至 GitHub Releases。
- **验证**：`c3c08fd` 已在 GitHub Actions 完整通过 `x86_64` 与 `aarch64` 双架构打包与全量 181 项 RPC 回归（15m21s 全绿）；本次推 `v0.1.0` Tag 触发正式发布流程。

## 2026-12-29 (Asia/Shanghai) — 优化 GitHub Actions CI 构建耗时（仅 x86_64）

- **问题**：每次推送到 `main` 后 CI 需要 25–30 分钟（主要耗时来自 `protocol_smoke.py` 中 181 项含真实 `sleep(25~125s)` 超时模拟用例、每次重新从源码 `cargo install --force` 编译 `cpr-plugin` 打包器、双架构重复构建以及日常构建开启 LTO + `CARGO_BUILD_JOBS=2`）。
- **改动**：
  - `.github/workflows/build.yml`：
    - 仅构建 `x86_64-unknown-linux-gnu`（同步更新 `release` 校验与标题）。
    - 缓存 `.cache/tools`（按 `scripts/install_packager.py` 与 `backend/Cargo.toml` 哈希），命中缓存时跳过每次从源码编译 `cpr-plugin`（省约 2–3 分钟）。
    - 非 `v*` 标签推送关闭重 LTO（`CARGO_PROFILE_RELEASE_LTO=off`、`CODEGEN_UNITS=16`），仅正式 Tag 发版开启 `lto=thin` + `codegen-units=1`；`CARGO_BUILD_JOBS` 调至 `4`。
    - 将耗时约 25 分钟的全量 `protocol_smoke.py` 改为 PR 自动触发或手动 `workflow_dispatch` 勾选 `run_full_rpc_regressions` 时运行；常规 `main` 推送仍完整执行 `pnpm build`、`cargo fmt --check`、`cargo test`（55 项）、`cargo clippy -- -D warnings`、`api_smoke.mjs`、`cargo build --release`、`cpr-plugin package` 以及 `verify_artifact.py`（实跑打包二进制端到端评分校验）。
    - 新增 `concurrency.cancel-in-progress: true` 防止连续推送排队堆积。
- **验证**：核对工作流 YAML 语法与触发条件，暂存本地提交待用户确认后推送。

## 2026-12-29 (Asia/Shanghai) — CI 构建产物命名附带版本号

- **需求**：将 GitHub Actions 上传的构建产物包名由 `plugin-<target>` 改为附带插件版本号（如 `cpr-sentinel-v0.1.0-x86_64-unknown-linux-gnu`）。
- **改动**：
  - `.github/workflows/build.yml`：`Check release version` 步骤输出 `steps.version.outputs.value`，`actions/upload-artifact` 名称改为 `cpr-sentinel-v${{ steps.version.outputs.value }}-${{ matrix.target }}`，`release` 任务的 `actions/download-artifact` 匹配模式同步改为 `cpr-sentinel-*`（内部 `.tar.gz` 已由 `cpr-plugin package` 自动命名为 `personal.cpr-sentinel-<version>-<target>.tar.gz`）。
- **验证**：核对 YAML 缩进与 Python 版本校验输出脚本语法无误，提交并推送触发 CI 构建。

## 2026-12-29 (Asia/Shanghai) — 本地 Rust 1.99.1 工具链验证、Clippy/Fmt 与 RPC 回归修复

- **问题**：首次推送 `d5cb05b` 到 GitHub Actions 后，`Build plugin` 在 `cargo fmt --check` 步骤失败；同时需要完成此前本机未验证的 Rust 编译、Clippy、单元测试与 `protocol_smoke.py` 全量 RPC 回归。
- **改动**：
  - 本机通过官方 `rustup` 安装与 `rust-toolchain.toml` 一致的 `1.99.1-aarch64-apple-darwin`（含 `rustfmt`、`clippy`）。
  - `backend/src/*.rs`：执行 `cargo fmt --manifest-path backend/Cargo.toml` 统一格式化。
  - `backend/src/host.rs`、`backend/src/manager.rs`：新增 `ExecuteOverrides<'a>` 结构体合并 `host::execute` 的模型与推理覆盖参数，消除 `clippy::too_many_arguments`（`-D warnings` 下唯一告警）。
  - `scripts/protocol_smoke.py`：在 Mock 宿主 `host.http.dispatch` 中补齐 `/api/admin/accounts/personal-info?` 与 `/api/admin/accounts/update` 路由处理（解决后台空闲订阅同步触发的 `AssertionError`）。
- **验证**：
  - `cargo fmt --manifest-path backend/Cargo.toml --check`：通过（0 差异）。
  - `cargo clippy --manifest-path backend/Cargo.toml --locked --offline --all-targets -- -D warnings`：通过（0 警告 0 错误）。
  - `cargo test --manifest-path backend/Cargo.toml --locked --offline`：通过（54 项单元测试 + 1 项 `host_compatibility` 全部通过）。
  - `python3 scripts/protocol_smoke.py --binary backend/target/debug/cpr-sentinel -v`：181 项完整 RPC 回归中 180 项通过；唯一报错的 `test_invalid_samples_keep_healthy_worker` 是因测试脚本直接读取 Linux `/proc/{pid}/task/{pid}/children`（macOS 无 `/proc`，Linux CI 环境下可用）。
- **未验证项 / 限制**：Linux 目标（`x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu`）打包、第 181 项依赖 `/proc` 的回归用例及真实 CPR 宿主机安装运行待 GitHub Actions 构建完成后验证。

## 2026-12-29 (Asia/Shanghai) — 顶部额度统计条、默认单题探针、手动隔离联动与全量代码/UI 排查修复

- **需求**：
  1. 将 `糖果推理`（包含 `21` 即对）与 `tibo探针`（`True` 即对）完整内置并默认只启用 1 道题（`tibo探针` 启用、`糖果推理` 停用可随时开启），减少单次检测消耗。
  2. 明确并打通账户主表的「移隔离 / 回正常」手动隔离入口与后台状态联动。
  3. 在账户检测页顶部补齐 `付费账号 / 正常 Plus / 正常 Pro / 降智 Plus / 降智 Pro / 不限最大额度 / 按限制最大额度 / 剩余可用（不限）/ 剩余可用（按限制）` 汇总统计条及点击分布浮层。
  4. 全面排查并修复前后端隐患与截图中发现的 UI 截断/换行问题。
- **改动**：
  - 后端：
    - `backend/src/probe.rs`：新增精确 `TIBO_PROMPT` 与 `CANDY_PROMPT`；`default_probe_cases()` 内置 `tibo探针`（默认启用，`Contains` 不区分 ASCII 大小写匹配 `True`）和 `糖果推理`（默认停用，`Number` 匹配 `21`）；更新对应单元测试。
    - `backend/src/health.rs`：`QuotaEstimateConfig` 新增 `use_limit`（默认 `true`）与 `count_by`（`verdict`/`group`，默认 `verdict`）及校验；`HealthStore` 新增 `set_manual_phase()`，手动移入隔离/移回正常时同步更新 `recovery.phase` 并递增 `revision`。
    - `backend/src/lifecycle.rs`：修复两处 `&profile.archive_reason.clone()` 传入 `impl Into<String>` 的 Rust 编译错误（`&String` 未实现 `Into<String>`）；修复 `sync_accounts` 中 `segs.len() > MAX_SEGMENTS` 时反复标脏的问题；新增 `record_manual_event()` 记录手动隔离/恢复事件。
    - `backend/src/host.rs`：`DetectionMethod::Probe` 允许在 `output_limit` 且已输出有效正文时接纳回答，避免糖果题推理过长被误判失败。
    - `backend/src/manager.rs`：`move_accounts` / `move_account_group` 改为 `&mut self`，移组成功后调用 `after_manual_move` 同步 `HealthStore`、`LifecycleStore` 及三态自动改名；修复毕业回归正常时未同步更新任务文案及回退至 `normal_groups` 时未清理 `Origins` 的问题。
  - 前端：
    - `frontend/src/components/QuotaSummaryStrip.vue`、`frontend/src/types.ts`、`frontend/src/components/Settings.vue`：新增顶部单行「付费账号与 7 天额度统计条」（含点击展开套餐/分组分布浮层与快捷筛选），在「题库与时间线 → 额度统计条与到期提醒」补齐 `按限制计算可用额度` 与 `正常/降智划分方式` 配置。
    - `frontend/src/components/HealthCell.vue`、`frontend/src/App.vue`、`frontend/src/style.css`：
      - 修复 30 格色条与复活观察胶囊右侧截断（色条改整数 `3px` 宽 + `52px` 标签宽 + `8px` 间距，总宽 `208px`，1180px 窄屏桌面实测留白 `44px`；观察胶囊精简文案并允许安全折行）。
      - 修复仅同步过到期时间但从未检测的账号误显示「全部正常」的缺陷（新增 `hasHealthSignal` 判断与 `已移入隔离` / `尚未检测` 明确状态）。
      - 操作列精简为单行 `检测 | 回正常/回原组 | 移隔离 | 报告 | 档案`（`flex-wrap: nowrap`，零换行）；「移隔离」始终可见，未配置降智隔离分组时点击直接引导至「参数配置 → 降智处理」；移组后立即刷新 `loadHealth()`。
      - 修复 `确认降智` 概览卡与结果筛选仅读 `jobs` 忽略 `HealthStore` 的口径不一致问题；修复移动端（390×780）「生命周期」页 `累计总产出` KPI 卡片标题与金额重叠；弹窗背景强制使用不透明 `var(--surface)`。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过；`node scripts/api_smoke.mjs` 通过。
  - 浏览器模拟实测（1440×900 桌面端、1180×860 窄屏桌面端、390×780 移动端）：验证了 1440px 下顶部 11 项额度统计条单行排布、`付费账号` 浮层展开与 `Escape` 关闭、30 格色条与观察胶囊零截断、未测号正确显示「尚未检测」、操作列全行单行对齐、点击「移隔离」实时更新分组/状态/顶部统计、`确认降智` 概览卡计数与点击筛选联动、移动端 `账户检测` 与 `生命周期` 4 卡零重叠且列表全宽显示，零控制台报错与失败请求。
- **未验证项 / 限制**：当前本机无 Rust 工具链，Rust 编译/单测/Clippy 及真实 CPR 宿主运行待在含 Rust 环境或 GitHub Actions 验证；1180px 窄屏桌面下表格总宽 `1256px` 超过容器 `1101.5px` 时需横向滚动查看「检测时间」列（属表格最小可读列宽约束）。

## 2026-12-29 (Asia/Shanghai) — Phase 3：独立生命周期页、终身产出、删号归档与旧数据迁移

- **需求**：新增独立「生命周期」Tab 页，永久保留所有账号（含已从 CPR 删除的淘汰账号）的套餐演进（`Free → Plus → Pro`）、正常/降智全过程比例时间条与终身总产出（USD / Token / 请求数）；提供 `sub2api-z` / `account-monitor` 旧数据导出脚本与插件内可视化迁移导入，以及跨服迁移用的全量快照导出/恢复。
- **改动**：
  - 后端：
    - `plugin.json`：新增 `lifecycle` 私有状态命名空间（64 条 / 16 MiB / 单条 256 KiB），底层落于 CPR PostgreSQL `plugin_state_records` 并随 CPR 官方 `.sql.gz` 备份自动带走。
    - `backend/src/lifecycle.rs`：新增 32 分片 `LifecycleStore`（含 `index` 索引）、`UsageAccumulator`（挂载 `observer` `RequestCompleted` 实时累加每账号产出，空闲维护与读取时刷盘）、账号自动同步与删号自动永久归档、套餐演进自动追踪与手工补录、终身总产出（`migrated_usd + max(cpr_usd, observed_usd)`）、`sentinel-migration-v1` 迁移预览与幂等导入、`cpr-sentinel-snapshot` 全量快照导出/恢复及单元测试。
    - `backend/src/domain.rs`、`backend/src/host.rs`、`backend/src/health.rs`、`backend/src/manager.rs`、`backend/src/main.rs`：补充解析 CPR 账号的 `upstreamAccountId`、`usageTokens`、`usageRequests`；扩展 `HealthStore` 支持快照导出/合并；新增 `GET api/lifecycle`、`POST api/lifecycle/sync`、`POST api/lifecycle/update`、`POST api/migration/preview`、`POST api/migration/import`、`GET api/snapshot/export`、`POST api/snapshot/import`。
  - 迁移脚本：
    - `scripts/export_from_sub2api.py`：零第三方依赖 Python 3 脚本，通过 `psql` 从 `sub2api-z` PostgreSQL 导出不含任何令牌/密钥的 `sentinel-migration-v1.json`（含账号身份、生命周期档案、套餐演进、历史累计产出与可选 `account-monitor` 题库）。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补全生命周期、迁移预览与全量快照类型与 API。
    - `frontend/src/components/LifecycleView.vue`、`frontend/src/App.vue`、`frontend/src/style.css`：顶部扩为 5 Tab（`账户检测 | 生命周期 | 参数配置 | 检测历史 | 请求观测`），账户行新增「档案」直达入口；实现生命周期 4 卡概览、筛选搜索、套餐演进链、全周期健康轨迹比例条、终身总产出列、档案详情弹窗（含编辑、手工补录套餐阶段、事件时间线）、全量快照导出面板与迁移/快照导入弹窗；修复浏览器移动端（390×780）实测发现的 4 项排版缺陷（无复选框表首列塌陷、4 卡概览 2×2 对齐、手机端卡片堆叠与详情按钮样式、日期输入框边框）。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过；`node scripts/api_smoke.mjs` 通过；`python3 -m py_compile scripts/export_from_sub2api.py` 通过。
  - 浏览器模拟实测（1440×900 桌面端与 390×780 移动端）：验证了 5 Tab 滑块对齐、收紧列宽后 1440px 账户表零溢出零粘性遮挡、「档案」跳转自动开窗、生命周期详情 Hero 卡与手工补录 `pro500` 阶段、活跃/已归档双行展示、全量快照导出与收起、迁移导入弹窗，零控制台报错；根据移动端实测报告修复全部 4 项移动端/表单样式缺陷并重新构建通过。
- **未验证项 / 限制**：当前本机无 Rust 工具链，Rust 编译/单测/Clippy 及真实 CPR 宿主/PostgreSQL 迁移实测待在含 Rust 环境或 GitHub Actions / 线上环境验证；移动端 CSS 修复后尚未二次截图复拍。

## 2026-12-29 (Asia/Shanghai) — Phase 2：复活观察期、三态自动改名、到期提醒与 7 天额度预估

- **需求**：实现降智账号检测到恢复正常后进入「复活观察期」持续观测满 N 小时（默认 24h）及最少轮数再正式回归正常；新增三态自动改名（正常/观察/降智）；接入 CPR 宿主 `personal-info` 订阅到期时间与 `quota.windows` / `usage.costs`，展示账户行 5h/7d 额度条、到期倒计时与顶部 7 天剩余额度预估。
- **改动**：
  - 后端：
    - `backend/src/naming.rs`：新增 `NamingConfig`、`NamingTier`、`render_name`（支持 `{状态码}/{状态}/{档位码}/{套餐}/{邮箱}/{邮箱前缀}` 与 9 档套餐映射）及单元测试。
    - `backend/src/health.rs`：新增 `RecoveryConfig`、`QuotaEstimateConfig`、`LifecyclePhase`（`Normal`/`Degraded`/`Recovering`）、`RecoveryState`、`SubscriptionCache` 与状态转移函数 `advance_recovery`（含观察期偶发容错与回归毕业逻辑）及单元测试；扩展 `HealthStore` 支持订阅缓存与阶段查询。
    - `backend/src/domain.rs`、`backend/src/host.rs`：扩展 `Config` 与校验；在 `host::accounts` 中解析 `quota.windows`（5h/7d）与 `usage.costs`（USD）；新增 `host::rename_account`（先查 `/api/admin/accounts/detail` 全量字段、仅改 `name` 后提交 `/api/admin/accounts/update`）、`host::set_account_enabled` 与 `host::personal_info`（调用 `/api/admin/accounts/personal-info`）。
    - `backend/src/manager.rs`、`backend/src/main.rs`：在任务完成钩子 `on_job_completed` 中驱动复活观察状态机、毕业自动启用调度与移回原/正常分组、状态变更自动改名，并拦截观察期内的过早自动移回；新增 `POST api/naming/apply`、`POST api/subscriptions/sync` 及后台空闲低频订阅同步（每次最多 3 个超过 12h 未检查的账户）。
  - 前端：
    - `frontend/src/types.ts`、`frontend/src/api.ts`：补全复活观察、改名、额度预估、订阅到期字段及 `applyNaming`/`syncSubscriptions` 接口。
    - `frontend/src/components/HealthCell.vue`：新增「复活观察中」状态标题与观察进度胶囊（已观察时长/目标时长、通过轮数/最少轮数、容错计数）。
    - `frontend/src/App.vue`、`frontend/src/style.css`：顶部概览扩为 6 卡自适应布局并新增「7天剩余额度预估」卡片（含观察中与快到期计数）；升级「订阅 / 额度 / 到期」列展示 5h/7d 进度条、续订标记与到期倒计时；工具栏新增「同步到期」按钮；收紧桌面表格列宽总计至 `1293px` 以消除 `1440px` 下右侧粘性操作列遮挡问题。
    - `frontend/src/components/Settings.vue`：在「降智处理」新增「复活观察期」与「三态自动改名（含三态实时预览与一键批量改名）」；在「题库与时间线」新增「额度预估与到期提醒」配置区。
- **验证**：
  - `pnpm --dir frontend build`（`vue-tsc --noEmit && vite build`）通过；`node scripts/api_smoke.mjs` 通过。
  - 浏览器模拟实测（1440×900 桌面端与 390×780 移动端）：验证了 6 卡顶部概览单行对齐、7 天剩余额度预估、5h/7d 进度条与快到期/已到期高亮、`复活观察中` 进度胶囊、「同步到期」提示、Phase 1 的 `.probes` 绿标与选中态高对比度修复、「降智处理」复活观察期与三态改名实时预览/批量改名全流程，零控制台报错；根据桌面 `1440px` 实测反馈收紧了列宽后重新构建通过。
- **未验证项 / 限制**：同 Phase 1，当前本机无 Rust 工具链，Rust 编译/单测与真实 CPR 宿主调用需在含 Rust 环境或 GitHub Actions 验证；收紧列宽后的最终桌面截图未再次重拍（已核算总宽 `1293px < 1392px`）。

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
