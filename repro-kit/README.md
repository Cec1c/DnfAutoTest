# Repro-Kit（声明式复现剧本与沙盒造场 SDK）

本目录提供版本无关的测试编排抽象，让项目组任意成员只需实现约 100 行本地私有 `SandboxProvider` 适配器，即可把自己的 90 或 95 本地测试服接入统一自动化复现与回归闭环。

## 目录说明

- `sandbox_sdk/provider.py`：标准 `SandboxProvider` 协议（建号/发装/传送/刷木桩/读服务端 DB 真值）+ **强制本地回环校验器** + `MockSandboxProvider`。
- `specs/examples/`：4 个典型声明式 YAML 复现剧本模板：
  1. `dnf90_town_inventory_smoke.yaml`：城镇状态 + 背包结构化格子数据读取（零前台干扰，无截图依赖）；
  2. `dnf90_training_skill_telemetry.yaml`：修炼场后台放技能 + 高频采集怪物 HP / 命中段数（截图设为可选备用）；
  3. `dnf90_mail_stack_binding.yaml`：客户端背包白盒读数 + 服务端 DB 真值双源核对（经济/绑定类回归模板）；
  4. `dnf90_fiendwar_bracelet_upgrade.yaml`：超时空升级制作图 RED → GREEN 端到端双源回归模板（客户端 `s5a3.inventory_slots` + 原生 `op25` 合成 + 服务端 DB 落库交叉验收）。
