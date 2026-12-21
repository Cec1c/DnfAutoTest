---
name: dnf-autotest
description: 使用 DnfAutoTest (dat) 在 Windows 上以零桌面干扰方式执行 DNF 90 (S5A3) / 95 (S5A9 M1-A Headless-Ready) 本地自动化测试、Mock 鉴权验证、MCP 工具调用与 RED→GREEN 双源复现。
---

# DnfAutoTest (`dat`) Agent 操作指南

本指南面向 AI Agent（Antigravity / Claude Code / Codex / Cursor），目标是在**不抢占用户鼠标、不抢焦点、零生产触碰**的前提下，用最短命令完成体检、验证、实机复现与标准化取证。

## 1. 先核对安全红线与可验收范围

- **仅限本地回环**：只允许 `localhost`、`127.0.0.1`、`127.0.0.2`（90 本地游戏频道回环规避地址）与 `::1`。禁止连接任何公网或线上服务器。
- **Option 1 / B+ 边界**：不修改原版客户端 EXE，不使用远程注入 API，不使用系统 DLL 劫持；实机运行时强制屏外停放、进程内键鼠/焦点/D3D9 窗口化虚拟化与 WASAPI 静音。
- **零泄露回报**：不得在报告或日志中输出 `session.open`/`session.resume` 原始令牌、个人绝对路径、私服地址、账号密码或端点文件正文。
- **诚实分级**：Mock 读数仅证明协议与隔离逻辑，不能冒充实机表现；`stale` 只能引用 `last_known_value`；`SKIP` 与仅编译不得写成全量通过。

## 2. 30 秒开箱起步（统一 `dat` CLI）

从仓库根目录执行（PowerShell，每步核对退出码）：

```powershell
.\scripts\setup.bat
if ($LASTEXITCODE) { throw "环境初始化失败" }

.\dat.cmd doctor --json
if ($LASTEXITCODE) { throw "环境或回环安全策略体检失败" }

.\dat.cmd versions --json
if ($LASTEXITCODE) { throw "版本矩阵查询失败" }

.\dat.cmd verify
if ($LASTEXITCODE) { throw "卫生守卫或离线单测失败" }
```

- `dat doctor --json`：结构化返回 Python、Framework、Profile（`s5a3` ready / `s5a9` headless-ready）、`s5a9_harness`、回环策略、`release-guard` 与 Rust 工具链状态。
- `dat verify --with-rust`：在已安装 Rust 时追加运行 Rust 工作区测试与 `sigscan`/`release-guard` 断言。
- `dat run --mock`：一键执行零客户端的命名管道鉴权、断线恢复与多实例隔离冒烟（`scripts/mock_smoke.bat`）。
- `dat repro <spec.yaml> --sandbox-config <PATH> [--check | --provider mod:Cls --output DIR]`：静态校验或运行隔离本地多实例 YAML 复现剧本，输出 `report.md`、`result.json` 与 D3D9 截帧产物。
- `dat mcp`：自动附带 `--skill-dir skills/dnf-autotest` 启动 `game-automation-mcp`（stdio）。

## 3. 独立非游戏宿主验证（M0-B1）

在已安装 MSVC x64/x86 工具链时，验证双架构显式测试宿主与离线发布守卫：

```powershell
foreach ($arch in "x86_64", "i686") {
    pwsh -NoProfile -File scripts/host_smoke.ps1 -Target "$arch-pc-windows-msvc" -Rounds 5
    if ($LASTEXITCODE) { throw "独立宿主联测失败 ($arch)" }
}
cargo test --locked --manifest-path driver/Cargo.toml -p sigscan
if ($LASTEXITCODE) { throw "sigscan / release-guard 离线测试失败" }
```

含 `.autotes` 标记的测试制品禁止进入玩家发布目录；正式发布前使用 [`release-guard`](../../driver/docs/接口参考/独立测试宿主.md#发布前核对) 离线核对独立清单。

## 4. 隔离目录 90 真机静默复现（M0-B2 · `s5a3`）

仅在独立隔离测试目录操作，严禁改动正式客户端目录。目录内放置原版未改动的 90 客户端、同架构编译的第一方显式测试宿主（`driver/crates/host-sdk/examples/plugin_proxy_host.c`）及 `dnf_autotest_driver.dll`（由 `driver-s5a3` 32 位目标构建）。

```powershell
# 构建 32 位 S5A3 白盒驱动与受控启动器
cargo build --locked --release --target i686-pc-windows-msvc --manifest-path driver/Cargo.toml -p driver-s5a3 -p test-launcher
if ($LASTEXITCODE) { throw "x86 驱动构建失败" }

# 先用 --dry-run 核对回环启动计划（不含令牌明文）
.\dat.cmd run --dry-run --host 127.0.0.1 --client-exe <DNF_CLIENT_DIR>/DNF.exe --profile profiles/dnf90/s5a3-base.example.toml
```

运行时关键核查项：
- **令牌传递**：父进程经私有非终端 stdin 写入 64 位十六进制 `SessionToken`（后跟 `\n`）；启动器就绪后输出脱敏 JSON（不含令牌）；
- **本地 90 测试服回环规则**：引导频道服监听 `127.0.0.1:7001`，游戏频道监听与对外广播地址使用 `127.0.0.2`（原生 90 客户端 `AutoSelectChannel` 会跳过 `127.0.0.1`）；
- **静默零干扰主证**：经 `state` 核对 `/details/runtime`（`offsetSource="profile"`、`matchedSignatures=9`、`whiteboxSignatures=8`、`whiteboxReady=true`，以及可选的 25 项玩法/D3D9 探针 `gameplaySignatures`）、`/details/client_window/foreground=false`、`onScreen=false`、`visibleOnScreenCount=0` 与 `/details/audio` 静音；
- **业务白盒读写**：进城后调用 `s5a3.inventory_slots` 读实槽、`s5a3.craft_recipe_slot` 校验槽位物品后调用原生 `op25` 发包；若玩法探针命中，还可通过 `s5a3.character_state`/`skill_state`/`quest_state`/`change_channel`/`send_packet`/`use_skill` 与隔离测试服数据库真值交叉比对；
- **离屏截帧边界**：`s5a3.capture_frame` 优先在渲染线程过滤主窗口抓取 `d3d9_backbuffer` 并校验 `nonBlackRatio`/`blankFrame`（支持跨分辨率 D3D9 `Reset` 多虚表恢复）；`print_window_fallback` 仅用于诊断，不计入 `dat repro` 通过证据；
- **收尾清场**：关闭启动器 stdin（EOF）即触发管道关闭与 `WM_CLOSE` 优雅退出；完成后核查测试客户端 PID、命名管道与临时测试服进程/容器均为 **0 残留**。

> **S5A9（DNF 95）说明**：当前处于 **`headless-ready`（M1-A）** 状态（见 `profiles/dnf95/README.md`）。20/20 `.text` 唯一 AOB 基线、`framework` `s5a9` 版本工厂（`6.3.7.24-x86`）、`test-launcher --driver s5a9`（支持原生 `127.0.0.1` 参数）及 `repro-kit/sandbox_sdk/s5a9_harness.py`（`ServerS5A9` 隔离 SQLite 回环生命周期 + `ready.json` + `/api/admin/v1/*` + `--packet-http-port` + `stop.request`）已就绪；M1-B 实机静默驱动 `driver-s5a9` 正在推进中。

## 5. 已有授权的本地 Runtime（CLI / MCP）

仅在存在独立常驻 Runtime 与受保护端点描述文件时使用（`sandbox.local.toml` 仅用于沙盒策略校验，不是 Runtime 描述文件）：

```powershell
$cli = ".\.venv\Scripts\game-automation.exe"
& $cli observe --schema
$discovery = & $cli list_targets | ConvertFrom-Json
if ($LASTEXITCODE -or !$discovery.ok -or @($discovery.data.targets).Count -ne 1) { throw "需要唯一可用的目标" }
$target = $discovery.data.targets[0].target
$caps = @{ target = $target } | ConvertTo-Json -Depth 6 -Compress | & $cli get_capabilities --request - | ConvertFrom-Json
if ($LASTEXITCODE -or !$caps.ok) { throw "能力查询失败" }
```

| 类别 | 工具（CLI 短名；MCP 前加 `game_automation_`） |
| --- | --- |
| 目标与观测 | `list_targets`、`get_capabilities`、`observe` |
| 任务提交 | `start_behavior`、`start_test`、`start_goal` |
| 状态与控制 | `lookup_submission`、`get_run`、`cancel_run` |
| 诊断与产物 | `get_operation_trace`、`query_logs`、`read_log_context`、`read_artifact` |

## 6. 标准化 RED → GREEN 交付证据格式

每轮缺陷复现与修复验收报告应包含以下 5 项：
1. **环境与范围**：目标版本（`s5a3`/`s5a9`）、服务端新旧 Commit SHA、是否纯回环、区分模拟/实机/未覆盖项；
2. **静默指标**：5ms 采样下 `foreground=false`、`onScreen=false`、抢焦点=0、鼠标剪裁=0、音频静音；
3. **RED 证据（修复前）**：客户端白盒读数变化 + 服务端协议日志/DB 真值确认缺陷稳定复现；
4. **GREEN 证据（修复后）**：同一剧本下客户端白盒与服务端 DB 双源通过（含打造/附魔/材料/金币核对）；
5. **清场与卫生证明**：残留进程/管道/容器均为 `0`，改动仓已过 `python scripts/check_public_hygiene.py`。
