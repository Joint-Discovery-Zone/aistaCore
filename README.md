# aistaCore

**aistaCore** 是一个运行在 QEMU RISC-V 64 (`virt`) 上的独立、`#![no_std]` Rust 能力微内核。当前已完成 **QEMU v1.0.0 全部 G0–G7 阶段目标与 R-01…R-29 要求签收**（详查 [RELEASE_AUDIT.md](docs/RELEASE_AUDIT.md)、[REQUIREMENTS.md](docs/REQUIREMENTS.md) 与 [v1-final-verification.md](docs/evidence/g7/v1-final-verification.md)）；真实物理开发板硬件实测（E3）与机械化形式证明按路线图明确归属 v2.0。

## 核心架构与特性（v1.0.0）

- **严格微内核边界（R-01 / R-03）**：S-mode 仅保留 Sv39 页表与 W^X 强制、物理页帧与 Untyped 记账、细粒度 SMP 调度与同步 TLB shootdown、64 位世代标签能力系统、端点/一次性 Reply/通知、PLIC 中断委托及受控 MMIO/DMA 物理地址查询；架构相关逻辑解耦至 `kernel/arch/riscv64/`。内核**不解析 ELF**、无文件系统、无 POSIX、无 VirtIO/UART 设备驱动。
- **细粒度 SMP 并发与多核扩展性（G6 / ADR-0021）**：采用 `PerHartRwLock` + 每对象独立 `TicketLock`（端点/通知/Reply）+ 原子 `REPLY_USED_MASK` + 同核直交 IPC handoff + 低竞争 `wfi` 空闲；`SYS_HARTID`/`SYS_RDTIME` 陷阱入口完全无锁，IPC/通知/YIELD/LOG/抢占走读锁并发快路径。
- **Untyped 用户供给内存与透明记账（G3 / ADR-0022）**：支持 `SYS_UNTYPED_CREATE=46` / `SYS_UNTYPED_RETYPE=47` 将连续物理页原子重类型为 Frame、AddressSpace、子 Untyped 及 slab 承载的 Endpoint/Notification；`SYS_ACCOUNTING_INFO=48` 暴露完整 128B 资源账目；内置 U-mode `mem_service` 配额服务与 32 KiB 无锁 SPSC 零拷贝共享环（`sdk::ring`）。
- **两类真实纯 U-mode 设备驱动（G4 / ADR-0023）**：
  - **16550 UART**：受保护 MMIO 映射、轮询/PLIC THRE 中断发送、外部串口 socket RX 唤醒、驱动死亡解绑重启及持久 `uart_service` RPC 服务。
  - **VirtIO-BLK DMA 块设备**：S-mode 零 VirtIO 代码；通过 `RIGHT_DMA` 门控的 `SYS_FRAME_DMA_ADDR=50` 在 U-mode 完成 VirtIO 1.2 协商、512B 扇区真实 DMA 写入/读回校验与委托 PLIC 中断确认。
- **纯 U-mode 装载器与完整服务栈（G5）**：纯 U-mode ELF64 `PT_LOAD` W^X 加载器（`elf_loader.rs`）、用户态服务注册表（`registry_service.rs`）、无特权 `service_client` 发现并调用持久服务、KV → 独立审计三层同步 RPC 及在途服务死亡恢复。
- **冻结 ABI 与防漂移校验（G7）**：`ABI_VERSION = 0x0001_0000`（49 个系统调用、9 个错误码、22 个权限位、128B `AccountingInfo`），完整逐调用×逐错误契约见 [ABI_MATRIX.md](docs/ABI_MATRIX.md)，全量 `unsafe` 与锁序审计见 [UNSAFE_AUDIT.md](docs/UNSAFE_AUDIT.md)，每次回归前由 `scripts/check-abi.py` 自动校验。

## 快速开始

依赖：Rust `1.85.1`（带 `riscv64gc-unknown-none-elf` target）、`rust-lld` / `ld.lld`、`llvm-objcopy` / `riscv64-linux-gnu-objcopy`、`qemu-system-riscv64`（支持 Linux 与 Windows Git Bash）。内核构建零 Cargo/crates.io/libc 依赖。

```sh
source scripts/aista-env.sh               # 自动发现固定工具链、LLD/objcopy 与 QEMU

bash scripts/regression.sh smoke          # ABI 检查 + 干净构建 + QEMU -smp 1/2/4 完整回归
bash scripts/regression.sh stress         # 8 轮独立 -smp 4 并发压力回归
bash scripts/regression.sh bench          # 启动至关机墙钟基线
bash scripts/regression.sh bench-ipc      # U-mode 系统调用与并行 RPC 扩展性基准
bash scripts/regression.sh all            # smoke + stress + bench

# 独立专项验证套件（全部支持 -smp 1/2/4）
QEMU_SMP_LIST="1 2 4" bash kernel/test-fault.sh    # 6 点确定性故障注入 + 零泄漏校验
QEMU_SMP_LIST="4 4"   bash kernel/test-migrate.sh  # 4 核强制 IPI 迁移并发 PROTECT/UNMAP shootdown
QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh   # 4 核合法变更 SMP Fuzzer + 混沌风暴 + 世代句柄压测
QEMU_SMP_LIST="1 2 4" bash kernel/test-uart-rx.sh  # 真实 16550 串口 RX 中断与 WFI 唤醒
QEMU_SMP_LIST="1 2 4" bash kernel/test-virtio.sh   # 纯 U-mode VirtIO-BLK DMA 块设备读写校验
```

## 已验证结果摘要（QEMU 9.2.4 + rustc 1.85.1，全量 0 编译告警）

- **全量回归与专项套件**：
  - `scripts/check-abi.py`：`ABI_CHECK_OK version=0x0001_0000 syscalls=49 numbers=1..50 dispatch=49 errors=9 rights=22`
  - `scripts/regression.sh all`：`QEMU_SMOKE_OK harts=[1 2 4]`（`exited=643 faulted=5 killed=9 bad=4`，其中 faulted/killed/bad 均为预期负例）、`AISTA_STRESS_OK runs=8 harts=4`、boot 墙钟中位 `1559 ms`（含 643 任务完整验收）。
  - 全部 5 个独立专项套件通过：`FAULT_SUITE_OK harts=[1 2 4]`、`MIGRATE_SUITE_OK harts=[4 4]`、`RANDOM_SUITE_OK harts=[1 2 4]`、`UART_RX_SUITE_OK harts=[1 2 4]`、`VIRTIO_SUITE_OK harts=[1 2 4]`。
  - 历史宿主模型 `cargo test --offline --features std --lib`：`6 passed; 0 failed`（E1 参考，独立于裸机内核证据）。
- **SMP 并发扩展性前后实测**（同机同 QEMU 9.2.4，10 MHz 虚拟时基，3 次中位）：
  - `-smp 4` 同步 `call_reply` 延迟：1,116 ticks → **245–406 ticks**（**2.75×–4.56×** 降低）。
  - `-smp 4` 4 对独立并行 RPC 吞吐：8,867 calls/s → **37,403–46,529 calls/s**（峰值 **51,858**，**4.22×–5.25×** 提升；相对单对扩展 **2.39×**）。
  - 随核数扩展（`-smp 1 → 2 → 4`，4 对并行）：优化前单锁退化 `11.99k → 9.50k → 8.87k`（-26%）；v1.0.0 单调正向扩展 `24.41k → 28.83k → 37.40k` calls/s（+53%，锁拆分峰值达 `46.53k`）。详查 [ipc-before-v1-scalability.txt](docs/evidence/perf/ipc-before-v1-scalability.txt)、[ipc-after-v1-scalability.md](docs/evidence/perf/ipc-after-v1-scalability.md)、[ipc-v1-final.md](docs/evidence/perf/ipc-v1-final.md)。

## 仓库结构与真相来源

| 路径 | 说明 |
|---|---|
| `kernel/abi.rs` | 冻结 ABI 单一事实来源（`ABI_VERSION = 0x0001_0000`）。 |
| `kernel/arch/riscv64/` | RV64 架构 HAL（CSR、Sv39、PLIC、SBI、Trap、控制台锁）。 |
| `kernel/sync.rs` | `TicketLock`（含 TLB shootdown 服务）与 `PerHartRwLock`。 |
| `kernel/memory.rs` | Sv39 页表、W^X、空中间页表回收、帧引用/捐赠池、逐页用户拷贝。 |
| `kernel/objects/` | 模块化对象与能力子系统（`capability`/`ipc`/`notify`/`space`/`task`/`untyped`/`syscall`）。 |
| `kernel/main.rs` | SMP 启动、无锁/读锁快路径、调度器、WFI 空闲与同步 TLB 代际。 |
| `kernel/users/` | `aista_sdk.rs`、纯 U-mode ELF64 加载器、UART/VirtIO-BLK 驱动、内存/注册表/共享环/KV/审计服务及验收套件。 |
| `docs/MICROKERNEL.md` | 微内核架构、对象状态机 Mermaid 图与系统调用总览。 |
| `docs/ABI_MATRIX.md` | v1.0.0 逐调用×逐错误完整契约与 `AccountingInfo` 字节布局。 |
| `docs/UNSAFE_AUDIT.md` | 内核 `unsafe` 块不变量与锁序全量审计。 |
| `docs/SDK_GUIDE.md` | 用户态 SDK 与系统服务开发指南。 |
| `docs/REQUIREMENTS.md` | R-01…R-29 与 G0–G7 需求追踪表。 |
| `docs/RELEASE_AUDIT.md` | QEMU v1.0.0 验收审计签收报告。 |
| `docs/IMPLEMENTATION_LOG.md` | 历次研发增量、问题定位与实跑日志。 |
| `docs/adr/` | 架构决策记录（含 ADR-0020…0023）。 |
| `scripts/` | 统一环境探测、`check-abi.py`、回归与基准脚本。 |
| `src/`, `Cargo.toml`, `docs/DESIGN.md` | **历史宿主模型（E1）**：早期能力/消息实验，不计入裸机内核证据。 |

## 诚实边界（v2.0 规划）

- **真实硬件验证（E3）**：当前全部裸机运行证据来自 QEMU RV64 `virt`（E2），不含物理 RISC-V 开发板实测性能、真实片上 IOMMU 或物理外设验证。
- **机械化形式证明**：已提供完整对象状态机图、锁序论证、6 点故障注入、4 核合法变更 fuzzer 与 `unsafe` 审计表，未进行 Coq/Isabelle/Verus 机器证明。
- **静态内核池上限**：TCB、每 hart 16 KiB 陷阱栈等固定静态结构仍存在编译期上限（经 `kernel_static_bytes` 显式记账），动态无界内核栈与多架构移植留待 v2.0。
