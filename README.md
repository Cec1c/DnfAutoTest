<div align="center">

# DnfAutoTest (`dat`)

[![语言：Rust](https://img.shields.io/static/v1?label=%E8%AF%AD%E8%A8%80&message=Rust&color=DEA584&style=flat-square&logo=rust&logoColor=white)](driver/Cargo.toml)
[![语言：Python 3.11+](https://img.shields.io/static/v1?label=%E8%AF%AD%E8%A8%80&message=Python%203.11%2B&color=3776AB&style=flat-square&logo=python&logoColor=white)](framework/pyproject.toml)
[![平台：Windows x86/x64](https://img.shields.io/static/v1?label=%E5%B9%B3%E5%8F%B0&message=Windows%20x86%2Fx64&color=0078D4&style=flat-square)](#30-秒快速上手)
[![接入：CLI + MCP](https://img.shields.io/static/v1?label=%E6%8E%A5%E5%85%A5&message=CLI%20%2B%20MCP&color=16A34A&style=flat-square)](#30-秒快速上手)
[![许可证：AGPL-3.0-only](https://img.shields.io/static/v1?label=%E8%AE%B8%E5%8F%AF%E8%AF%81&message=AGPL-3.0-only&color=2563EB&style=flat-square)](LICENSE)

面向 AI Agent（Antigravity / Claude Code / Codex / Cursor）开箱即用的 DNF 本地静默自动化测试框架，统一提供 `dat` CLI、MCP 工具与白盒驱动，优先支持 **S5A3（DNF 90）** 与 **S5A9（DNF 95）**。

[30 秒快速上手](#30-秒快速上手) ｜ [版本兼容矩阵](#版本兼容矩阵) ｜ [Agent 操作指南](skills/dnf-autotest/SKILL.md) ｜ [架构说明](docs/ARCHITECTURE.md) ｜ [上游溯源](UPSTREAM.md)

</div>

> [!NOTE]
> 本仓库仅用于拥有合法授权的**本地开发与隔离回环测试服**，内置回环地址校验与单用户命名管道隔离策略。仓库不分发任何游戏客户端二进制、闭源宿主 DLL、PVF/NPK 资源或私有服务器配置。

## 上游致谢与工程演进

`DnfAutoTest`（简称 `dat`）直接整合自以下两个优秀的开源项目（均遵循 `AGPL-3.0-only` 许可证，完整保留原始 LICENSE 与声明，详见 [`UPSTREAM.md`](UPSTREAM.md) 与 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)）：

- [`DogDogWoW/game-client-driver`](https://github.com/DogDogWoW/game-client-driver) — 整合于 `driver/`，提供位宽无关的驱动 ABI、安全会话运行时与游戏适配器基座；
- [`DogDogWoW/game-automation-framework`](https://github.com/DogDogWoW/game-automation-framework) — 整合于 `framework/`，提供防幻觉编排引擎、幂等动作调度、Observed 证据分级及 CLI/MCP 接入层。

在此基础上，`DnfAutoTest` 针对 DNF 90 / 95 团队内部自动化复现与 AI Agent 联调，完成了五项关键工程演进：

1. **Option 1 显式测试插件宿主（零远程注入）**：完全不使用 `CreateRemoteThread`、`WriteProcessMemory`、`VirtualAllocEx`、`QueueUserAPC`、`CREATE_SUSPENDED` 或系统 DLL 劫持；不修改原版客户端 EXE，仅通过隔离测试目录内的第一方显式测试宿主与受控 `test-launcher` 配合最小句柄白名单启动。
2. **Option B+ 全虚拟化静默运行（零抢鼠标、零抢焦点）**：在客户端首帧之前完成屏外停放与 WASAPI 静音，并在进程内拦截光标移动/限域/捕获/焦点激活/弹窗/SPI 参数与 D3D9 强制窗口化，做到本地跑实机回归时完全不干扰前台桌面操作。
3. **Owner-Only DACL 命名管道 + 256-bit 会话令牌**：每轮测试由父进程生成一次性随机 256-bit 令牌经非终端 stdin 匿名管道传入，服务端创建仅限当前用户访问的随机命名管道并拒绝远程与越权会话，关闭 stdin（EOF）即优雅退出并清理端点。
4. **AOB 特征码扫描与多版本适配**：内置离线/运行时 `sigscan` 仅扫描原始核心代码节，不再锁死 `SizeOfImage` 以兼容客户端热补丁扩节；已为 **S5A3（DNF 90）** 落地 9 项核心 UI 签名 + 8 项白盒背包/原生发包签名 + 25 项可选玩法/D3D9 截帧探针（`s5a3.inventory_slots`、`s5a3.craft_recipe_slot`、`s5a3.character_state`/`skill_state`/`quest_state`、`s5a3.change_channel`/`send_packet`/`use_skill` 与主窗口 D3D9 后缓冲 `s5a3.capture_frame`），并为 **S5A9（DNF 95）** 完成 M1-A Headless 适配（20/20 `.text` 唯一 AOB 基线、Framework `s5a9` 适配器、`test-launcher --driver s5a9` 与 `ServerS5A9` 隔离回环 Harness）。
5. **Agent-First 统一入口（`dat` CLI + MCP + Skill + `AGENTS.md`）**：AI Agent 拉取仓库后通过 `dat doctor --json`、`dat versions --json`、`dat verify`、`dat mcp` 即可完成体检、验证与接入，配合声明式复现剧本输出客户端白盒 + 服务端 DB 双源 RED → GREEN 证据。

## 30 秒快速上手

环境前提：Windows 10/11、Python 3.11+（`setup.bat` 优先通过 `uv` 建 `.venv`）；如需本地编译 Rust 驱动，再准备 Rust 与 MSVC（含 `i686-pc-windows-msvc` 目标）。

```powershell
# 1. 一键创建 .venv 并安装 framework、测试依赖与 `dat` 命令行
.\scripts\setup.bat

# 2. 结构化环境与安全策略体检（适合 AI Agent 直接解析）
.\dat.cmd doctor --json

# 3. 查看支持的版本兼容矩阵与 Profile 就绪状态
.\dat.cmd versions --json

# 4. 一键跑通 0-leak 卫生扫描、仓检/架构守卫与全量离线单测
.\dat.cmd verify

# 5. 如已安装 Rust 工具链，追加运行 Rust 工作区与 release-guard 单测
.\dat.cmd verify --with-rust

# 6. 启动 MCP Server（自动加载 skills/dnf-autotest）
.\dat.cmd mcp
```

也可以在激活 `.venv` 后直接执行 `dat doctor --json`，或在 PowerShell 中使用 `.\dat.ps1`。需要零客户端跑通真实命名管道鉴权与多实例隔离冒烟时，执行：

```powershell
.\dat.cmd run --mock
```

## 版本兼容矩阵

| 版本标识 | 别名 | 对应公开服务端 | 架构 | 当前状态 | 偏移 Profile | 说明 |
| --- | --- | --- | :---: | :---: | --- | --- |
| `s5a3` | `dnf90` | [`Cec1c/ServerS5A3`](https://github.com/Cec1c/ServerS5A3) | `x86` | **Ready** | [`profiles/dnf90/s5a3-base.example.toml`](profiles/dnf90/s5a3-base.example.toml) | 已通过 20 轮实机静默起停与真实升级制作图双源 RED → GREEN 闭环验证 |
| `s5a9` | `dnf95` | [`Cec1c/ServerS5A9`](https://github.com/Cec1c/ServerS5A9) | `x86` | **Headless-Ready (M1-A)** | [`profiles/dnf95/s5a9-base.example.toml`](profiles/dnf95/s5a9-base.example.toml) | 20/20 唯一 `.text` AOB 基线、`s5a9` 适配器、`test-launcher --driver s5a9` 与 `ServerS5A9` 回环 Harness 已就绪；M1-B 实机驱动进行中 |
| `s9a5` | — | 上游兼容 | `x64` | **Upstream** | — | 保留上游 64 位适配层与完整契约测试 |

> [!IMPORTANT]
> 联调本地 **S5A3（DNF 90）** 隔离测试服时，引导频道可监听 `127.0.0.1:7001`，但游戏频道监听与对外广播地址建议使用同机回环地址 `127.0.0.2`——原生 90 客户端的 `AutoSelectChannel` 会将 `127.0.0.1` 当作离线占位地址跳过。**S5A9（DNF 95）** 原生支持全链路 `127.0.0.1` 直连，无需 `127.0.0.2` 变通。

## 核心命令速查（`dat` CLI）

| 命令 | 用途 |
| --- | --- |
| `dat doctor [--json] [--config PATH]` | 核查 Python、`.venv`/Framework、版本 Profile、回环与静默安全策略、`release-guard` 与可选 Rust 工具链 |
| `dat versions [--json]` | 输出 `s5a3` / `s5a9` / `s9a5` 版本兼容矩阵与 Profile 路径 |
| `dat verify [--with-rust] [--json]` | 一键执行 `check_public_hygiene.py`、`driver`/`framework` 仓检与架构守卫、全量 `pytest` 及可选 Rust/`release-guard` 测试 |
| `dat mcp [--endpoint-file PATH]` | 以仓库默认 Skill 启动 `game-automation-mcp`（stdio） |
| `dat run --mock` | 运行零客户端的命名管道鉴权与多实例隔离冒烟（`scripts/mock_smoke.bat`） |
| `dat run --dry-run --host 127.0.0.1 ...` | 校验回环策略并打印不含令牌的脱敏启动计划（去掉 `--dry-run` 时自动通过匿名 stdin 注入一次性 256-bit 令牌启动 `test-launcher`） |
| `dat repro <spec.yaml> --sandbox-config PATH [--check \| --provider mod:Cls --output DIR]` | 校验或运行隔离本地多实例 YAML 复现剧本，串联客户端静默白盒/D3D9 截帧与外部 `SandboxProvider` 服务端真值并输出 `report.md` / `result.json` |

## 仓库目录结构

```text
DnfAutoTest/
├── AGENTS.md                        # AI Agent 精简宪章与红线速查（≤ 80 行）
├── dat.cmd / dat.ps1                # Windows 双壳极薄入口（转发至 scripts/dat.py）
├── skills/dnf-autotest/SKILL.md     # Agent 操作指南（含 M0-A / M0-B1 / M0-B2 与 MCP 工具速查）
├── config/sandbox.example.toml      # 回环测试服配置模板（复制为 sandbox.local.toml，已忽略）
├── profiles/
│   ├── dnf90/s5a3-base.example.toml # S5A3 (DNF 90) 9 核心 + 8 白盒 AOB 签名基线
│   └── dnf95/                       # S5A9 (DNF 95) M1-A 20 项唯一 AOB 基线与结构偏移说明
├── scripts/
│   ├── dat.py                       # 零第三方依赖统一 CLI 实现
│   ├── check_public_hygiene.py      # 公开仓库 0-leak 卫生守卫（拦截本机路径/私密标识/密钥/大文件）
│   ├── setup.bat / doctor.py        # 环境初始化与兼容体检入口
│   ├── mock_smoke.bat               # 本地 Mock 与鉴权管道冒烟
│   └── host_smoke.ps1               # x64 / x86 独立非游戏宿主联测
├── repro-kit/
│   ├── runner/                      # 隔离本地多实例 YAML 复现编排器（`dat repro`）
│   ├── sandbox_sdk/                 # SandboxProvider 协议与强制回环安全锁
│   └── specs/examples/              # 声明式复现剧本模板（含 90 装备升级图双源回归示例）
├── driver/                          # Rust 白盒驱动与测试宿主工作区（源自 game-client-driver）
├── framework/                       # Python 编排引擎与 CLI/MCP（源自 game-automation-framework）
└── docs/                            # 架构说明与 15 分钟上手手册
```

## 非生产安全声明与 `.autotes` 防污染机制

> [!CAUTION]
> **严禁将测试驱动 DLL、显式测试宿主、`test-launcher` 或本地偏移配置打包进任何面向玩家的正式客户端或更新分发渠道。**

为从编译产物层面杜绝误发布，所有测试 DLL 均写入专用的 **`.autotes` PE 标记节**，仓库内置离线发布的静态校验工具 [`release-guard`](driver/crates/sigscan/src/bin/release-guard.rs)：

```powershell
# 对解包后的正式发布目录与独立受信任 TOML 清单执行离线发布拦截核验
cargo run --locked --manifest-path driver/Cargo.toml -p sigscan --bin release-guard -- <发布目录> <受信任清单.toml>
```

即使测试 DLL 被改名并写入清单且哈希匹配，`release-guard` 仍会识别其 `.autotes` 节并拒绝放行；同时禁止包含 `autotest`、`test-launcher`、`test-host-shim`、`*.orig` 等命名进入发布目录。

## 文档导航与开源许可

| 主题 | 文档 |
| --- | --- |
| AI Agent 精简规则与红线 | [`AGENTS.md`](AGENTS.md) |
| Agent 完整执行手册与 MCP 速查 | [`skills/dnf-autotest/SKILL.md`](skills/dnf-autotest/SKILL.md) |
| 15 分钟本地部署与 90 实机静默联调 | [`docs/QUICKSTART_15MIN.md`](docs/QUICKSTART_15MIN.md) |
| 分层架构与 90/95 共享设计 | [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) |
| 独立测试宿主、C ABI 与发布核对 | [`driver/docs/接口参考/独立测试宿主.md`](driver/docs/接口参考/独立测试宿主.md) |
| S5A3 白盒驱动接口清单 | [`driver/docs/版本适配/S5A3/接口清单.md`](driver/docs/版本适配/S5A3/接口清单.md) |
| 上游溯源与通用 PR 回馈边界 | [`UPSTREAM.md`](UPSTREAM.md) · [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) |
| 开源许可证 | [`LICENSE`](LICENSE)（`AGPL-3.0-only`） |
