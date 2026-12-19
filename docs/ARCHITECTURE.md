# DnfAutoTest (`dat`) 分层架构说明

## 当前已验证能力范围

- **M0-A（Mock 与版本契约）**：Windows 本地 Mock、Owner-Only DACL 命名管道 + 一次性 256-bit stdin 会话令牌、回环策略校验、`s5a3`（`dnf90` Ready）与 `s5a9`（`dnf95` M1-A Headless-Ready）版本契约；
- **M1-A（S5A9 DNF 95 Headless 适配与回环 Harness）**：`profiles/dnf95/s5a9-base.example.toml` 20/20 唯一 `.text` AOB 基线与 4 处结构偏移契约、`framework` `s5a9` 适配器、`test-launcher --driver s5a9` 命名管道参数化、`quiet-launch` 宽字符类名匹配工具，以及 `repro-kit/sandbox_sdk/s5a9_harness.py`（`ServerS5A9` 临时 SQLite 隔离回环生命周期管理）；M1-B 实机驱动 `driver-s5a9` 进行中；
- **M0-B1（独立非游戏宿主与离线发布闸门）**：x64/x86 独立非游戏宿主与专用 Mock DLL 联测、离线 PE 特征码扫描（`sigscan`）与 `.autotes` 防污染守卫（`release-guard`）；
- **M0-B2（S5A3 DNF 90 静默实机闭环）**：Option 1 显式测试宿主（零远程注入、不改客户端本体）+ Option B+ 首帧前屏外停放与进程内键鼠/剪裁/焦点/弹窗/D3D9 窗口化隔离 + WASAPI 静音；支持 9 核心 UI 签名 + 8 白盒背包/网络签名、`s5a3.inventory_slots` 读槽、`s5a3.craft_recipe_slot` 原生 `op25` 发包及可选 `s5a3.capture_frame` 离屏取证；
- **Agent-First 统一入口**：根目录 `dat.cmd` / `dat.ps1` / `scripts/dat.py` 与 `dat` 控制台命令收口 `doctor`、`versions`、`verify`、`mcp`、`run`，实际命令见[快速上手](QUICKSTART_15MIN.md)。

## 分层架构总览

下图展示 `DnfAutoTest` (`dat`) 的统一分层，其中 `s5a3`（DNF 90）已完成实机闭环，`s5a9`（DNF 95）已完成 M1-A Headless 适配（M1-B 实机驱动进行中）。

```mermaid
flowchart TB
    AI["开发者 / AI Agent<br/>(AGENTS.md + skills/dnf-autotest/SKILL.md)"] -->|dat CLI 或 MCP 13 工具| FW
    subgraph L4["L4 编排与工作流层 (framework/ + repro-kit/ + scripts/dat.py)"]
        FW["game-automation-framework<br/>幂等调度 / 防幻觉护栏 / Observed 证据分级"]
        RK["repro-kit<br/>YAML 声明式剧本 / SandboxProvider 回环 SDK"]
        RK --> FW
    end
    subgraph L2["L2 统一驱动 ABI 与安全 IPC 层 (driver/)"]
        TL["test-launcher (Option 1 受控启动器 · x86/x64)"]
        IPC["安全 Named Pipe (Owner-Only DACL + 256-bit stdin Token)"]
        ABI["driver-api / driver-dnf / quiet-launch (Option B+ 静默隔离)"]
        TL -.-> IPC --> ABI
    end
    subgraph L1["L1 版本适配与发布守卫层 (driver/ + profiles/)"]
        SIG["sigscan AOB 特征码扫描 + 外置 profile.toml + release-guard (.autotes)"]
        A90["driver-s5a3 (S5A3 DNF 90 · x86 · Ready)"]
        A95["s5a9 (DNF 95 · x86 · M1-A Headless-Ready)"]
        AS9["driver-s9a5 (上游 S9A5 · x64 兼容)"]
        ABI --> A90 & A95 & AS9
        A90 & A95 & AS9 --> SIG
    end
    FW -->|JSON-RPC over Secure Named Pipe| IPC
    A90 & A95 -.->|屏外静默 + 静音 + 白盒读写| CLIENT["本地回环隔离 90 / 95 测试客户端"]
```

## 为什么 90 与 95 高度共享？
- **DNF 90（S5A3）** 为 32-bit x86 客户端；经典 **DNF 95** 同属紧邻的 32-bit x86 同代客户端引擎，底层安全自读（`ReadProcessMemory(GetCurrentProcess())`）、UI 线程派发、特征码扫描与 `CKeyboard` 虚表后台按键可高度复用；
- 上游 `driver-s9a5` 面向 64-bit 雾神版本，与本套件共享同一套位宽无关的 Driver ABI 与 Python 编排层，因此 90（x86）、95（x86/x64）与 S9A5（x64）统一收口。

## 公私严格隔离原则
- **本共享仓库**：仅含通用驱动、编排框架、声明式剧本模板、公开基线特征码样例与 Agent Skill；
- **各服私有部分（全部 `.gitignore`）**：本地 `config/sandbox.local.toml`、私服 `SandboxProvider` 适配器、自定义偏移 `profiles/local/`、运行日志与凭据；
- **安全底线**：测试驱动与加载壳仅限本地回环测试环境，绝不打包进任何面向玩家的正式客户端或更新分发链路。
