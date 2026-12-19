# DNF 95 (`S5A9`) 客户端偏移 Profile（Preview）

本目录对应公开服务端仓库 [`Cec1c/ServerS5A9`](https://github.com/Cec1c/ServerS5A9)（DNF 95 / S5A9 客户端）。

## 当前状态：`Preview`（架构就绪，AOB 特征码待补实）

- `DnfAutoTest` (`dat`) 的隔离测试宿主（Option 1 显式代理宿主 + Option B+ 进程内键鼠/焦点/D3D9 窗口化隔离 + Owner-Only DACL 命名管道）与 `sigscan` 特征码扫描引擎均按位宽解耦设计，可直接复用至 32 位 x86 DNF 95 客户端；
- `s5a9-base.example.toml` 当前为公开占位模板，待完成 95 客户端核心代码节（`.tp3` / `.text`）的唯一 AOB 特征码标定后，将按与 `S5A3`（`profiles/dnf90/s5a3-base.example.toml`）相同契约补实核心 UI 与白盒背包/发包签名；
- 在此之前，如需在本地隔离环境提前调试 95 客户端，请复制 `s5a9-base.example.toml` 至 `profiles/local/s5a9.local.toml`（已被 `.gitignore` 忽略，严禁提交到公开仓库），填入本地已核验的 AOB 规则与函数序言字节。

## 安全约束

- 不得锁死 `SizeOfImage`，只扫描原始核心代码节；
- 未标定或校验未通过的特征码必须安全降级并上报 `UNSUPPORTED_CAPABILITY` / `CAPABILITY_UNAVAILABLE`，禁止盲猜偏移读取内存；
- 严禁向本目录提交客户端二进制、PVF/NPK 或私有服务器配置。
