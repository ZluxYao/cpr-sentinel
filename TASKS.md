# CPR 哨兵（`cpr-sentinel`）任务清单

## 已完成

- [x] 从 `Victor-Tau/cpr-jzjc` `v3.7.2`（`ff08985`）克隆并建立独立仓库 `cpr-sentinel`（`v0.1.0`）
- [x] 切换插件标识为 `personal.cpr-sentinel` / `CPR 哨兵` / `bin/cpr-sentinel`，保持与原版共存并兼容导入原版 `modeltrace-health-config` 备份
- [x] 重新初始化干净的 Git 历史（`main` 分支）

## 待定与规划方向

- [ ] 绑定新的远程 Git 仓库地址（待用户提供仓库 URL）
- [ ] 确定首轮二开功能优先级（候选：雪崩熔断保护、告警通知推送、解除模型硬编码、降智号自动复活闭环、策略档位、自定义探针、配置自检与瘦身）
