# DNF 95 (`S5A9`) 客户端偏移 Profile（M1-A Headless-Ready）

本目录对应公开服务端仓库 [`Cec1c/ServerS5A9`](https://github.com/Cec1c/ServerS5A9)（DNF 95 / S5A9 32 位 x86 客户端 `ARAD.exe` `6.3.7.24-x86`）。

## 当前状态：`headless-ready`（M1-A 已就绪，M1-B 实机驱动进行中）

- **AOB 特征码与结构偏移已静态标定完成**：`s5a9-base.example.toml` 已补实 9 项核心 UI/选角签名、8 项白盒背包/原生发包签名及 3 项辅助签名（共 **20/20** 项在 `ARAD.exe` `.text` 主代码节静态校验唯一命中 `match_count == 1`），并固化全局指针与虚表基线；
- **扫描节区与 S5A3 差异**：95 客户端核心业务逻辑全部位于 `.text`（`.tp3` 仅保留极小补丁区），因此 `scan_sections = [".text"]`，且绝不锁死 `SizeOfImage`；
- **已查明的 4 处 S5A3 → S5A9 结构体偏移变化**（写入 `[extensions]` 契约供 M1-B `driver-s5a9` 直接消费）：
  1. `WindowManager` 注册表基址：`+0x104` → **`+0x10C`**（窗口 ID 上限 `0x4D8` → **`0x659`**）；
  2. `SceneManager` 场景指针数组：`+0xB0/+0xB4` → **`+0xB4/+0xB8`**；
  3. `CharacterSelect` 角色列表行步长：`0x450` → **`0x4D0`**；
  4. `LocalPlayerManager` Actor 指针偏移：`+0x70` → **`+0x6C`**（另有活跃 Actor 双全局 `0x0643A49C / 0x0643A498`）。
- **主窗口类名与回环特性**：
  - 95 端原生伴生隔离模块将主窗口类名改写为 **`"Dungeon & Fighter 95"`**（多开实例为 `"%s_D95_%lu"`，缓冲区须至少 128 宽字符）；
  - 95 端原生支持 **`127.0.0.1`** 全链路回环连接（无需 S5A3 的 `127.0.0.2` 频道规避地址），命令行启动参数采用 `99?127.0.0.1?<channel_port>?<account_lower>?<md5_lower>?1?0?0?0?0?0?2?0?0?0?0`。
- 如需在本地隔离环境覆盖自定义偏移，请复制 `s5a9-base.example.toml` 至 `profiles/local/s5a9.local.toml`（已被 `.gitignore` 忽略，严禁提交到公开仓库）。

## 安全约束

- 不得锁死 `SizeOfImage`，只扫描原始 `.text` 核心代码节；
- 未通过签名或序言校验的功能必须安全降级并上报 `UNSUPPORTED_CAPABILITY` / `CAPABILITY_UNAVAILABLE`，禁止盲猜偏移读取内存；
- 严禁向本目录提交客户端二进制（`ARAD.exe` / `*.dll`）、PVF/NPK 或私有服务器配置；含 `.autotes` 标记的测试产物严禁进入任何玩家分发包。
