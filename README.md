# aistaCore

aistaCore 是一个可在 QEMU RISC-V 64 `virt` 上启动的 **SMP Rust 微内核（机制内核，最多 4 个 hart）**。内核只提供地址空间、物理帧、任务/抢占调度、同步端点、通知、中断委托和可撤销能力；程序加载、内存布局、启动策略与验收测试都在 U-mode 的 `init` 中实现。它不兼容 Linux/POSIX，未做形式化验证，也不是面向多租户生产的加固内核。

详细设计、ABI 与验证范围见 [docs/MICROKERNEL.md](docs/MICROKERNEL.md)。

## 构建与验收

依赖：带 `riscv64gc-unknown-none-elf` core 库的 `rustc`、`ld.lld`、`riscv64-linux-gnu-objcopy`、`qemu-system-riscv64`。不需要 Cargo、crates.io 或 libc/libstd。

```sh
# 编译内核和六个 U-mode 镜像：init、echo、probe、child、waiter、spinner
bash kernel/build-standalone.sh

# 构建并在 QEMU 上依次验证 -smp 1、2、4
bash kernel/test-qemu.sh

# 只验证指定核数（1..4）
QEMU_SMP_LIST=4 bash kernel/test-qemu.sh

# 若 rustc 的 RV64 core 库不在默认位置，可指定独立工具链/sysroot
RUSTC=/tmp/aista-rust-1.85.1-x86/tool/bin/rustc \
AISTA_NONE_SYSROOT="$PWD/vendor/rust-std-1.85.1" bash kernel/test-qemu.sh
```

本工作区已用 rustc 1.85.1、QEMU 8.2.2 / OpenSBI 1.3 通过 `kernel/test-qemu.sh`：输出末尾为 `QEMU_SMOKE_OK harts=[1 2 4]`，退出码 0。单次启动的核心串口输出（`-smp 4`，日志可能因多 hart 并发在系统调用边界交错）：

```text
aistaCore: microkernel mechanisms only (SMP)
aista: harts online=4
init: running on hart 0
init: user mode online
init: capability rights enforced
init: invalid pointers rejected
aista: fault task=1 cause=13 stval=0x80200000 sepc=0x40000058
aista: fault task=2 cause=15 stval=0x40000000 sepc=0x40000088
init: echo replies verified
init: capability revoke tree passed
init: preemption pair passed
init: fault isolation and zombie status passed
init: child exit and wait passed
init: blocked task kill passed
init: running task kill passed
init: notifications passed
init: cross-task revoke passed
init: memory, frames and task lifecycle reclaim passed
init: irq delegation bookkeeping passed
init: all checks passed
aista: exit task=0 code=0
AISTA_DONE exited=607 faulted=2 killed=2 bad=1 harts_used=4 status=2
```

`faulted=2`、`killed=2` 和 `bad=1` 是验收程序故意制造的三类非正常结束：两个故障探针、两个被终止的任务，以及以退出码 42 结束的 child（用于检查正常退出码传递）。它们不影响 `init: all checks passed` 与 `exit task=0 code=0`；`status` 只是全系统非零退出汇总。脚本在 `-smp ≥ 2` 时还要求至少 2 个 hart 真正执行过用户任务。

## 内核保留的机制

| 机制 | 实现 |
|---|---|
| SMP 启动与执行 | 引导 hart 清 BSS；通过 SBI HSM 启动其余 hart，成功返回才计入上线数。每个 hart 有独立 16 KiB 陷阱栈、`sscratch`、`HART_CURRENT` 与定时器。统一启动屏障后所有 hart 竞争领取就绪任务。 |
| 地址空间与帧 | Sv39 每任务独立根页表；`SYS_AS_CREATE`、`SYS_FRAME_ALLOC`、`SYS_MAP/UNMAP/PROTECT` 对象化内存管理。物理帧引用计数，最后一个引用释放即回收；页表页随地址空间销毁。 |
| 内核/用户边界 | 所有用户指针由内核显式遍历页表校验并按字节复制；U 页在 S-mode 不启用 SUM。用户装载自己的镜像（代码 RX、栈 RW），内核不解析 ELF、不定义程序布局。 |
| 抢占调度与任务生命周期 | 10 ms S-timer 轮转 + 软件 IPI 抢占/停止核；最多 16 个任务槽。`TASK_CREATE/START/WAIT/KILL` 支持 Created/Ready/Running/Blocked/Dead(zombie)，退出状态和故障原因可被父任务等待。 |
| 同步 IPC 与通知 | 最多 32 个端点，每端点 2 条缓冲消息、每条 32 字节；发送/接收阻塞、FIFO 发送者提升、非阻塞接收。最多 32 个通知对象，64 位 word + 等待队列；`SYS_NOTIFY_WAIT` 可原子等待并清除位。 |
| 能力系统 | 每任务 64 格能力表；每任务槽 0 是唯一不可删除的 root authority。端点、AS、帧、任务、通知、中断均有带类型、代际、权限的能力；`DERIVE/GRANT` 只能降权；`CAP_DELETE` 引用计数回收；`REVOKE` 沿原始来源戳递归撤销活后代但保留调用 capability。 |
| 外部中断委托 | `SYS_IRQ_CREATE` 把 PLIC source 绑定到通知对象，外部中断 claim/disable/complete 后以位图 signal；`SYS_NOTIFY_ACK` 由拥有 WAIT 权限的用户驱动重新使能，实现内核中断入口与用户驱动分离。 |
| 收尾 | 最后一个可运行任务离开后，由持锁 hart 汇总退出/故障/杀死计数；有阻塞任务则报告 `AISTA_DEADLOCK`，否则经 SBI 关机。 |

内核主动**不包含**：文件系统、网络、ELF 解析、用户态驱动、进程管理器、服务策略、shell、性能优化/缓存、无锁算法或用户态地址空间预留策略。用户 `init` 只负责启动策略、载入镜像和验收；内核仅嵌入初始 `init` 镜像。

关键文件：[kernel/abi.rs](kernel/abi.rs)（ABI v2）、[kernel/main.rs](kernel/main.rs)（启动/SMP/陷阱/调度）、[kernel/memory.rs](kernel/memory.rs)（帧与 Sv39）、[kernel/objects.rs](kernel/objects.rs)（能力/对象/系统调用）、[kernel/users/init.rs](kernel/users/init.rs)（U-mode 启动器与验收）。

## 已知边界

- 固定资源上限，无用户态动态扩容；所有内核共享状态仍由一把自旋锁保护，处于真实并行但非可扩展多核。
- 单核 128 MiB `virt` 配置，最多 4 个 hart；用户态驱动、消息路由与策略未实现。
- 中断委托测试验证 PLIC 绑定、使能/关闭与重复绑定拒绝，不等价于完整设备驱动或生产级中断子系统验收。
- `src/` 与 `docs/DESIGN.md` 是原有的宿主内消息端点状态机库和历史设计文档，与裸机 `kernel/` 独立；原有验证命令仍为 `cargo test --offline --features std --lib`、`cargo clippy --offline --all-targets --all-features -- -D warnings`、`cargo check --offline --no-default-features`。
