> [!IMPORTANT]
> **说明：**
>
> **CPR 哨兵（`cpr-sentinel`）** 基于 [Victor-Tau/cpr-jzjc](https://github.com/Victor-Tau/cpr-jzjc) `v3.7.2`（MIT）独立二次开发，插件 ID 为 `personal.cpr-sentinel`，可与原版插件在 CPR 中并存，并兼容导入原版配置备份 JSON。
>
> 当前版本：**`v0.1.14`** · 适配 **Codex Proxy RS（CPR）`3.70.0` 正式版 / `3.70.0-rc.4`**（RPC v9，`middleware v7`）。

# CPR 哨兵（cpr-sentinel）

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![CPR 3.70.0](https://img.shields.io/badge/CPR-3.70.0--rc.4_to_3.70.0-2563eb.svg)](https://github.com/zyycn/codex-proxy-rs/releases/tag/v3.70.0)
[![Release v0.1.14](https://img.shields.io/badge/Release-v0.1.14-10b981.svg)](https://github.com/ZluxYao/cpr-sentinel/releases/latest)

面向 **Codex Proxy RS（CPR）** 的全链路账号智商检测、复活观察、7 天额度预估、充值账单地区管理、企业微信日报与**永久沉淀生命周期回本分析**插件。

## 核心功能

| 模块 | 说明 |
| --- | --- |
| **四合一智商检测** | 支持 **题库检测（内置 `tibo 探针` 默认启用、`糖果推理` 备选 + 自定义题库）**、[lm-detector](https://github.com/Ikaleio/lm-detector) 数字指纹检测、音频检测与主动 `top_p` 检测；可单选/组合排序，默认高并发（12 路，最高 16 路）+ 随机错峰延迟 |
| **容错时间线 & 30 格色条** | 正常段容忍 1–2 次偶发概率错不断「连续正常」；主表 30 格左新右旧色条支持 **0ms 即时悬浮详情卡片**，点击展开完整健康生命线与每轮返回原文/报错详情 |
| **复活观察期 & 自动防误迁** | 降智号复测正常后进入「复活观察中」，持续正常满设定小时数（默认 24h）自动回归正常分组；支持「仅自动迁移正常分组内的账号」保护开关与满 3 次正常计入顶部健康容量统计 |
| **三态自动改名** | 按 `正常 / 复活观察中 / 降智` 模板与套餐档位码自动安全更新账户名，支持手动一键批量改名 |
| **7 天额度预估 & 套餐档位** | 顶部实时统计付费池 `Plus / Pro 100 / Pro 200 / Pro 500` 正常/降智分布与 7 天最大/剩余可用额度（≥ 3% 自动按费用反推，支持自定义默认基准）；账户行展示 5h / 7d 配额条、重置时间、已用/预估/剩余额度与「续订 / 不续」持久化开关 |
| **到期同步 & 自动刷令牌** | 对接 CPR `personal-info` 后台自动同步订阅到期日；缺失到期日的付费号自动刷新一次 OAuth 令牌重试补齐；操作列支持无锁一键「刷令牌」 |
| **充值账单地区 & 代理 IP 地区** | 主表同屏区分展示**充值账单地区**（自动解析 `billingCurrency` 20 种币种 + 可自定义编辑的常用标签，默认含 `美区 / 菲区 / 智利 / 埃及 / 土区 / 印度 / 巴西 / 尼日利亚 / 加拿大 / 黑充`）与**代理 IP 地区**（国旗地区 / 直连 / 停用提示），支持动态「全部地区」与快捷升级/到期筛选条 |
| **正常并发 & 今日使用 / 缓存率** | 顶部实时展示正常分组总可用并发（点击查看按套餐与**按每个模型**的可用并发/冷却数）、**今日使用额度**与**今日缓存命中率**（悬停查完整 Token 构成，点击刷新） |
| **实时负载 & 账户统一设置** | 主表「状态 / 负载」列实时展示每号 **并发 / 会话 / RPM**；支持单号「账户设置」弹窗（改名、启停、充值地区、出口代理、并发/RPM、权重、分组、备注）及一键批量改并发/RPM/代理/地区 |
| **永久沉淀生命周期 & 周期回本** | 独立「生命周期」页**永不删除历史档案**（只分「正常使用中」与「已删除归档」，后台每 10 分钟自动沉淀）；自动按订阅周期建期并对接 CPR `query_usage_statistics` 拉取每期产额，支持 `CNY / USD` 成本核算回本倍数与净盈亏；全新「账号生命周期档案」含 6 格里程碑、套餐升级历程编辑、双轨日历视图、主线/原始分段切换、`今日/7天/30天/全周期/自定义` 产额与 Token/成功率/错误拆解 |
| **企业微信通知 & 定时日报** | 支持降智/观察/恢复实时 Webhook 推送与多条定时汇总日报（默认 08:30 昨日全天使用量 + 19:30 今日当前使用量，接入 CPR 用量统计），设置页 0ms 即时预览 |
| **旧数据迁移 & 全量快照** | 附带零依赖导出脚本 [export_from_sub2api.py](scripts/export_from_sub2api.py) 导入旧版 `sub2api` / `account-monitor` 历史产出与归档；支持一键导出/恢复全量 JSON 快照（含配置、题库、色条与全部生命周期沉淀档案） |

## 界面预览

以下截图均使用**模拟数据**，展示核心面板交互与视觉效果：

![账户检测主面板：7天额度统计、正常分组各模型可用并发、账单地区与代理IP地区、实时负载与30格色条](docs/screenshots/accounts.png)

![账号生命周期档案：每充值周期产额与回本分析、套餐升级历程与双轨日历视图](docs/screenshots/lifecycle.png)

## 安装与升级

### 环境要求

| 项目 | 要求 |
| --- | --- |
| CPR 宿主 | **Codex Proxy RS `3.70.0` 正式版或 `3.70.0-rc.4`**（RPC v9，`middleware v7`） |
| 宿主平台 | **Linux `x86_64`**（glibc 2.36+） |
| 运行模式 | `trustedProcess`（单二进制内嵌前端与 lm-detector Rust 内核，无需 Python） |

### 首次安装

1. 前往 [Releases](https://github.com/ZluxYao/cpr-sentinel/releases/latest) 下载 `cpr-sentinel-v0.1.14-x86_64-unknown-linux-gnu.tar.gz`（及可选 `.sha256` 校验文件）。
2. 在 CPR 管理页面打开 **插件管理 → 安装插件 → 上传包**，上传压缩包并启用。
3. 打开 **CPR 哨兵 → 参数配置**（支持一键导入下方推荐配置模板，或手动逐项配置）：
   - 在「检测请求」选择计量 Key，确认并发数与随机错峰延迟；
   - 在「降智检测」核对默认启用的 `tibo 探针`（或按需开启糖果推理 / 指纹 / 音频 / `top_p`）；
   - 在「降智处理」配置正常分组、降智隔离分组、复活观察时长与三态自动改名；
   - 按需在「企微通知」配置 Webhook 与定时日报计划，点击 **保存全部参数**。
4. 回到 **账户检测** 即可执行单号/批量检测、查看实时负载与 7 天额度，并在 **生命周期** 页追踪每期回本与历史沉淀。

### 快速导入推荐配置（`config.example.json`）

仓库根目录提供了已脱敏的实战推荐配置模板 **[config.example.json](config.example.json)**，内置了可直接复用的完整策略（`tibo 探针` + 指纹复核、10 路并发 + 1500ms 错峰、8 小时复活观察、三态自动改名 `{状态码}-{档位码}-{套餐}-{邮箱}`、7 天额度基准、含「加拿大 / 黑充」在内的 10 个账单地区常用标签、正常 35 分钟 / 降智 2 分钟定时模板、企微 09:00 早报 / 20:30 晚报模板）。

**导入步骤：**
1. 下载 [config.example.json](config.example.json)，打开 **CPR 哨兵 → 参数配置 → 底部「导入配置」** 载入文件。
2. **模板已移除隐私 ID 并关闭依赖环境 ID 的开关**，载入表单后请按你的 CPR 实际环境**手动补选以下项目**，再点击 **保存全部参数**：

| 配置位置 | 必须手动选择 / 开启的项目 | 说明 |
| --- | --- | --- |
| **检测请求** | 选择 **计量 Key**（`keyId`） | 选定你的 CPR 计量 API Key |
| **被动检测** | 按需开启总开关（`passive.enabled`） | 4 条模型被动规则已预置，选完计量 Key 后按需打开 |
| **降智处理** | 选择 **正常分组**（`normalGroupId`） | 选择你的**正常服务分组**，用于「回正常」与复活观察满 8 小时自动转正回归 |
| **降智处理** | 选择 **降智隔离分组**（`targetGroupId`）并开启 **自动移入目标分组** | 选择你的**降智隔离分组**（模板已先关闭自动移组以确保脱敏导入通过校验） |
| **定时检测 → `正常`** | 筛选条件选择你的**正常分组**，再开启计划 | 每 35 分钟巡检正常池（**务必先选分组再开启**，避免全量误扫） |
| **定时检测 → `降智`** | 筛选条件选择你的**降智隔离分组**，再开启计划 | 每 2 分钟复测降智隔离池（**务必先选分组再开启**，避免高频误扫正常号） |
| **企微通知**（可选） | 填入自己的群机器人 **Webhook URL** 并开启总开关 | 模板已关闭企微通知并清空 Webhook；开启后即可直接复用 09:00 昨日总结 / 20:30 今日播报 |

> 本地私用备份 `config.json` 与 `*cpr-sentinel-config*.json` 均已加入 `.gitignore`，不会被提交到 Git 仓库。

### 平滑升级

在 CPR **插件管理** 中对现有 `CPR 哨兵` 实例直接上传新版 `.tar.gz` 安装包覆盖更新并重新启用，所有配置、题库、健康时间线、账单地区与生命周期沉淀档案（含已删除归档账号）均自动保留。

## 近期版本记录

| 版本 | 主要更新 |
| --- | --- |
| **[v0.1.14](docs/releases/v0.1.14.md)** | 顶部统计条新增「今日使用」额度与「缓存率」胶囊（无锁对接 CPR 用量统计，悬停看 Token 构成、点击刷新与 60 秒自动更新）；批量「改并发」支持按付费等级（`Pro 500 / Pro 200 / Pro 100 / Plus`）一键分别设定并发上限 |
| **[v0.1.13](docs/releases/v0.1.13.md)** | 充值账单地区常用标签支持行内自定义增删与恢复默认并持久化配置（默认新增「黑充」）；账户主表并发升级为最多 8 格小格子可视化指示器 |
| **[v0.1.12](docs/releases/v0.1.12.md)** | 顶部「正常并发」胶囊与按套餐/按每个模型可用并发浮层（结合 CPR 模型目录、黑白名单与单模型冷却）、主表同时展示充值账单地区与代理 IP 地区、新增「加拿大」快选预设与模拟数据 README 截图 |
| **[v0.1.11](docs/releases/v0.1.11.md)** | 生命周期永久沉淀（仅分「正常使用中 / 已删除归档」+ 后台每 10 分钟自动归档）、每充值周期产额与回本倍数分析、全新 `sub2api-z` 风格「账号生命周期档案」（6 格里程碑、双轨日历、主线/原始分段、多区间产额与 Token/成功率/错误拆解） |
| **[v0.1.10](docs/releases/v0.1.10.md)** | 「地区」对齐为充值账单地区：解析 CPR `billingCurrency` 自动识别 20 种币种、新增 `POST api/health/region` 持久化 8 常用地区快选与自定义输入、动态「全部地区」筛选 |
| **[v0.1.9](docs/releases/v0.1.9.md)** | 快捷升级/到期筛选条（`付费 \| 可升级 ≥ N 天 \| 观察中 < N 天 \| 快到期 ≤ M 天`）、单号「账户设置」弹窗与批量改代理 |
| **[v0.1.8](docs/releases/v0.1.8.md)** | 缺到期日付费号自动刷新 OAuth 令牌补齐（6 路并发同步）、`Plus / Pro 100 / Pro 200 / Pro 500` 递进配色徽章 |
| **[v0.1.7](docs/releases/v0.1.7.md)** | 补齐刷令牌/限流路由注册与单测兜底、根治「回正常」队列锁阻塞、统一批量/单号「改并发 / RPM」 |
| **[v0.1.6](docs/releases/v0.1.6.md)** | 主表实时 **并发 / 会话 / RPM** 负载指标、无锁一键「刷令牌」、30 格色条 0ms 即时悬浮卡片 |
| **[v0.1.5](docs/releases/v0.1.5.md)** | 优化手动移组与自动改名响应速度，前端原地局部更新不阻塞整表 |
| **[v0.1.4](docs/releases/v0.1.4.md)** | 纯按持续正常时长复活转正、企微多条定时日报（昨日/今日用量）与 0ms 本地预览、12 路高并发 + 随机错峰、左新右旧色条 |
| **[v0.1.3](docs/releases/v0.1.3.md)** | 更新 7 天额度基准与 `≥ 3%` 实时反推、色条点击查完整原文与报错详情、排队状态稳定顶部统计 |
| **[v0.1.2](docs/releases/v0.1.2.md)** | 企业微信实时/定时通知、Pro 单 7 天窗口识别修复、配额重置倒计时、正常分组防误迁开关 |
| **[v0.1.1](docs/releases/v0.1.1.md)** | 续订开关持久化与筛选、单号已用/预估/剩余额度、完整健康生命线弹窗 |
| **v0.1.0** | 独立二开首版：题库探针、容错时间线、复活观察期、三态改名、额度预估、生命周期页与旧数据迁移 |

## 本地开发与校验

```bash
# 前端构建与 API 冒烟
pnpm --dir frontend build
node scripts/api_smoke.mjs

# Rust 格式、静态检查与全量测试（Rust 1.99.1）
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --manifest-path backend/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path backend/Cargo.toml --locked
```

更多项目文档：
- [任务清单（TASKS.md）](TASKS.md)
- [开发日志（DEVELOPMENT_LOG.md）](DEVELOPMENT_LOG.md)
- [使用指南（docs/usage.md）](docs/usage.md)
- [开发与构建（docs/development.md）](docs/development.md)

## 开源许可与致谢

本项目采用 [MIT License](LICENSE)。基于 [Victor-Tau/cpr-jzjc](https://github.com/Victor-Tau/cpr-jzjc)（MIT）二开，感谢 [lm-detector](https://github.com/Ikaleio/lm-detector)、[ModelTrace](https://github.com/xqy2006/ModelTrace) 与 [Codex Proxy RS](https://github.com/zyycn/codex-proxy-rs)。第三方许可声明见 [NOTICE](legal/NOTICE.md) 与 [THIRD_PARTY.txt](legal/THIRD_PARTY.txt)。
