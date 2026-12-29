# ADR-0023：受能力约束的 DMA 物理地址接口、U-mode VirtIO 块驱动与纯 U-mode ELF64 加载器

- 状态：已接受并实跑验证（v1.0.0，2026-12-29）
- 适用：G4（R-23）、G5（R-01、R-02、R-19）

## 背景

此前 G4 仅验证单个 16550 UART 设备，未覆盖第二类硬件设备、DMA 数据路径或持久驱动服务；G5/R-01 的 `init` 仅装载平铺 `.bin` 镜像，无法加载含 `.data`/`.bss` 的标准多段 ELF64 程序，也缺少动态服务发现注册表。

## 决定

1. **受 `RIGHT_DMA` 保护的 `SYS_FRAME_DMA_ADDR=50`**：仅同时持有携带 `RIGHT_DMA` 的 authority 与 `R|W` Frame 能力的受托装载/驱动监督任务可查询钉住页帧的物理 DMA 总线地址；普通应用/客户端永不获得 `RIGHT_DMA`，保持物理地址隔离。
2. **纯 U-mode VirtIO-MMIO v2 块设备驱动（`virtio_blk_driver.rs` + `kernel/test-virtio.sh`）**：内核不引入任何 VirtIO 代码；U-mode 驱动仅持 8 页 VirtIO-MMIO 能力、PLIC IRQ 1..8 通知能力与 1 帧 DMA 缓冲，自主探测 `DeviceID=2`、初始化现代 VirtIO 1.2 队列，在真实 QEMU 磁盘上执行 512B 扇区 DMA 写入与独立缓冲 DMA 回读，全程由委托 PLIC 中断唤醒并逐字节校验。
3. **纯 U-mode ELF64 加载器（`kernel/users/elf_loader.rs`）**：解析标准 RV64 `ET_EXEC` `PT_LOAD` 段，强制 W^X、按段权限映射 `.text`/`.rodata`/`.data` 并利用内核清零页帧自动满足 `.bss`（`p_memsz > p_filesz`），内核保持零 ELF 解析逻辑。
4. **服务注册发现与持久 UART 驱动服务**：新增 `registry_service`（按服务 ID 注册/替换/派生交付发送能力）与持久 `uart_service`（经 SDK RPC 驱动真实 16550 MMIO + PLIC 中断），普通无特权 `service_client` 动态发现并调用串口服务。

## 证据

- `bash kernel/test-virtio.sh` 在 `-smp 1/2/4` 全部输出 `aista: user-virtio-blk-dma-ok` 与 `VIRTIO_SUITE_OK harts=[1 2 4]`。
- `bash scripts/regression.sh smoke` 在 `-smp 1/2/4` 全部验证 `elf_demo.elf` 加载执行、`SYS_FRAME_DMA_ADDR` 权限边界、Service Registry 发现与持久 UART 服务 RPC，全部满足 `AccountingInfo` 零泄漏断言。
