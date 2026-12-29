# aistaCore 内核 `unsafe` 安全边界审计（R-04）

本文对 `kernel/` 下全部 `unsafe` 边界按模块逐项盘点其安全不变量、锁前提条件与内存序依据。本审计对应 v1.0.0 代码树（架构 HAL 与对象子系统已模块化分离，未宣称已完成形式化机器证明或 Miri 全裸机运行）。

## 1. 锁层级与并发不变量（`kernel/sync.rs`）

全部内核可变共享状态遵循严格全序锁层级，杜绝循环等待死锁：

1. **`KERNEL_RW`（`PerHartRwLock`）**：
   - `read_lock(hart)`：仅写本核独立 64B 缓存行 `readers[hart] = 1`（`SeqCst`），随后检查 `writer_active`（`SeqCst`）。若存在写者，立即退避归零并循环调用 `service_tlb_pending(hart)`。
   - `write_lock(hart)`：先获取 FIFO `TicketLock`，再发布 `writer_active = true`（`SeqCst`），等待全部其他核 `readers[h] == 0`（`Acquire`），等待期间持续调用 `service_tlb_pending(hart)`。
   - **Dekker 互斥不变量**：读路径与写路径均在发布自身标志后使用 `SeqCst` 读取对方标志，不可能出现写者进入临界区而仍有读者活跃的情况。
2. **每对象锁（`EP_LOCKS[ep]`、`NOTIFY_LOCKS[n]`、`REPLY_LOCKS[r]`）**：
   - 仅在持有 `KERNEL_RW.read_lock(hart)` 时获取，且单次快路径**至多持有 1 把**每对象锁；持有 `write_lock` 时独占全部对象表，无需再取对象锁。
   - 任务状态与持有锁一一对应：
     - `Running`：归当前执行核独占
     - `Ready`：归 `SCHED_LOCK` 独占
     - `BlockedSend(ep)` / `BlockedRecv(ep)`：归 `EP_LOCKS[ep]`（或 `write_lock`）独占
     - `BlockedNotify(n)`：归 `NOTIFY_LOCKS[n]`（或 `write_lock`）独占
     - `BlockedReply(r)`：归 `REPLY_LOCKS[r]`（或 `write_lock`）独占
     - `Created` / `BlockedWait` / `Dead` / `Unused`：归 `write_lock` 独占
3. **`SCHED_LOCK`（`TicketLock`）**：仅保护 `HART_CURRENT`、`HART_USED`、`SCAN_CURSOR` 及 `READY_MASK`/`RUNNING_MASK`/`HART_READY_MASK` 的协同更新；从不反向获取 `KERNEL_RW` 或任何对象锁。
4. **`CONSOLE_LOCK`（`arch::riscv64::sbi`）**：严格叶锁，仅包裹 OpenSBI 字符输出；`SYS_LOG` 在 `read_lock` 内复制到内核栈后先解锁再取 `CONSOLE_LOCK`。

## 2. 按模块 `unsafe` 清单与前提条件

| 模块 | `unsafe` 操作类型 | 前提条件与安全不变量 |
|---|---|---|
| `kernel/arch/riscv64/trap.rs` | `_start` / `secondary_entry` / `trap_vector` / `trap_restore` / `enter_first` 汇编；`HART_STACKS` 定位；CSR 读写（`stvec`/`sscratch`/`sie`/`sip`/`tp`/`wfi`） | 每 hart 16 KiB 对齐陷阱栈（编译期 `assert!` 与汇编偏移 16384/288 同步）；`sstatus` 返回 U-mode 时强制清 `SIE`/`SPP`/`SUM`、置 `SPIE=1` 并保留 `UXL=2`；`sstatus.SIE=0` 保证 S-mode 陷阱绝不嵌套。 |
| `kernel/arch/riscv64/sbi.rs` | `sbi_call` 内联 `ecall` | 仅传标量寄存器值，遵守 SBI v2 约定；控制台输出由 `ConsoleGuard` 串行化。 |
| `kernel/arch/riscv64/plic.rs` | `read_volatile`/`write_volatile` 访问 PLIC MMIO (`0x0c00_0000`) | 所有页表（`KERNEL_ROOT` 与每个用户 root 的 `l1[96..97]`）均将 PLIC 窗口恒等映射为 S-only；源号校验 `1..=1023`；仅在 `write_lock` 或启动路径调用。 |
| `kernel/arch/riscv64/mmu.rs` | `read_pte`/`write_pte`、`switch_address_space`、`current_satp_root`、`flush_local_tlb`、`fence_rw`/`fence_i`、`read_time` | `switch_address_space` 仅切换至已初始化且含内核恒等映射的 Sv39 根页表并紧跟 `sfence.vma`；销毁地址空间前若 `current_satp_root() == root` 必先切回 `kernel_root()`。 |
| `kernel/memory.rs` | 物理页池 `ARENA` 与位图 `PAGE_*`/`FRAME_BANK`/`PT_PAGES_USED`；`copy_from_user`/`copy_to_user`/`copy_from_user_to_pa` | 页池与页表写操作仅在 `KERNEL_RW.write_lock` 下发生；用户复制在 `read_lock` 或 `write_lock` 下发生（页表不可变），先页级验证全部 `[ptr, ptr+len)` 的 `PTE_U` 与 `R/W` 权限后再按页 `copy_nonoverlapping`；回滚先清零父 PTE 再释放页表页；`unmap_user` 延迟至同步 TLB shootdown 完成后再释放空页表与帧引用。 |
| `kernel/objects/mod.rs` | 静态对象池原始指针访问（`task_ptr`/`endpoint_ptr` 等）、侵入式双向等待队列 `wq_*`、引用计数 `obj_ref_inc`/`obj_ref_dec` | 全部下标先经边界或对象存活/世代检查；`write_lock` 下独占访问；`read_lock` 下每个对象字段由对应 `EP_LOCKS`/`NOTIFY_LOCKS`/`REPLY_LOCKS` 保护；`REPLY_USED_MASK` 以 `AcqRel` CAS 保证 Reply 槽分配互斥。 |
| `kernel/objects/capability.rs` | `CAP_STAMPS` 读写、`encode_handle`/`decode_handle`、`cap_alloc_*`/`cap_remove_locked`/`sys_revoke` | `decode_handle` 强制检查槽边界 `<64`、保留位 `0xff00==0` 及 `stamp` 精确匹配；非首次槽拒绝无标签句柄；删除根 authority 被显式拒绝。 |
| `kernel/objects/ipc.rs` / `notify.rs` | 并发快路径 `fast_sys_*` 与写锁慢路径 `sys_*` | 读锁快路径在弹出对端任务前先预校验对端用户缓冲与目的能力槽，任何可能触发 `finish_task_locked` 的错误均无副作用回退 `FastResult::Fallback` 交由 `write_lock` 处理；所有阻塞路径均在释放对象锁**之前**调用 `sched_park_current` 防止唤醒竞态。 |
| `kernel/objects/space.rs` / `untyped.rs` | Sv39 映射、MMIO 窗口边界、DMA 地址查询、Untyped 连续页与 slab 引用 | MMIO 仅允许 `0x1000_0000..0x4000_0000` 对齐且 `1..=8` 页，标记 `PTE_IO` 绝不进入帧回收；`SYS_FRAME_DMA_ADDR` 强制双检 `RIGHT_DMA` 与帧 `R\|W`；Untyped slab 页通过 `slab_ref_inc`/`slab_ref_dec` 严格平衡计数。 |
| `kernel/main.rs` | `trap_handler` 帧指针读写、`HART_CURRENT`/`HART_USED`、同步 TLB shootdown | `TLB_GENERATION` 以 `AcqRel` 递增，目标核执行 `sfence.vma` 后 `Release` 写 `TLB_ACK[hart]`，发起核 `Acquire` 等待全在线核确认；所有自旋锁等待循环及空闲循环均调用 `service_tlb_pending(hart)`。 |

## 3. 已知边界（诚实声明）

- 内核对象池与页池仍以模块级 `static mut` 配合显式锁不变量（而非 Rust 类型系统 `Mutex<T>` 包装全部数组）实现，因此静态借用检查器不能自动证明锁纪律；锁正确性依赖上述严格分层、代码审查以及 4 核合法变更并发 Fuzzer、强制 IPI 迁移测试和 6 点确定性故障注入矩阵的实跑证据。
- 用户态 U-mode 驱动（`uart_*`、`virtio_blk_driver`）与零拷贝共享内存（`ring_*`、`blob_*`）中的 `unsafe` 严格限定在硬件 MMIO 寄存器 `read_volatile`/`write_volatile` 与用户态映射地址访问，隔离边界由硬件 Sv39 页表强制执行。
