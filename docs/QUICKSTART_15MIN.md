# DnfAutoTest (`dat`) Windows 本地验证指南

在仓库根目录打开 PowerShell。准备 Python 3.11 或更新版本、Rust、MSVC 和 Windows SDK。安装脚本优先使用 uv 和 Python 3.12。首次安装依赖需要访问包源。

## 安装和体检

```powershell
.\scripts\setup.bat
.\dat.cmd doctor --json
.\dat.cmd versions --json
.\dat.cmd verify
```

脚本创建 `.venv` 并安装 Framework、测试依赖及 `dat` 命令。`dat doctor --json`（与兼容入口 `scripts/doctor.py`）检查解释器、Framework、版本 Profile（`s5a3` Ready / `s5a9` M1-A Headless-Ready）、`release-guard` 状态、Agent 文档和沙盒回环策略。未传入 `--config` 时优先读取 `config/sandbox.local.toml`，找不到时使用 `config/sandbox.example.toml`。配置里的安全选项只接受回环主机（`localhost`、`127.0.0.1` 或 `::1`）和端口，未识别选项会直接拒绝。体检离线进行，不建立任何游戏连接。

## 运行 Mock 与 MCP

```powershell
.\dat.cmd run --mock
.\dat.cmd mcp
```

脚本构建两个 Rust 程序。`driver-mock` 用于既有多实例测试，`test-launcher` 在本进程内提供受鉴权的 Mock。Python 从系统随机源生成临时会话凭据，通过子进程的标准输入管道交给测试宿主。测试结束后关闭控制流并等待宿主退出。成功时脚本退出码为 0，检查测试摘要是否有跳过。

如需额外验证 32 位宿主，在已安装 MSVC x86 工具的环境中运行以下命令。

```powershell
rustup target add i686-pc-windows-msvc
cargo test --locked --manifest-path driver/Cargo.toml --target i686-pc-windows-msvc -p automation-runtime -p test-launcher
```

## 使用 Framework

[Agent 操作指南](../skills/dnf-autotest/SKILL.md)列出 13 个工具和可执行的 PowerShell 示例。只读查询需要一个已授权的本地常驻 Runtime 及其端点描述文件。`sandbox.local.toml` 仅用于沙盒检查，不能直接作为 Framework 机器配置。`dnf90` 对应的版本工厂与能力范围见[版本说明](../framework/docs/版本适配/S5A3/接入指南.md)。

Mock 的场景字段没有原生采样时间。在要求新鲜读数时，会得到 `stale` 和最近已知值。保留该标记。新鲜度、业务成功和游戏内实测是不同的验收项。`repro-kit/specs/examples` 下提供声明式复现剧本模板（含装备升级图双源回归 `dnf90_fiendwar_bracelet_upgrade.yaml`）。

## 隔离目录 90 真机后台静默运行（M0-B2）

仅在独立隔离测试目录操作，严禁改动正式客户端或把带 `.autotes` 标记的测试 DLL 放入发布清单。

```powershell
# 1) 构建 32 位 S5A3 白盒驱动与受控启动器
cargo build --locked --release --target i686-pc-windows-msvc --manifest-path driver/Cargo.toml -p driver-s5a3 -p test-launcher

# 2) 构建并运行发布前防污染守卫（确认发布目录中无任何 .autotes 测试制品）
cargo run --locked --manifest-path driver/Cargo.toml -p sigscan --bin release-guard -- <待发布客户端目录或清单>
```

在隔离测试目录中放置未改动的 90 客户端本体、同架构编译的第一方显式测试宿主（含进程内光标/限域/焦点/弹窗/D3D9 窗口化隔离）及 `dnf_autotest_driver.dll`，通过 `test-launcher --launch-client` 启动：

- `--host 127.0.0.1` 与 `--client-arg` 强制回环校验；父进程通过非终端 stdin 写入 64 位十六进制会话令牌；
- 若在本地搭建隔离 90 测试服，引导频道服监听 `127.0.0.1:7001`，游戏频道监听与对外广播地址建议使用同机回环地址 `127.0.0.2`（原生 90 客户端 `AutoSelectChannel` 会跳过 `127.0.0.1`）；
- 结构化主证：`state` 核对 `/details/runtime`（`matchedSignatures=9`、`whiteboxSignatures=8`、`whiteboxReady=true`）、`/details/client_window/foreground=false`、`/details/client_window/onScreen=false`、`/details/audio` 静音；进城后通过 `s5a3.inventory_slots` 读实槽、`s5a3.craft_recipe_slot` 触发原生 `op25` 合成，并与测试服数据库结果双源交叉核对；
- 说明：`s5a3.capture_frame` 通过 `PrintWindow` 抓图，在离屏硬件 D3D9 窗口下可能产出黑屏帧，仅作辅助留痕，判定以白盒结构化状态与服务端落库结果为准。
