# CPR 哨兵（`cpr-sentinel`）任务清单

## 已完成

- [x] 从 `Victor-Tau/cpr-jzjc` `v3.7.2`（`ff08985`）克隆并建立独立仓库 `cpr-sentinel`（`v0.1.0`）
- [x] 切换插件标识为 `personal.cpr-sentinel` / `CPR 哨兵` / `bin/cpr-sentinel`，保持与原版共存并兼容导入原版 `modeltrace-health-config` 备份
- [x] 重新初始化干净的 Git 历史（`main` 分支）
- [x] 核实 CPR 3.70.0 宿主源码接口（`/api/admin/accounts/update`、`/api/admin/accounts/personal-info`、`quota.windows`、`usage.costs`、`host.usage.statistics.query`、`plugin_state_records` 备份与配额上限）

## 已完成 · Phase 1：题库探针 + 容错时间线 + 账户表升级

- [x] 解除 `gpt-6.3-astra` 硬编码：支持配置 `probeModel`（音频 / `top_p` / 题库默认模型）
- [x] 新增第 4 种检测方法「题库检测（`probe`）」：内置糖果推理题，支持自定义增删改查/排序（如 `tibo 探针`）、判定题/观察题、数字/包含/精确/正则匹配及单题模型与推理覆盖
- [x] 新增容错时间线与 30 轮色条存储（`plugin.json` 新增 `health` 命名空间，32 分片存各账户时间线 + 各探针最近 30 轮色条）：正常段容忍 1–2 次（可配）偶发概率错，后续正常自动忽略为 blip，不断「连续正常」
- [x] 升级账户主表检测结果单元格（`全部正常 · X/Y 套 · 状态时长 · 连续正常 · 探针 30 格色条`）与参数配置（题库管理 + 时间线容错设置）+ 检测报告逐题详情
- [x] 前端 TypeScript/Vite 构建、API 冒烟与浏览器桌面/窄屏实测（Rust 单测与打包待在含 Rust 工具链环境或 GitHub Actions 验证）

## 已完成 · Phase 2：复活观察期 + 三态自动改名 + 额度预估与到期

- [x] 复活观察期状态机：`正常 ↔ 降智隔离 → 复活观察中（持续检测满 N 小时如 24h 且达最少轮数，支持观察期偶发容错）→ 自动回归正常`
- [x] 三态自动改名（`正常 / 复活观察中 / 降智` 模板 + 套餐档位码映射，通过 `/api/admin/accounts/detail` 全量回读 + `/api/admin/accounts/update` 安全更新 `name`；支持手动一键批量改名 `POST api/naming/apply`）
- [x] 到期时间同步与快到期提醒（对接 CPR `/api/admin/accounts/personal-info` 的 `expiresAt` / `willRenew`，支持后台空闲低频增量同步 + 手动 `POST api/subscriptions/sync`）
- [x] 顶部全池 7 天剩余额度预估与账户行 5h/7d 进度展示（解析 CPR `quota.windows` 与 `usage.costs`，支持已用 > 3% 时按费用反推总额度）

## 已完成 · Phase 3：独立「生命周期」页 + 终身产出 + 旧数据迁移

- [x] 顶部新增第 5 个 Tab「生命周期」（全量账号含已删号永久归档、套餐演进 `Free→Plus→Pro`、全过程比例时间条、备注/批次/月费、手工补录套餐阶段、事件时间线）
- [x] 单账号终身总产出累计（`迁入前基线 + max(CPR 接口产出, observer 实时完成累加)`），删号自动归档永久留存
- [x] `scripts/export_from_sub2api.py` 零依赖导出脚本 + 插件内可视化迁移导入（`POST api/migration/preview` & `import`，按 `upstream_account_id` / `email` 自动匹配 CPR 账号，已删老号自动落归档）
- [x] 全量快照导出/导入（`GET api/snapshot/export` & `POST api/snapshot/import`，配合 CPR 官方 `.sql.gz` 备份实现双保险服务器迁移）

- [x] 顶部新增独立「付费账号与 7 天额度统计条」（`付费账号 / 正常 Plus / 正常 Pro / 降智 Plus / 降智 Pro / 不限最大额度 / 按限制最大额度 / 剩余可用（不限）/ 剩余可用（按限制）/ 观察中 / 快到期`，支持点击展开套餐与分组分布浮层及快捷筛选）
- [x] 默认内置精准两道探针题（`tibo探针` 默认启用，包含 `True` 即通过；`糖果推理` 内置停用可随时开启，数字匹配 `21` 即通过，默认只跑 1 题省额度）
- [x] 手动「移隔离 / 回正常 / 回原组」全链路联动：按钮始终可见（未配隔离组时点击直达配置），移组后同步更新 `HealthStore` 恢复阶段、记录生命周期事件并在启用时触发三态自动改名
- [x] 全量静态审计与 UI 细节打磨：修复 `lifecycle.rs` `&String` 编译错误与超长轨迹重复标脏、修复 `HealthCell` 30 格色条与复活观察胶囊右侧截断、修复未测号仅同步到期后误显「全部正常」、修复操作列 `档案` 换行与 `确认降智` 概览卡统计口径、修复移动端生命周期 KPI 卡片重叠

- [x] 本机安装与 CI 一致的 Rust `1.99.1`（`rustfmt` + `clippy`），通过 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`（重构 `host::execute` 消除 `too_many_arguments`）、54 项 Rust 单元测试 + 1 项宿主兼容测试，以及 `protocol_smoke.py` 180/181 项 RPC 回归（唯一 1 项仅因 macOS 无 Linux `/proc`）
- [x] 绑定远程仓库 `https://github.com/ZluxYao/cpr-sentinel.git` 并推送至 `main` 触发 GitHub Actions 双架构打包

- [x] `v0.1.1`：账户行「续订 / 不续」持久化切换开关 + 工具栏续订筛选；单账号「已用 / 预估 / 剩余额度」展示；点击降智/状态时长弹出「完整健康生命线」比例条与分段明细弹窗
- [x] `v0.1.2`：企业微信 Webhook 实时事件通知与定时汇总；修复 Pro/ProMax 单 7 天主窗口被误判为 5h（按 `windowSeconds` 与 `accountWide` 优先识别）；账户行 5h / 7d 配额条右侧直接展示重置倒计时/日期；新增「仅自动迁移正常分组内的账号」保护开关
- [x] `v0.1.3`：更新 7 天额度默认基准（plus 70 / pro100 550 / pro200 1100 / pro500 2800，自动迁移旧默认）与 `>= 3%` 实时反推；修复重置时间右侧截断；探针色条支持点击查看完整返回答案与报错详情（上游报错亦落黄色格不改状态）；排队/观察中保持顶部正常与降智数量稳定
- [x] `v0.1.4`：复活观察期改为纯按持续正常时长转正并移除短降智忽略时长；新增企微多条定时日报（默认 08:30 昨日全天使用量 + 19:30 今日当前使用量，接入 CPR `query_usage_statistics`）与 0ms 本地秒级预览；默认并行数提至 12（最高 16）并新增随机错峰延迟（默认 1500ms）；色条左新右旧与观察期满 3 次计入正常统计
- [x] `v0.1.5`：大幅优化手动「回正常 / 移隔离」与自动改名速度（改名走 120s 内存缓存避免锁内全量扫描、单号移组前置核验并发化、前端局部即时更新不阻塞全表重载）
- [x] `v0.1.6`：账户主表「状态 / 负载」列新增每号实时 **并发 / 会话 / RPM** 指标展示（并发与上限直接取自 CPR 宿主，会话与 RPM 由哨兵实时滑动窗口观测），操作列新增无锁一键「**刷令牌**」（对接 CPR `POST /api/admin/accounts/refresh`），探针 30 格色条升级为 **0ms 即时悬浮预览卡片**
- [x] `v0.1.7`：补齐 `POST api/accounts/refresh` 与 `POST api/accounts/limits` 宿主管理路由注册（附单测兜底）；根治「回正常 / 移隔离」等待检测队列锁 `runtime.queue` 导致的 10–120 秒阻塞并改为单行非阻塞加载态；新增批量与单账号统一「**改并发 / RPM**」弹窗（对接 CPR `POST /api/admin/accounts/batch-update`）
- [x] `v0.1.8`：缺失到期日期的付费账户自动刷新一次 OAuth 令牌并重试拉取订阅到期（后台巡检优先补齐 + 30 分钟短重试周期、手动「同步到期」6 路并发自动刷令牌、单号「刷令牌」联动即时回填订阅到期）；套餐徽章升级为 `Plus / Pro 100 / Pro 200 / Pro 500` 递进式档位配色与展示
- [x] `v0.1.9`：新增「付费 | 可升级 ≥ N 天 | 观察中 < N 天 | 快到期 ≤ M 天 | 设置天数」快捷筛选条；「分组 / 地区」列展示出口代理国旗地区与直连标识；新增每个账号的「账户设置」弹窗（改名、启停、出口代理/地区、并发/RPM、权重、分组、备注）及批量改代理支持
- [x] `v0.1.10`：将「地区」正式升级为「充值账单地区」（延续 `sub2api-z` 方案）：解析 CPR `personal-info` 的 `subscription.billingCurrency` 自动识别账单地区，新增无锁持久化接口 `POST api/health/region` 支持单号/批量手动覆盖与 8 常用地区快选（`美区/菲区/智利/埃及/土区/印度/巴西/尼日利亚` + 自定义），主表「分组 / 地区」区分手动/自动/未设并新增动态「全部地区」筛选下拉
- [x] `v0.1.11`：全面升级生命周期沉淀与「账号生命周期档案」：后台每 10 分钟自动沉淀且删号永不删除（仅分「正常使用中 / 已删除归档」）；新增每个充值周期自动建期、CPR 按账号窗口产额同步与回本倍数/盈亏分析；复刻并增强 `sub2api-z` 风格档案弹窗（6 格里程碑、套餐升级历程编辑、双轨日历视图、主线/原始分段切换、30 格智商色条、今日/7天/30天/全周期/自定义产额与 Token/成功率/错误拆解）

## 待办

- [ ] 推送 `v0.1.10`–`v0.1.11` 并在 CPR 宿主机更新后实测 `billingCurrency` 自动识别、充值周期产额回本同步与删号自动归档效果
