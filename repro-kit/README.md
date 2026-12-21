# Repro-Kit（声明式复现剧本与沙盒造场 SDK）

本目录提供版本无关的测试编排抽象，让项目组任意成员只需配置本地隔离测试服，即可把 90（`S5A3`）或 95（`S5A9`）本地回环测试服接入统一自动化复现与回归闭环。

## 目录说明

- `runner/`：隔离本地多实例 YAML 复现编排器（`dat repro`），负责静态校验、静默安全核查、真实 UDP 端口归属校验、D3D9 截帧与 0 残留退出收口。
- `sandbox_sdk/provider.py`：标准 `SandboxProvider` 协议（建号/发装/读服务端真值/清场）+ **强制本地回环校验器** + `MockSandboxProvider`。
- `sandbox_sdk/s5a9_harness.py`：**`Cec1c/ServerS5A9` 隔离回环 Headless Harness 与 `S5A9SandboxProvider`**（无第三方依赖、源码内零硬编码本机路径；M1-A 仅支持隔离的 `--storage-provider Sqlite`、动态分配 6 个回环端口、轮询 `ready.json`、`/api/admin/v1/*` + `/health` / `/api/packets` + `--gm-port` + 只读 SQLite 查询 + `stop.request` 优雅停服与零残留清理）。
- `specs/examples/`：6 个典型声明式 YAML 复现剧本模板：
  1. `dnf90_town_inventory_smoke.yaml`：90 城镇状态 + 背包结构化格子数据读取（零前台干扰，无截图依赖）；
  2. `dnf90_training_skill_telemetry.yaml`：90 修炼场后台放技能 + 高频采集怪物 HP / 命中段数；
  3. `dnf90_mail_stack_binding.yaml`：90 客户端背包白盒读数 + 服务端 DB 真值双源核对；
  4. `dnf90_fiendwar_bracelet_upgrade.yaml`：90 超时空升级制作图 RED → GREEN 端到端双源回归模板；
  5. `dnf95_town_inventory_smoke.yaml`：95 城镇静默进城与背包结构化读取冒烟模板（M1-B 对接）；
  6. `dnf95_recipe_upgrade_preserve.yaml`：95 设计图原地升级（`10304473` + `100390005` 保留强化/锻造/附魔）双源回归模板（M1-B 对接）。

## 本地多实例运行

安装 framework 的 test 依赖后，在仓库根目录使用以下命令。配置、脚本、测试客户端和输出目录放在仓外。

~~~text
dat repro run.yaml --sandbox-config sandbox.local.toml --check
dat repro run.yaml --sandbox-config sandbox.local.toml --provider local_fixture:Local --output evidence
~~~

使用 Python 3.11 或以上版本。将可信适配器所在目录加入 PYTHONPATH。仅从命令行加载适配器，构造器接收配置字典。在 SandboxProvider 四个接口外提供 `launch_args(target)` 返回本地测试启动参数。可选 `--server` 和 `--pvf` 覆盖配置中的同名路径。脚本使用 `bind_slots` 时，适配器还需提供 `slot_move(target, pair)` 返回命令 28 的十六进制参数或已绑定时的 None。

配置应指定 `launcher`、`profile`、`clients.<target>.exe`、SDK 的 safety 及 quiet 设置。目标目录、账号、管道和令牌分别隔离。仅支持 Windows 显式测试宿主。运行时检查真实 UDP 端口归属。关闭 stdin 后核对进程与管道。报告只写步骤结论、白盒字段、相对截图路径和摘要。

当前可执行剧本使用 `spec_version: "1.0"`、`game_version: dnf90`、targets 数组、fixture.accounts、fixture.characters、quiet_policy、evidence_policy.min_non_black_ratio、steps 和 assertions。三个静默开关须显式启用。每步有 id、target、action 和 params。parallel 子项各自声明目标，单个批次内不可重复。支持 `act`（`select_character` 与 `confirm_notice`）、`extension`、`wait_state`、`server` 和 `bind_slots`。检查用 expect 表达嵌套子集、数值比较或集合包含。只重试观察，写操作只投递一次。原 examples 中的概念模板需先映射到这些受支持的步骤。

`--check` 核对静态配置和步骤结构。实测依次检查静音与屏外窗口、独立客户端观测、服务端证据及清退结果。仅 D3D9 非空白帧计入验收。出现缺失字段、超时、设备异常或退出残留时检查 `result.json` 和 `report.md`。
