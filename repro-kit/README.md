# Repro-Kit（声明式复现剧本与沙盒造场 SDK）

本目录提供版本无关的测试编排抽象，让项目组任意成员只需配置本地隔离测试服，即可把 90（`S5A3`）或 95（`S5A9`）本地回环测试服接入统一自动化复现与回归闭环。

## 目录说明

- `sandbox_sdk/provider.py`：标准 `SandboxProvider` 协议（建号/发装/读服务端真值/清场）+ **强制本地回环校验器** + `MockSandboxProvider`。
- `sandbox_sdk/s5a9_harness.py`：**`Cec1c/ServerS5A9` 隔离回环 Headless Harness 与 `S5A9SandboxProvider`**（无第三方依赖、源码内零硬编码本机路径；M1-A 仅支持隔离的 `--storage-provider Sqlite`、动态分配 6 个回环端口、轮询 `ready.json`、`/api/admin/v1/*` + `/health` / `/api/packets` + `--gm-port` + 只读 SQLite 查询 + `stop.request` 优雅停服与零残留清理）。
- `specs/examples/`：6 个典型声明式 YAML 复现剧本模板：
  1. `dnf90_town_inventory_smoke.yaml`：90 城镇状态 + 背包结构化格子数据读取（零前台干扰，无截图依赖）；
  2. `dnf90_training_skill_telemetry.yaml`：90 修炼场后台放技能 + 高频采集怪物 HP / 命中段数；
  3. `dnf90_mail_stack_binding.yaml`：90 客户端背包白盒读数 + 服务端 DB 真值双源核对；
  4. `dnf90_fiendwar_bracelet_upgrade.yaml`：90 超时空升级制作图 RED → GREEN 端到端双源回归模板；
  5. `dnf95_town_inventory_smoke.yaml`：95 城镇静默进城与背包结构化读取冒烟模板（M1-B 对接）；
  6. `dnf95_recipe_upgrade_preserve.yaml`：95 设计图原地升级（`10304473` + `100390005` 保留强化/锻造/附魔）双源回归模板（M1-B 对接）。
