# aistaCore

aistaCore 是一个可在 QEMU RISC-V 64 `virt` 上启动的 **SMP Rust 微内核（机制内核，最多 4 个 hart）**。内核只提供地址空间、物理帧、任务/抢占调度、同步端点、通知、中断委托和可撤销能力；程序加载、内存布局和启动策略在 U-mode 的 `init` 中实现，验收套件位于 `kernel/tests/`。它不兼容 Linux/POSIX，未做形式化验证，也不是面向多租户生产的加固内核。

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

本工作区已用 rustc 1.85.1、QEMU 8.2.2 / OpenSBI 1.3 通过 `kernel/test-qemu.sh`：输出末尾为 `QEMU_SMOKE_OK harts=[1 2 4]`，退出码 0。单次启动的核心串口输出（`-smp 4`，输出行保持整行原子，但不同 hart 之间的行顺序可能变化）：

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
init: page table reclaim passed
init: irq delegation bookkeeping passed
init: security invariants passed
init: all checks passed
aista: exit task=0 code=0
AISTA_DONE exited=607 faulted=2 killed=2 bad=0 harts_used=4 status=0
```

`faulted=2` 与 `killed=2` 是验收程序故意制造的故障与终止用例统计；普通子任务（如以退出码 42 结束的 child）的非零退出只作为任务状态传递，不计入系统失败。`bad` 只统计初始任务（init）的非零退出，成功验收最终为 `bad=0 status=0`。脚本在 `-smp ≥ 2` 时还要求至少 2 个 hart 真正执行过用户任务。

## 内核保留的机制

| 机制 | 实现 |
|---|---|
| SMP 启动与执行 | 引导 hart 清 BSS；通过 SBI HSM 启动其余 hart，成功返回才计入上线数。每个 hart 有独立 16 KiB 陷阱栈、`sscratch`、`HART_CURRENT` 与定时器。统一启动屏障后所有 hart 竞争领取就绪任务。 |
| 地址空间与帧 | Sv39 每任务独立根页表；`SYS_AS_CREATE`、`SYS_FRAME_ALLOC`、`SYS_MAP/UNMAP/PROTECT` 对象化内存管理。物理帧引用计数，最后一个引用释放即回收；页表页随地址空间销毁，`SYS_UNMAP` 也会立即归还因此变空的上级页表页和 AS 独占的裸页。强制 W^X：禁止 RWX 映射，帧映射为可执行后禁止 `SYS_FRAME_WRITE` 修改；销毁当前 AS 前先切回内核页表。用户范围校验与拷贝按页段进行，锁持有时间与拷贝长度无关。 |
| 内核/用户边界 | 所有用户指针由内核显式遍历页表校验并按字节复制；U 页在 S-mode 不启用 SUM。用户装载自己的镜像（代码 RX、栈 RW），内核不解析 ELF、不定义程序布局。 |
| 抢占调度与任务生命周期 | 10 ms S-timer 轮转 + 软件 IPI 抢占/停止核；最多 16 个任务槽。`TASK_CREATE/START/WAIT/KILL` 支持 Created/Ready/Running/Blocked/Dead(zombie)，退出状态和故障原因可被父任务等待。运行中目标被 kill 后若恰好在同一次系统调用里转入阻塞或让出，陷阱入口会立即结束它，kill 不会丢失。 |
| 同步 IPC 与通知 | 最多 32 个端点，每端点 2 条缓冲消息、每条 32 字节；发送/接收阻塞、FIFO 发送者提升、非阻塞接收。最多 32 个通知对象，64 位 word + 等待队列；`SYS_NOTIFY_WAIT` 可原子等待并清除位。 |
| 能力系统 | 每任务 64 格能力表；初始任务槽 0 是不可删除、不可派生、不可跨任务授予的 root authority。端点、AS、帧、任务、通知、中断均有带类型、代际、权限的能力；`DERIVE/GRANT` 只能降权；`CAP_DELETE` 引用计数回收；`REVOKE` 沿原始来源戳递归撤销活后代但保留调用 capability。 |
| 外部中断委托 | `SYS_IRQ_CREATE` 把 PLIC source 绑定到通知对象，外部中断 claim/disable/complete 后以位图 signal；`SYS_NOTIFY_ACK` 由拥有 WAIT 权限的用户驱动重新使能，实现内核中断入口与用户驱动分离。陷阱入口会清空 `sstatus.SIE`，所以空闲 hart 在自旋中轮询 PLIC claim 寄存器投递中断，否则全部任务阻塞时委托中断永远无法送达。 |
| 收尾 | 最后一个可运行任务离开后，由持锁 hart 汇总退出/故障/杀死计数；有阻塞任务则报告 `AISTA_DEADLOCK`，否则经 SBI 关机。 |

内核主动**不包含**：文件系统、网络、ELF 解析、用户态驱动、进程管理器、服务策略、shell、性能优化/缓存、无锁算法或用户态地址空间预留策略。用户 `init` 只负责启动策略、载入镜像和验收；内核仅嵌入初始 `init` 镜像。

关键文件：
- [kernel/abi.rs](kernel/abi.rs)：ABI v2
- [kernel/main.rs](kernel/main.rs)：启动、SMP、陷阱、调度、控制台锁
- [kernel/memory.rs](kernel/memory.rs)：物理帧与 Sv39 页表
- [kernel/sync.rs](kernel/sync.rs)：FIFO ticket 自旋锁与锁顺序
- `kernel/objects/`：按机制拆分的内核对象模块（能力、任务、IPC、通知、IRQ、地址空间、系统调用分发）
- [kernel/users/init.rs](kernel/users/init.rs)：极简 U-mode 初始任务
- `kernel/tests/`：U-mode 验收套件与测试镜像

## 已知边界

- 固定资源上限，无用户态动态扩容；任务、能力、IPC 与内存对象仍由核心自旋锁保护，控制台输出使用独立锁并在锁外进行，处于真实并行但非可扩展多核。系统调用全程在 S-mode 关中断下执行。
- 单核 128 MiB `virt` 配置，最多 4 个 hart；用户态驱动、消息路由与策略未实现。
- W^X 是逐映射强制的：同一帧可在两个 AS 中分别以 RW 和 RX 映射，`PAGE_EXEC_MAPS` 只拦截内核中转的 `SYS_FRAME_WRITE`，不拦截经 RW 映射的直接写。
- `trap_restore` 写入固定 `sstatus`，U-mode 的 `sstatus.FS` 恒为 0，使用浮点指令会以非法指令故障结束；引导镜像整段按 RX 映射，其 `.data/.bss` 在 U-mode 只读。
- 中断委托测试验证 PLIC 绑定、使能/关闭与重复绑定拒绝，不等价于完整设备驱动或生产级中断子系统验收。
- `src/` 与 `docs/DESIGN.md` 是原有的宿主内消息端点状态机库和历史设计文档，与裸机 `kernel/` 独立；原有验证命令仍为 `cargo test --offline --features std --lib`、`cargo clippy --offline --all-targets --all-features -- -D warnings`、`cargo check --offline --no-default-features`。
