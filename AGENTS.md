# AGENTS.md — DnfAutoTest (`dat`)

`DnfAutoTest` (`dat`, `Cec1c/DnfAutoTest`) 是面向 AI Agent（Antigravity / Claude Code / Codex / Cursor）开箱即用的 DNF 本地自动化测试框架，优先兼容 **S5A3（DNF 90 · Ready）** 与 **S5A9（DNF 95 · M1-A Headless-Ready）**。

## 1. 最快上手（30 秒）

```powershell
.\scripts\setup.bat        # 首次初始化 .venv 并安装 framework[test] 与 `dat` 命令
.\dat.cmd doctor --json    # 结构化自检环境、Profile、回环策略与 release-guard
.\dat.cmd versions --json  # 查看 S5A3 (ready) / S5A9 (headless-ready) / S9A5 兼容矩阵
.\dat.cmd verify           # 0-leak 卫生扫描 + 仓检/架构守卫 + 离线全量 pytest
.\dat.cmd verify --with-rust  # 追加 Rust 工作区与 sigscan/release-guard 单测
.\dat.cmd repro <spec.yaml> --sandbox-config <PATH> --check  # 校验多实例隔离复现剧本
.\dat.cmd mcp              # 以仓库默认 Skill 启动 MCP Server
```

详细操作步骤与工具示例见 [skills/dnf-autotest/SKILL.md](skills/dnf-autotest/SKILL.md)。

## 2. 安全红线（严禁越界）

- **100% 本地回环**：只允许连接 `localhost`、`127.0.0.1`、`127.0.0.2`（90 频道回环规避地址）或 `::1`，严禁触碰任何公网或线上服务器。
- **Option 1 零远程注入**：仅通过隔离测试目录内第一方显式测试宿主 + 白名单句柄继承启动；严禁使用 `CreateRemoteThread`、`WriteProcessMemory`、`VirtualAllocEx`、`QueueUserAPC`、`CREATE_SUSPENDED` 或系统 DLL 劫持，严禁修改客户端本体 EXE。
- **Option B+ 零桌面干扰**：实机测试必须启用首帧前屏外停放、进程内键鼠/剪裁/焦点/弹窗/D3D9 窗口化隔离与 WASAPI 静音，不得抢占用户鼠标或前台焦点。
- **防污染发布闸门**：含 `.autotes` PE 标记段的测试 DLL / `test-launcher` 严禁进入任何面向玩家的发布包；发布前必须经 `release-guard` 离线校验。
- **0-Leak 仓库卫生**：严禁提交 `.local/`、`.env`、`*.local.toml`、本机绝对路径、真实公网 IP、令牌/密码、客户端二进制、PVF/NPK 或玩家数据；提交前必跑 `python scripts/check_public_hygiene.py`。

## 3. 版本范围与目录边界

- `driver/`：Rust 白盒驱动与测试宿主工作区（源自 `DogDogWoW/game-client-driver`）；改后须通过 `driver/scripts/check_repository.py`（含 `--architecture`）。
- `framework/`：Python 编排引擎与 CLI/MCP（源自 `DogDogWoW/game-automation-framework`）；改后须通过 `framework/scripts/check_repository.py`（含 `--architecture`）。
- `profiles/dnf90/`（S5A3 就绪）与 `profiles/dnf95/`（S5A9 M1-A 20 项唯一 `.text` AOB 基线）：外置 AOB 偏移 Profile，不锁 `SizeOfImage`。
- `repro-kit/`：声明式复现剧本模板、`SandboxProvider` 抽象接口与 `ServerS5A9` 隔离回环 Harness（`sandbox_sdk/s5a9_harness.py`）；私服凭据与本地路径放被忽略的本地目录。

## 4. 标准 RED → GREEN 证据回报

- 报告必须严格区分 **Mock 模拟**、**实机验证** 与 **未覆盖项**，不得将 `SKIP` 或仅编译写成通过。
- 实机业务验收遵循 **RED（修复前复现）→ GREEN（修复后通过）** 双源核对：
  1. **客户端白盒主证**：`state`（`/details/runtime` 签名命中、`foreground=false`、`onScreen=false`、`audio=muted`）+ `s5a3.inventory_slots` 等结构化读数；
  2. **服务端落库主证**：隔离测试服 DB 读写与协议日志；
  3. **离屏截帧取证**：`s5a3.capture_frame` 优先在渲染线程过滤主窗口抓取 `d3d9_backbuffer` 并校验 `nonBlackRatio`/`blankFrame`（`PrintWindow` 回退仅用于诊断，不计入通过证据）。
- 每次运行结束后关闭启动器 stdin（EOF）触发优雅退出，并核查测试客户端进程、命名管道及临时测试服均 **0 残留**；报告中不得打印会话令牌、明文凭据或个人本机路径。
