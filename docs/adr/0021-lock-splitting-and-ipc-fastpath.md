# ADR-0021：每核零竞争读写锁、每对象细粒度锁与同核直通 IPC 快路径

- 状态：已接受并实跑验证（v1.0.0，2026-12-29）
- 适用：G6（R-18、R-24、R-25）、G4（ADR-0005 WFI 空闲）

## 背景

提交 `dda23fb` 的并行 RPC 基准（`BENCH_PARALLEL`）实测证实：在单把全局 `KERNEL_LOCK` 与逐字节页表遍历拷贝下，4 对独立客户端/服务端在 QEMU `-smp 4` 上的聚合吞吐几乎与单对持平（仅 1.10×），甚至低于 `-smp 1`，因为多核 IPC 全部串行化且空闲核自旋争抢全局锁。

## 决定

1. **引入 `PerHartRwLock`（`kernel/sync.rs`）**：每核独占 64 字节对齐读者计数槽，配合 `SeqCst` Dekker 屏障与写者 FIFO `TicketLock` 互斥。生命周期/内存/撤销/创建/销毁/杀死等结构性操作持 `write_lock(hart)`；并发 IPC（`CALL`/`RECV_REPLY`/`REPLY`/`SEND`/`RECV`/`NB_RECV`）、通知（`SIGNAL`/`WAIT*`/`POLL`）、`YIELD`、定时器/IPI 与 `LOG` 持 `read_lock(hart)`。
2. **每对象独立锁与无锁 Reply 位图**：为端点（`EP_LOCKS`）、通知（`NOTIFY_LOCKS`）、回复（`REPLY_LOCKS`）拆分独立 `TicketLock`，并用 64 位原子位图 `REPLY_USED_MASK` 无锁分配 Reply 槽；锁层级严格固定为 `KERNEL_RW → 单对象锁 → SCHED_LOCK → CONSOLE_LOCK`。
3. **同核直通 IPC Handoff 与页级用户拷贝**：`fast_sys_call` 在接收者已阻塞于 `RECV_REPLY` 且允许在本核运行时直接切换 `HART_CURRENT`/`satp` 交付目标任务；`memory.rs` 改为按页验证与 `copy_nonoverlapping`，每 32 字节消息从 64 次页表遍历降至 2 次。
4. **空闲核低竞争等待与真实 WFI 休眠**：空闲核仅读取 `HART_READY_MASK[hart]` 与 `TLB_GENERATION`（零锁争抢）；当全系统静默且存在外部 PLIC 中断等待者时，空闲核登记 `WFI_IDLE_MASK` 并执行硬件 `wfi` 指令（`sstatus.SIE=0`、`sie=SSIE|STIE|SEIE`），由硬件外部中断或定向 IPI 即时唤醒。
5. **异常回退不变式**：读锁快路径在弹出对端前预检对端用户缓冲与槽状态，任意会触发 `finish_task_locked` 的故障路径无副作用回退 `FastResult::Fallback` 交由 `write_lock` 慢路径处理；所有阻塞路径在释放对象锁前调用 `sched_park_current`，消除远端提前唤醒竞态。

## 实测证据（同台主机，xPack QEMU 9.2.4）

- `-smp 4` 3 次中位数对比（`docs/evidence/perf/ipc-before-v1-scalability.txt` vs `ipc-after-v1-scalability.md`）：
  - `call_reply` 中位延迟：**1,116 → 245 ticks**（4.56× 提速），吞吐 **8,347 → 34,335 calls/s**（4.11×）。
  - `BENCH_PARALLEL` 4 对独立 RPC 聚合吞吐：**8,867 → 46,529 calls/s**（峰值 **51,858 calls/s**，**5.25×** 提升，相对单对达到 **2.06×** 真实并行扩展；`-smp 1→2→4` 四对吞吐从 26.5k 扩展至 43.4k / 46.5k–51.9k calls/s）。
- 全部回归、压力、故障注入、强制迁移、4 核合法变更 Fuzzer 与外部 UART RX 套件均在 `-smp 1/2/4` 通过。
