# 上游溯源与社区回馈指南（Upstream Provenance）

为做到**团队成员与 AI Agent 拉取单一仓库即可开箱即用**，`DnfAutoTest`（`Cec1c/DnfAutoTest`，简称 `dat`）将上游两仓整合并固化为单仓目录结构，同时保持清晰边界以便持续同步上游与向社区回馈通用 PR。

## 整合基准快照

| 本地目录 | 上游仓库 | 整合基准 Commit | 基准提交时间 | 许可证 |
| --- | --- | --- | --- | --- |
| `driver/` | `https://github.com/DogDogWoW/game-client-driver` | `54e1d46654bc94734fde8385d4945967bba6c55b` | `2026-12-16 17:50:25 +0800` | `AGPL-3.0-only` |
| `framework/` | `https://github.com/DogDogWoW/game-automation-framework` | `913ff840e80373a57c113a91745e3cdd467e3b67` | `2026-12-16 17:50:25 +0800` | `AGPL-3.0-only` |

## 本仓库相比上游的演进边界

| 区域 | 定位 | 能否直接切纯净补丁回馈上游 PR |
| --- | --- | :---: |
| `driver/` | Option 1 显式测试插件宿主（零远程注入）、Option B+ 进程内键鼠/剪裁/焦点/弹窗/D3D9 窗口化静默隔离、Owner-Only DACL 命名管道 + 256-bit stdin 令牌、`sigscan` 多同节特征码扫描与 `.autotes` 发布守卫（`release-guard`）、`driver-s5a3` 白盒读槽与原生 `op25` 发包 | **是** |
| `framework/` | 补齐 `s5a3`（`dnf90` Ready）与 `s5a9`（`dnf95` Preview）版本契约、`dat` 控制台入口与多实例隔离测试 | **是** |
| `repro-kit/`、`skills/`、`scripts/`、`config/`、`profiles/`、`AGENTS.md` | Agent-First 统一 `dat` CLI、0-leak 公开卫生守卫、声明式复现剧本、Agent Skill 与一键环境体检脚本 | 独立开源套件 |

## 计划回馈上游的 6 项通用 PR
1. `automation-runtime`：Named Pipe 增加 Windows Owner-Only DACL 与 `session.open` 随机 Token 校验；
2. `driver-s9a5`：补齐 `GET_MODULE_HANDLE_EX_FLAG_PIN` 与 `CKeyboard` 虚表优雅卸载恢复；
3. `driver-api` + `sigscan`：引入 AOB 特征码扫描与外置 `profile.toml` 覆盖契约；
4. `test-launcher`：极简开源测试加载壳（自动匹配 x86/x64）；
5. `driver-s5a3` + `framework/client_versions/s5a3`：补全 90 端安全读背包、x86 后台输入与修炼场数据采样；
6. `framework` + `driver-api`：多实例同步屏障与离屏备用截图扩展。
