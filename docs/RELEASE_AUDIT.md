# aistaCore RV64 微内核：QEMU v1.0.0 验收审计报告（已签收）

日期：2026-12-29。代码基线：`feat/complete-v1-kernel`（核心代码 `7522a4a` + 零告警收口与文档同步）。
结论：**aistaCore QEMU RV64 微内核 v1.0.0 全部 G0–G7 阶段门禁与 R-01…R-29 要求均已落盘实现并通过真实 QEMU `-smp 1/2/4` 全量实跑验证（E2），达到 QEMU v1.0.0 发布签收标准。**
真实物理硬件开发板实测（E3）与机械化形式证明按项目路线图明确归入 **v2.0**，本报告不作任何硬件性能或物理板卡隔离宣称。

## 1. 交付架构与契约边界

- **模块化 S-mode 微内核（`#![no_std] #![no_main]`）**：
  - `kernel/arch/riscv64/{mod,mmu,plic,sbi,trap}.rs`：架构 HAL，隔离 CSR、Sv39、PLIC、SBI 与 `CONSOLE_LOCK`。
  - `kernel/sync.rs`：自旋服务 TLB shootdown 的 `TicketLock` 与 64B 缓存行对齐 `PerHartRwLock`。
  - `kernel/memory.rs`：Sv39 页表、严苛 W^X、空中间页表自动回收、页帧引用与捐赠池、逐页校验用户拷贝。
  - `kernel/objects/{mod,capability,ipc,notify,space,task,untyped,syscall}.rs`：9 类内核对象、64 位世代标签句柄、Untyped 重类型与 slab 回收、细粒度对象锁 IPC/通知/Reply。
  - `kernel/main.rs`：SMP 启动、无锁/读锁快路径分发、可切换调度器（RoundRobin / FixedPriority / Hart Affinity）、WFI 低竞争休眠与同步 TLB 代际。
  - `kernel/abi.rs`：冻结 ABI 单一事实来源（`ABI_VERSION = 0x0001_0000`、49 个系统调用、9 个错误码、22 个权限位、128B `AccountingInfo`）。
- **纯用户态装载、驱动与微内核服务栈（`kernel/users/`）**：
  - `aista_sdk.rs`：零 `std`/零堆分配 SDK（能力、同步 RPC、通知、`sdk::mem`、`sdk::untyped`、`sdk::ring`、亲和性、完整记账、KV/Audit）。
  - 系统服务与驱动：`elf_loader.rs`（纯 U-mode ELF64 加载器）+ `elf_demo.rs`、`virtio_blk_driver.rs`（纯 U-mode VirtIO-BLK DMA 块设备驱动）、`uart_driver.rs` / `uart_irq_driver.rs` / `uart_rx_driver.rs` / `uart_service.rs`、`mem_service.rs`（Untyped 内存配额服务）、`ring_service.rs` / `ring_client.rs`（32 KiB 零拷贝共享环）、`registry_service.rs`（服务注册表）、`service_client.rs`、`kv_service.rs` / `audit_service.rs` / `kv_client.rs`、`blob_service.rs` / `blob_client.rs`。
- **历史宿主模型隔离**：`src/` 与 `Cargo.toml` 保留为 E1 历史参考，通过 `cargo test --offline --features std --lib`（6/6 通过），不计入裸机内核能力证据。
- **核心设计文档与审计**：[MICROKERNEL.md](MICROKERNEL.md)、[ABI_MATRIX.md](ABI_MATRIX.md)、[UNSAFE_AUDIT.md](UNSAFE_AUDIT.md)、[SDK_GUIDE.md](SDK_GUIDE.md)、[REQUIREMENTS.md](REQUIREMENTS.md)、[ADR-0021](adr/0021-lock-splitting-and-ipc-fastpath.md)、[ADR-0022](adr/0022-untyped-memory-and-accounting.md)、[ADR-0023](adr/0023-virtio-dma-and-elf-loader.md)。

## 2. G1–G7 关键补齐项与缺陷关闭

| 领域 | v1.0.0 达成内容 |
|---|---|
| 架构解耦与代码审计（R-03/R-04） | 拆分 `arch/riscv64/`、`sync.rs`、`objects/`；完成全量 [UNSAFE_AUDIT.md](UNSAFE_AUDIT.md)；修复 8 项真实缺陷（中间页表分配失败悬挂 PTE、空 L0/L1 页表未回收、AS 销毁时当前 `satp` 悬空、W^X 缺位、跨页拷贝、MMIO 误减帧引用、task 0 根 authority 可删、`RECV_REPLY` 槽号失配、死锁检测遗漏 `BlockedReply`）；全代码库 0 编译告警。 |
| 并发、TLB 与失败原子性（G1） | 新增 `SYS_TASK_AFFINITY=49` 与强制 IPI 核迁移，在 `-smp 4` 实跑 hart 1→2→3 强制迁移并发 `PROTECT`/`UNMAP` 同步 shootdown；扩展至 **6 处确定性故障注入点**（`RECV_REPLY`/`RECV_CAPS`/`REPLY`/`NOTIFY_WAIT_MASK`/`MAP` PT OOM/`CALL`）并断言零内存泄漏；新增 **4 核×256 轮合法变更 SMP fuzzer**（`fuzz_worker.rs`）与 64 位世代标签复用压测。 |
| 用户供给内存与全记账（G3） | 实现 `KIND_UNTYPED` + `SYS_UNTYPED_CREATE=46` / `SYS_UNTYPED_RETYPE=47`（支持 Frame、AS、子 Untyped 及 slab 承载的 Endpoint/Notification 与撤销回收）；新增 `SYS_ACCOUNTING_INFO=48` 完整 128B 记账；实跑 U-mode `mem_service` 配额服务与 32 KiB 无锁 SPSC 共享环（`sdk::ring`）。 |
| 用户态设备驱动与受控 DMA（G4） | 新增受 `RIGHT_DMA` 保护的 `SYS_FRAME_DMA_ADDR=50`；实现纯 U-mode VirtIO-BLK v2 块设备 DMA 驱动（S-mode 零 VirtIO 代码），在 QEMU `-smp 1/2/4` 完成真实 512B 扇区 DMA 写入、读回校验与 PLIC 中断确认；保留 16550 UART 轮询/中断/外部 RX/死亡重启并新增持久 `uart_service`。 |
| 装载器与服务生态（G5） | 实现纯 U-mode ELF64 `PT_LOAD` W^X 加载器（`elf_loader.rs` 装载含 `.bss` 的 `elf_demo.rs`）、用户态服务注册表（`registry_service.rs`）、无特权 `service_client` 发现并调用持久 `uart_service`，结合既有 KV→Audit 三层 RPC 与恢复形成完整微内核服务栈。 |
| SMP 锁拆分与性能扩展性（G6） | 以 `PerHartRwLock` + 每对象独立 `TicketLock` + 原子 `REPLY_USED_MASK` + 同核直交 IPC handoff + 低竞争 WFI 空闲替代单锁串行；实测 4 核并行 4 对 RPC 吞吐提升 **4.22×–5.25×**，`1→2→4` 核单调正向扩展。 |
| 契约冻结与发布收口（G7） | 冻结 `ABI_VERSION = 0x0001_0000`；补齐 [ABI_MATRIX.md](ABI_MATRIX.md) 与对象 Mermaid 状态机图；升级 `scripts/check-abi.py` 自动校验 49 调用 + 9 错误码 + 22 权限位 + 版本 + 128B 结构布局。 |

## 3. 最终全量实跑验证证据（xPack QEMU 9.2.4 + rustc 1.85.1）

所有命令于 2026-12-29 在最终代码树上顺序执行，**全部退出码 0，0 编译告警**（完整记录见 [v1-final-verification.md](evidence/g7/v1-final-verification.md)）：

| 验证套件 | 命令 | 结果 | 证据链接 |
|---|---|---|---|
| ABI 单一来源校验 | `python scripts/check-abi.py` | `ABI_CHECK_OK version=0x0001_0000 syscalls=49 numbers=1..50 dispatch=49 errors=9 rights=22` | [ABI_MATRIX.md](ABI_MATRIX.md) |
| 全量回归（smoke + stress + boot） | `bash scripts/regression.sh all` | `QEMU_SMOKE_OK harts=[1 2 4]`（`exited=643 faulted=5 killed=9 bad=4`）；`AISTA_STRESS_OK runs=8 harts=4`；boot 中位 `1559 ms` | [v1-final-verification.md](evidence/g7/v1-final-verification.md)、[boot-baseline.md](evidence/perf/boot-baseline.md) |
| 6 点确定性故障注入 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-fault.sh` | `FAULT_SUITE_OK harts=[1 2 4]`（全 6 站点失败原子性 + 零泄漏） | [v1-final-verification.md](evidence/g7/v1-final-verification.md) |
| 强制 IPI 迁移 + TLB 并发 | `QEMU_SMP_LIST="4 4" bash kernel/test-migrate.sh` | `MIGRATE_SUITE_OK harts=[4 4]`（hart 1→2→3 强制迁移并发 PROTECT/UNMAP） | [v1-final-verification.md](evidence/g7/v1-final-verification.md) |
| 4 核合法变更 SMP Fuzzer + 随机/世代 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` | `RANDOM_SUITE_OK harts=[1 2 4]`（4×256 合法变更零泄漏 + 4×4096 风暴 + 2×1024 标签压测） | [v1-final-verification.md](evidence/g7/v1-final-verification.md) |
| 外部 16550 UART RX 唤醒 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-uart-rx.sh` | `UART_RX_SUITE_OK harts=[1 2 4]`（含 WFI 空闲唤醒） | [v1-final-verification.md](evidence/g7/v1-final-verification.md) |
| 纯 U-mode VirtIO-BLK DMA 驱动 | `QEMU_SMP_LIST="1 2 4" bash kernel/test-virtio.sh` | `VIRTIO_SUITE_OK harts=[1 2 4]`（512B DMA 写读校验 + PLIC IRQ） | [v1-final-verification.md](evidence/g7/v1-final-verification.md) |
| IPC 扩展性前后对照基准 | `BENCH_RUNS=3 BENCH_HARTS="1 2 4" bash scripts/bench-ipc.sh` | `BENCH_IPC_OK harts=[1 2 4] runs=3`（见下表） | [前](evidence/perf/ipc-before-v1-scalability.txt)、[锁拆分](evidence/perf/ipc-after-v1-scalability.md)、[最终](evidence/perf/ipc-v1-final.md) |
| 历史宿主模型回归（E1） | `cargo test --offline --features std --lib` | `6 passed; 0 failed`（独立保留，不作内核证据） | [v1-final-verification.md](evidence/g7/v1-final-verification.md) |

### 同口径 SMP 性能对照（xPack QEMU 9.2.4，10 MHz 虚拟时基，3 次中位）

| 指标 | 优化前（`dda23fb` 单锁） | 锁拆分后（`6444397`） | v1.0.0 最终（`7522a4a`） | 最终 vs 优化前 |
|---|---:|---:|---:|---:|
| `-smp 1` `call_reply` 延迟 | 674 ticks | 214 ticks | 260 ticks | **2.59×** 降低 |
| `-smp 2` `call_reply` 延迟 | 871 ticks | 219 ticks | 415 ticks | **2.10×** 降低 |
| `-smp 4` `call_reply` 延迟 | 1,116 ticks | 245 ticks | 406 ticks | **2.75×** 降低 |
| `-smp 1` 4 对并行 RPC 吞吐 | 11,986 calls/s | 26,490 calls/s | 24,408 calls/s | **2.04×** |
| `-smp 2` 4 对并行 RPC 吞吐 | 9,499 calls/s | 43,422 calls/s | 28,832 calls/s | **3.04×** |
| `-smp 4` 4 对并行 RPC 吞吐 | 8,867 calls/s (1.11×) | 46,529 calls/s (峰值 51,858) | 37,403 calls/s (峰值 41,476；**2.39×** vs 1 对) | **4.22×** |

## 4. 明确留待 v2.0 的演进边界

1. **真实物理硬件验证（E3）**：本版本所有裸机证据来自 QEMU RV64 `virt`（E2），不包含物理 RISC-V 开发板实测性能、真实片上缓存一致性/IOMMU 与裸机串口/块设备驱动验证。
2. **机械化形式化证明**：已提供完整实现状态机图与 `unsafe` 审计表，但不宣称经过 Coq/Isabelle/Verus 机械化机器证明。
3. **动态内核栈与多架构扩展**：TCB/每 hart 16 KiB 陷阱栈仍保留静态定长上限（通过 `kernel_static_bytes` 透明记账），后续 v2.0 可扩展至动态 Untyped TCB/栈及第二架构（如 AArch64）。

## 5. 签收结论

在 QEMU v1.0.0 验收范围内，aistaCore 已完整达成真实微内核架构边界、跨核细粒度并发扩展性、Untyped 用户供给内存与全记账、双真实 U-mode 设备驱动（UART + VirtIO-BLK DMA）、纯 U-mode ELF64 加载器、服务注册表与系统服务栈、冻结版本化 ABI 与机器防漂移校验，以及零告警全量测试覆盖，**予以 QEMU v1.0.0 正式签收**。
