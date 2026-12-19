# aistaCore RV64 微内核：设计与实现

本文描述 `kernel/` 中可启动的 aistaCore 0.3 机制内核。它在 QEMU `riscv64 virt` 上由 OpenSBI 以 S-mode 引导，最多使用 4 个 hart，提供 Sv39 地址空间、物理帧、任务与抢占调度、同步 IPC、通知、外部中断委托及可撤销能力。内核代码按机制拆分为 `main.rs`、`memory.rs`、`sync.rs` 和 `objects/` 子模块，共约 3000 行 `#![no_std]` Rust，外加 ABI、陷阱汇编与构建脚本，无分配器、无 libc、无外部 crate。

### 源码结构与状态归属

| 模块 | 职责 | 自有状态 |
|---|---|---|
| `main.rs` | 启动、SMP、陷阱、抢占调度、内核日志 | `KERNEL_LOCK`、`CONSOLE_LOCK`、每 hart 调度/陷阱状态 |
| `memory.rs` | 物理帧分配、引用计数、Sv39 页表、用户拷贝 | 物理页池 `ARENA`、PTE 元数据、内核根页表 |
| `sync.rs` | FIFO ticket 自旋锁与锁顺序约定 | 无全局对象状态 |
| `objects/mod.rs` | 共享对象类型、对象引用计数 | 通用对象代际/类型定义 |
| `objects/capability.rs` | 能力表、派生、授予、删除、级联撤销 | `CAP_STAMPS` 与能力查找/更新逻辑 |
| `objects/task.rs` | 任务表、等待队列、生命周期、任务系统调用 | `TASKS`、`STATS_*`、等待链表 |
| `objects/ipc.rs` | 端点邮箱与同步收发 | `ENDPOINTS` |
| `objects/notify.rs` | 通知位图与等待唤醒 | `NOTIFICATIONS` |
| `objects/irq.rs` | PLIC claim/complete 与中断委托 | PLIC 寄存器访问例程 |
| `objects/space.rs` | 地址空间对象、帧/映射系统调用 | `ADDRESS_SPACES` 对象元数据 |
| `objects/syscall.rs` | 系统调用分发与日志系统调用 | 无独立对象状态 |
| `tests/acceptance.rs` | U-mode 验收与测试策略 | 仅运行于 U-mode，不进入内核 TCB |
| `tests/users/` | 验收用用户镜像 | U-mode 测试负载 |

上述模块的共享状态仍由 `KERNEL_LOCK` 串行化；后续若要继续拆分锁粒度，可按本表的状态归属逐模块引入独立锁，而不是让跨模块函数直接修改对方静态状态。

## 1. 边界：只保留不能移出内核的机制

| 留在内核 | 原因 |
|---|---|
| 物理帧分配/回收、Sv39 页表、用户指针校验与复制 | 只有 S-mode 能安全地变更页表并强制隔离 |
| 陷阱/中断入口、每 hart 状态、上下文切换、抢占与 IPI | 需要特权 CSR 与硬件中断能力 |
| 任务状态机、TCB、等待/杀死/退出 | 需要原子地跨 hart 串行化共享内核状态 |
| 端点、通知、等待队列 | 阻塞/唤醒必须与调度和退出清理原子配合 |
| 能力表、派生/授予/删除/级联撤销 | 权限检查必须位于每次操作的必经路径 |
| PLIC claim/complete 与中断通知位投递 | 设备中断必须先从 S-mode 安全入口路由 |

以下内容**明确由 U-mode 承担**，不在内核：程序装载和内存布局选择（内核不解析 ELF、不预留用户栈地址）、启动策略、设备驱动和 PLIC ack 策略、服务发现/消息路由、进程管理器、文件系统、网络、Shell。内核只嵌入初始 `init.bin`；`init` 自己组合 AS、帧、能力并把其他五个镜像载入。

这不是可扩展的多核研究原型：任务、能力、IPC 和内存对象状态仍由核心自旋锁保护，控制台 I/O 使用独立锁；用户任务在锁外并行；调度、回收和撤销正确性优先于吞吐。

## 2. 启动、内存与 SMP

`_start` 在引导 hart 上设置 16 KiB 内核栈、清零 `.bss`、调用 `kmain(boot_hart)`。OpenSBI 可以把任意物理 hart 作为引导 hart；内核不假定它是 0，而是把 `boot_hart` 记录为唯一 bootstrap hart，安装它的 `stvec/sscratch/sie`，打印 `aistaCore: microkernel mechanisms only (SMP)`，装载 `init` 的 AS 与 TCB，然后对除 `boot_hart` 外的 `h=0..MAX_HARTS-1` 调用 SBI HSM `hart_start`；返回 0 才计入 `expected`，不存在的 hart 被跳过。次级 hart 从 `secondary_entry` 进入 `secondary_main`：初始化本 hart 陷阱环境、递增 `ONLINE_MASK/ONLINE_COUNT`、开定时器，并等待 `BOOT_RELEASE`。引导 hart 等到 `ONLINE_COUNT == expected`，打印 `aista: harts online=N`，开定时器、切换到初始 AS、释放启动屏障，然后各 hart 竞争领取就绪任务。

每个 hart 有独立 16 KiB 陷阱栈、`sscratch`、`HART_CURRENT[hart]`、`HART_USED[hart]` 与 S-timer（约每 10 ms 触发一次）。物理 hart id 假定在 `0..MAX_HARTS-1`。`HART_USED` 只记录实际进入过 U-mode 的 hart，收尾打印 `harts_used`。

### 地址空间

- 内核静态 `KERNEL_ROOT` 只映射两个 S-only 1 GiB 恒等叶：`root[0]` 覆盖 `0x00000000–0x3FFFFFFF` 低端 MMIO 窗口（PLIC、UART），R/W、无 X；`root[2]` 覆盖 `0x80000000–0xBFFFFFFF` RAM，R/W/X。两叶的 U 位均为 0，U-mode 无法访问内核与 MMIO。
- `SYS_AS_CREATE` 创建独立用户 AS：根页表包含同样的两个 S-only 恒等叶，用户区在 VPN[2]≠2 的低半区（`load_task` 使用代码 `0x40000000`、栈顶 `0x50000000`）。AS 是一个引用计数对象，最后一个引用释放时销毁全部用户页表页并递减映射帧的引用。销毁当前运行任务的 AS 前，内核先切换 `satp` 到内核根页表，避免释放正在使用的页表。
- `SYS_FRAME_ALLOC` 返回一个带代际的 Frame 能力，物理页来自静态 ARENA；`SYS_MAP/UNMAP/PROTECT` 按用户 AS 权限位操作。映射只允许用户区页对齐地址，PTE 写物理 PPN。权限位取 `PROT_READ/WRITE/EXEC`；映射时请求权限必须是 Frame 能力权限的子集，Protect 只能单调降权。内核强制 W^X：拒绝 `WRITE|EXEC` 映射；Frame 引用计数为有界 `u32`，溢出返回错误而非 panic；记录可执行映射计数，帧映射为可执行后拒绝 `SYS_FRAME_WRITE`。`SYS_UNMAP` 在解除叶项后回收因此变空的上级页表页，并把引导镜像/栈这类由该 AS 独占的裸页一并归还 ARENA，因此反复 map/unmap 不会泄漏页表池。
- 内核启用 Sv39 并逐次切换任务的 `satp`、执行 `sfence.vma`。修改正在其他 hart 上运行的 AS 被拒绝为 `ERR_BUSY`；修改当前 AS 后刷新本地 TLB。由于每个 AS 同时只归属一个任务，迁移到其他 hart 时会重新写 `satp`。
- 内核不启用 SUM；`copy_from_user/copy_to_user` 与 `frame_write` 通过 `translate_user` 显式遍历目标 AS 页表，检查空项、非叶项、U 位与读写权限（执行映射另查 X），随后只访问校验得到的物理地址。同一页内所有字节共享同一个叶 PTE，因此范围校验与复制按页段（`page_run`）进行，使一次系统调用持锁时间与拷贝长度无关。所有内核/用户数据交换都经内核缓冲，任务间不共享同一 U 页。

## 3. 能力系统

任务启动时能力表全空；初始任务由内核在槽 0 安装唯一的 root authority cap，携带 `RIGHT_AUTH_ALL = ALLOC_AS|ALLOC_TASK|ALLOC_FRAME|ALLOC_IPC|ALLOC_IRQ`。根 cap 不可删除、不可撤销，且禁止 `DERIVE` 或 `CAP_GRANT` 派生/授予给其他槽或任务；资源只能通过持有对应 alloc 权限的 root 句柄创建，不能凭空创建或放大权限。

每枚 Cap 保存：有效位、对象种类（`ENDPOINT/FRAME/AS/TASK/NOTIFICATION/AUTHORITY`）、对象池下标、对象代际、权限位、父来源 `(parent_task, parent_slot, parent_stamp)`。`CAP_STAMPS[task][slot]` 在槽每次重用后变化，因此旧父来源不会被误认作新 cap。对象池删除时递增代际，旧句柄无法命中复用后的对象（返回 `ERR_BADF`）。

- **派生 `SYS_DERIVE(old, rights)`**：在当前任务分配新槽，权限必须为原权限的非空子集；增加权限返回 `ERR_PERM`，零或未知位返回 `ERR_INVAL`。新 cap 的来源指向当前任务和旧槽。
- **授予 `SYS_CAP_GRANT(tcb, dst, src, rights)`**：调用者持有目标任务 TCB 的 `TCTL|GRANT`，且持有 `src` 原 cap；`rights` 必须是 `src` 权限子集；`dst` 必须空闲。能力复制到目标任务的 dst 槽，并记录来源为调用者的 src 槽。
- **删除 `SYS_CAP_DELETE(handle)`**：移除当前任务的单个 cap，减少对象引用。删除 Created 任务的最后一枚 TCB cap 会清理未启动任务；Dead 任务在最后 TCB cap 删除时释放僵尸 TCB。root 与越界/空槽均拒绝。
- **撤销 `SYS_REVOKE(handle)`**：以调用者的 handle cap 为根，在全局 `(task, slot)` 图上按来源戳做传递闭包，删除其在所有任务中的活后代（包括跨任务 grant 的副本），但**保留根本身**。对象引用计数随之下降，因此撤销可释放不再被任何 cap/调度器/等待者持有的端点、帧、通知、AS 或 TCB。撤销只处理当前存活的来源戳，旧来源不会误删槽复用后的新 cap。
- 每次系统调用都重新查调用者的 cap：检查 valid、代际、对象种类与所需 `RIGHT_*`；无权限、过期或错误类型返回 `ERR_PERM/ERR_BADF`。

## 4. 对象与系统调用 ABI（v2）

调用号在 `a7`，参数在 `a0`–`a4`，返回值写 `a0`（`isize`，负数为错误）。只有一个 U→S 入口 `ecall`。错误码：`ERR_PERM=-1`、`ERR_NOENT=-3`、`ERR_BADF=-9`、`ERR_AGAIN=-11`、`ERR_NOMEM=-12`、`ERR_FAULT=-14`、`ERR_BUSY=-16`、`ERR_INVAL=-22`、`ERR_NOSYS=-38`。

| 号 | 名称 | 参数 (a0…a4) | 结果 |
|---:|---|---|---|
| 1 | `SYS_LOG` | ptr,len≤512 | 内核经 SBI 输出校验并过滤控制字符的用户字符串；每任务总量上限 8192 字节，返回 0 或错误 |
| 2 | `SYS_EXIT` | code | 记录退出状态并结束当前任务 |
| 3 | `SYS_YIELD` | — | 当前任务置 Ready 后重新调度 |
| 4 | `SYS_ENDPOINT` | auth | 分配端点，返回带 SEND\|RECV 的新 cap |
| 5 | `SYS_DERIVE` | old,rights | 同任务子集派生 |
| 7 | `SYS_SEND` | handle,ptr | 复制 32B 消息；可能阻塞 |
| 8 | `SYS_RECV` | handle,ptr | 接收或阻塞等待 |
| 9 | `SYS_NB_RECV` | handle,ptr | 非阻塞接收或 `ERR_AGAIN` |
| 10 | `SYS_HARTID` | — | 当前物理 hart id |
| 11 | `SYS_CAP_DELETE` | handle | 删除单枚 cap |
| 12 | `SYS_REVOKE` | handle | 级联撤销活后代、保留根 |
| 13 | `SYS_CAP_GRANT` | tcb,dst,src,rights | 把子集权限授予目标任务指定槽，返回目标槽 |
| 14 | `SYS_AS_CREATE` | auth | 创建空 AS，返回带 MAP\|UNMAP\|PROTECT 的 cap |
| 15 | `SYS_FRAME_ALLOC` | auth | 分配清零帧，返回带 R\|W\|X 的 cap（实际映射受 W^X 约束） |
| 16 | `SYS_FRAME_WRITE` | frame,ptr,len,off | 从用户缓冲复制 len 字节到帧偏移 off（不跨页）；可执行映射存在时返回 `ERR_BUSY` |
| 17 | `SYS_MAP` | as,frame,va,prot | 映射一页；prot 为 Frame 权限子集，拒绝 W\|X |
| 18 | `SYS_UNMAP` | as,va | 解除一页并减帧引用 |
| 19 | `SYS_PROTECT` | as,va,prot | 仅可降权；缺页或放大返回错误 |
| 20 | `SYS_TASK_CREATE` | auth,as,entry,sp,arg | 绑定独占 AS 创建 Created 任务，返回带 TCTL\|GRANT 的 TCB cap |
| 21 | `SYS_TASK_START` | tcb | Created→Ready；其他状态 `ERR_BUSY` |
| 22 | `SYS_TASK_WAIT` | tcb,out_ptr | 父任务等待并取回 8 字节退出状态；可能阻塞 |
| 23 | `SYS_TASK_KILL` | tcb | 杀死目标；运行中的目标置 kill_pending 并发送 IPI |
| 24 | `SYS_NOTIFY_CREATE` | auth | 创建通知，返回带 NOTIFY\|WAIT 的 cap |
| 25 | `SYS_NOTIFY_SIGNAL` | notif,bits | 原子 OR 到 64 位 word，唤醒一个等待者；0 位 `ERR_INVAL` |
| 26 | `SYS_NOTIFY_WAIT` | notif,out_ptr | word 非零则取出并清零；否则阻塞等待 |
| 27 | `SYS_IRQ_CREATE` | auth,irq | 绑定 PLIC source 到新通知并返回带 NOTIFY\|WAIT 的 cap |
| 28 | `SYS_NOTIFY_ACK` | notif | 仅中断型通知可重新使能源；普通通知 `ERR_INVAL` |

资源上限全部是编译期常量：`MAX_TASKS=16`、`MAX_CAPS=64`、`MAX_ENDPOINTS=32`、`MAX_NOTIFICATIONS=32`、`MAX_AS=24`、`ARENA_PAGES=512`（2 MiB）、每端点 `MSG_DEPTH=2`、`MAX_HARTS=4`、每 hart 陷阱栈 16 KiB。端点消息固定 32 字节（四个 `u64`）。没有交换、mmap 按需分配、动态扩容或多级反馈队列。

### 任务、端点与等待语义

- **任务创建**：`TASK_CREATE` 要求 AS 无归属、`entry` 已映射为 U 可执行页、`sp` 16 字节对齐且 `sp-8` 映射为 U 可写；AS 绑定给新任务并取得内部引用。调用者必须持有目标 AS 的 MAP 权限与 `ALLOC_TASK` 授权的 root。内核不读取镜像、不假设代码布局；`init` 先用 `FRAME_WRITE` 填充物理帧，再 `MAP` 为 RX/RW，最后创建任务。
- **终止与僵尸**：`TASK_WAIT` 返回 u64 状态：`STATUS_EXITED(0)` 低 32 位为退出码；`STATUS_FAULTED(1)` 低 32 位为 scause；`STATUS_KILLED(2)`。任务退出/故障/被杀时 `finish_task_locked` 清理全部等待队列成员关系、撤销自身全部 cap（包括 TCB 自引用之外的资源）、释放 AS 内部引用、唤醒等待它的父任务并释放调度器引用；父任务的 TCB cap 仍保留时形成 Dead 僵尸，可重复 `TASK_WAIT` 查询，直到 `CAP_DELETE` 回收 TCB。`TASK_KILL` 对自身返回 `ERR_INVAL`，对已 Dead 返回 0；运行中目标由 IPI 在下次陷入/中断入口立即终止，非运行目标在锁内直接清理。`TASK_WAIT` 不要求目标已启动或已退出。若 `kill_pending` 置位时目标恰好在同一次系统调用中转入阻塞或让出（此后不再有陷入机会），陷阱入口会在返回前立即结束它，避免 kill 丢失导致任务永久滞留。
- **端点**：每端点最多 2 条缓冲消息。发送优先级：有阻塞接收者则直接复制交付；邮箱未满则入邮箱；否则消息副本进入发送者 TCB 并挂入 `send_q` 阻塞。邮箱满导致接收阻塞语义已由发送队列消解。接收：邮箱非空则消费队首并把最早阻塞发送者提升进邮箱（FIFO 顺序）；非阻塞且空返回 `ERR_AGAIN`；阻塞接收挂入 `recv_q`。指针在阻塞挂起前校验，唤醒时由内核写到同一任务同一 AS 的目标地址；若写入失败，等待者以故障状态结束。退出/被杀的任务会从队列摘除，阻塞消息随 TCB 释放。
- **通知**：与端点分离，用于中断/事件。`NOTIFY_WAIT` 在 word 非零时复制整个 u64 并清零；否则挂入等待队列。`NOTIFY_SIGNAL` 把 bits OR 到 word；若存在等待者，唤醒队首并交付当前全部 bits 后清零；其他位由后续 signal 重新累积。等待者阻塞期间持有通知对象引用，故障退出时释放。

## 5. 调度、陷阱与并发

- **状态**：`Unused/Created/Ready/Running/BlockedSend/BlockedRecv/BlockedNotify/BlockedWait/Dead`。`Running` 任务必由唯一 hart 的 `HART_CURRENT` 指向；`Blocked*` 挂入相应对象队列并增加对象引用。
- **抢占式全局轮转**：`SCAN_CURSOR` 在锁内选下一个 `Ready`，改为 `Running`、记录 `HART_CURRENT/HART_USED`。S-timer 每次重装后把当前 Running 置 Ready 并让出 hart，因此纯用户死循环也会被抢占；`SYS_YIELD`、阻塞、退出与故障也是调度点。IPI 用于运行中目标被 kill 时立即打断目标 hart；非 kill 的普通 IPI/软件中断让当前任务让出。
- **空闲与关机**：hart 找不到 Ready 且 `system_quiescent_locked()` 为真时，最后一个持锁 hart 进入收尾：若尚有阻塞/未启动 Created 任务则 `AISTA_DEADLOCK`，否则打印 `AISTA_DONE exited=… faulted=… killed=… bad=… harts_used=… status=…` 并调用 SBI System Reset 关机。`bad` 只统计初始任务（init）的非零退出，普通子任务的退出码不计入系统失败；`faulted` 与 `killed` 独立计数，因此包含故意负例的验收测试最终可为 `status=0`；脚本以 `init: all checks passed`、`exit task=0 code=0` 和最终计数模式共同断言。
- **陷阱帧**：每 hart 独立 16 KiB 内核栈；入口保存 x1–x31 与 `sepc/sstatus/scause/stval` 到栈上 `TrapFrame`，Rust 恢复当前任务状态、分发，然后 `trap_restore` 恢复并 `sret` 回 U-mode。`ecall` 路径在阻塞或立即返回前都把保存的 `sepc` 加 4，唤醒时直接继续 ecall 之后的指令，返回值写入 `a0`；运行中任务普通返回时同样写 `a0`。U-mode 异常（缺页、非法指令等）只将当前任务以 `STATUS_FAULTED` 加 cause 结束；S-mode 异常打印诊断并 panic/关机。实际故障验收观察 `cause=13`（读内核地址）与 `cause=15`（写只读代码页）。
- **锁**：`KERNEL_LOCK` 与 `CONSOLE_LOCK` 都是 FIFO ticket 自旋锁，采用 Acquire/Release。锁顺序为 `KERNEL_LOCK -> CONSOLE_LOCK`。`KERNEL_LOCK` 保护任务表、端点、通知、能力、对象池、帧元数据、PLIC 寄存器和收尾状态；`trap_handler` 首先加锁，系统调用和调度选择在锁内完成，进入 U-mode 前释放，因此多 hart 可并行执行 U-mode 代码。`CONSOLE_LOCK` 独立串行化 SBI 控制台输出；用户日志系统调用在 `KERNEL_LOCK` 内复制用户缓冲区，释放核心锁后仅在 `CONSOLE_LOCK` 内输出整行，然后重新获取核心锁，避免慢速串口输出阻塞其他 hart 的内核操作。内核日志行也整行在 `CONSOLE_LOCK` 内输出。对象表本身仍没有细粒度 per-object 锁、RCU、无锁队列、优先级继承或完整的锁竞争公平性验证。

## 6. 外部中断委托

`SYS_IRQ_CREATE(auth, irq)` 要求 `ALLOC_IRQ`；`irq` 必须在 `1..1023` 且当前没有其他通知绑定同一 source。内核把 PLIC 优先级寄存器设为 1，在所有在线 hart 的 S-mode context（`ctx=2*h+1`，使能位图基址 `PLIC_BASE+0x2000+ctx*0x80`）使能 source，分配 `irq!=NO_IRQ` 的通知并返回 `NOTIFY|WAIT` cap。通知 word 的第 `(irq & 63)` 位用于表示该 source 事件。

S-mode external interrupt（scause code 9）进入 `handle_external_irq_locked`：读取本 hart PLIC claim，找到对应通知后关闭所有在线 context 中该 source 的使能、写 complete，再以位图 signal 通知。若没有绑定则输出 unbound 诊断后 complete。用户通过 `SYS_NOTIFY_ACK` 在确认设备后重新使能同一 source，Ack 策略与设备清理由用户驱动负责；内核不运行驱动线程。

陷阱入口会清空 `sstatus.SIE`，因此 hart 在 S-mode 自旋空闲时**无法**以陷入方式接收中断：如果所有任务都阻塞在 `SYS_NOTIFY_WAIT` 上，委托中断会一直挂起并直接触发 `AISTA_DEADLOCK`。空闲循环因此在重新取得 `KERNEL_LOCK` 后调用 `poll_idle_external_irq_locked` 轮询本 hart 的 PLIC claim 寄存器；无挂起时 claim 返回 0（无副作用），有挂起时走与陷入完全相同的 claim/disable/complete/signal 路径。

中断使能/claim/complete 与通知位语义在 QEMU 配置下完成绑定和书签验收；当前 `init` 的 IRQ 用例覆盖创建、重复绑定拒绝、非法 source、Ack 及普通通知拒绝 Ack，**未包含真实外部设备注入测试**，不能据此宣称完整驱动可用。

## 7. U-mode 启动器与验收套件

`init` 是唯一嵌入内核的 U-mode 程序；其余镜像由 `build-standalone.sh` 分别编为原始 RV64 二进制并编入 `init` 的只读数据。`init` 通过 `AS_CREATE/FRAME_ALLOC/FRAME_WRITE/MAP/TASK_CREATE/CAP_GRANT` 自选布局加载镜像，并用 root authority 的分配权限创建资源、用 cap 授予子集权限。它依次验证：

1. **权利与 Echo**：派生 echo 的 recv-only/send-only 与 init 的 send-only/recv-only；反向权限操作被拒；未映射/只读地址作为收发缓冲被拒；三个端点往返及消息变换全部一致，随后发送 shutdown。
2. **能力树撤销**：创建多级派生并跨任务授予，`SYS_REVOKE` 删除活后代、保留根，叶子操作失效，根仍可继续使用。
3. **定时器抢占**：两个纯 U-mode 忙循环 `spinner` 各跑 300M 次迭代；无系统调用，由 10 ms 时钟中断驱动两者交错完成。
4. **故障隔离**：`probe` 读内核地址与写自身代码触发缺页，只终止探针；init 继续并验证 `STATUS_FAULTED` 与 cause。
5. **任务生命周期**：`child` 返回 arg&63=42，父任务 `TASK_WAIT` 取到退出码并验证重复 wait；杀死阻塞在通知上的 waiter 并回收；杀死正在另一 hart 上运行的 spinner，通过 IPI 立即回收；验证父任务持有 TCB cap 时 zombie 仍可等待。
6. **通知与跨任务撤销**：单任务通知、waiter 阻塞/唤醒位模式、撤销跨任务授予后 waiter 的旧句柄被拒（若 revoke 先于 wait 到达则立即拒绝；若 waiter 已阻塞则由 signal 唤醒后再拒绝）、pending word 合并、垃圾回收。
7. **内存、帧与资源回收**：AS/Frames/任务链创建、protect 降权、unmap/remap、错误权限和地址拒绝；随后执行 600 轮（超过 512 页 ARENA 容量）的创建/映射/写/退出/回收循环，证明帧、页表、TCB 与句柄真正复用而非线性泄漏。
8. **页表回收**：把同一帧映射到 400 个各需独立 level-0 页表的 VA 再全部 unmap，随后在 AS 仍存活的情况下再映射 400 个新帧；若 unmap 未归还空页表页，ARENA 会在此处耗尽。
9. **安全不变量**：root authority 删除/派生被拒；`PROT_WRITE|PROT_EXEC` 映射被拒；映射为可执行的帧不可再通过 `SYS_FRAME_WRITE` 修改。
10. **IRQ 委托书签**：创建 source 10 的通知、重复绑定与非法 source 拒绝、ACK、普通通知 ACK 被拒、删除后允许重绑定。

`echo`、`probe`、`child`、`waiter`、`spinner` 均为无 std/libc 的独立 U-mode 原始镜像；它们只使用 ABI syscall。QEMU 串口断言位于 `kernel/test-qemu.sh`，要求 `-smp 1/2/4` 均经 SBI 正常关机、在线 hart 数正确、全部里程碑出现、无 `init: FAILED`/panic/deadlock，并且 `harts_used` 在多核配置至少为 2（实测可达 4）。

## 8. 构建、验证边界与已知限制

```sh
bash kernel/build-standalone.sh      # 生成 kernel.elf 与六个用户镜像
bash kernel/test-qemu.sh             # 默认 -smp 1、2、4
QEMU_SMP_LIST=4 bash kernel/test-qemu.sh
```

工具链可用环境变量 `RUSTC`、`AISTA_NONE_SYSROOT`、`QEMU`、`QEMU_TIMEOUT` 覆盖。本工作区已验证：rustc 1.85.1、QEMU 8.2.2/OpenSBI 1.3；`kernel/test-qemu.sh` 在 `QEMU_SMP_LIST="1 2 4"` 下连续运行退出 0 并输出 `QEMU_SMOKE_OK harts=[1 2 4]`；另连续 12 次 `-smp 4` 回归覆盖了 OpenSBI 引导 hart=0/1/2/3，全部为 `harts_used=4` 并正常关机；编译无警告。输出样本与计数说明见根目录 README。

必须明确的限制：

- 固定资源、核心对象仍为粗粒度全局锁（控制台 I/O 已拆为独立锁），扩展到更多核会受锁竞争和 PLIC 上下文数量影响；无 SMMU、缓存分区或实时保证。系统调用全程在 S-mode 关中断下执行，最长路径（`SYS_FRAME_WRITE` 4096 字节、`destroy_address_space`）决定了最坏持锁时间。
- AS 修改对正在其他 hart 上运行的 AS 返回 `ERR_BUSY`；对当前运行 AS 的 TLB 刷新只在本 hart，其他 hart 若曾运行该 AS，会在任务迁移切换 `satp` 时刷本地 TLB。尚未实现跨 hart TLB shootdown，因为单任务单 AS 归属与切换路径已避免并发同 AS 访问。
- W^X 是逐映射强制的：同一帧可以同时在两个 AS 中分别以 RW 和 RX 映射（两个任务各自持有相应权限的 Frame cap 时），`PAGE_EXEC_MAPS` 只拦截内核中转的 `SYS_FRAME_WRITE`，不拦截通过 RW 映射的直接写。
- `trap_restore` 写入固定 `sstatus`（`UXL=2`、`SPIE=1`、其余清零），因此 U-mode 任务的 `sstatus.FS` 恒为 0，使用浮点指令会以非法指令故障结束。
- 引导镜像由内核整段按 RX 映射，镜像内的 `.data/.bss` 在 U-mode 只读；当前 `init` 不含可变静态区，一般用户镜像需自行用 `SYS_FRAME_ALLOC`+`SYS_MAP` 建立可写数据段。
- 外部中断通路只完成书签/委托逻辑验证，未接真实用户驱动、尚未验证中断风暴/多源优先级/设备复位；不要把测试通过等同于设备驱动完整性。
- 固定上限内没有动态堆；极限资源压力、长时间随机并发、锁活性、内存一致性与安全属性均未形式化验证，也没有 fuzz/litmus 测试。对外提供服务前仍需更强的并发测试、时间/中断压力、最小权限审计与真实硬件验证。
