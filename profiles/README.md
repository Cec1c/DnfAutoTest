# 特征码（AOB Sigscan）与外置偏移 Profile 机制

## 为什么放弃硬编码 `SizeOfImage` 与绝对偏移？

实际开发测试中，90 / 95 测试客户端经常通过**追加或扩展尾部代码节**打热补丁：
- 每次扩节都会改变 PE 头的 `SizeOfImage`，但原始游戏核心代码节（如 `.tp3[0]` / `.text`）中的指令与虚表保持不变；
- 若驱动写死 `SizeOfImage`，每次客户端微更新都会立即 `ERROR_REVISION_MISMATCH` 拒载。

## 三级解析链路（安全降级，永不野指针读崩）

1. **PE 结构校验**：仅核对位宽（`PE32 x86` / `PE32+ x64`）与合法核心代码节范围，**不锁死 `SizeOfImage`**；
2. **核心代码节 AOB 特征码扫描（首选）**：仅扫描原始核心代码节（跳过后置补丁节），结合指令字节校验解析核心函数与单例指针；
3. **外置 Profile 覆盖（热更新兜底）**：如特定版本需要补充偏移，将覆写表放入 `profiles/local/<name>.toml`（已被 `.gitignore` 忽略），**无需重新编译 Rust 驱动 DLL**；调用前仍强制校验函数序言字节与虚表归属，未通过即安全降级上报 `CAPABILITY_UNAVAILABLE`。
