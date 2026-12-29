# aistaCore RV64 微内核：设计与 ABI（v1.0.0 QEMU）

本文件对应 `kernel/` v1.0.0 主线实现（ABI 版本 `ABI_VERSION = 0x0001_0000`）。唯一机器可读的调用号、权限位、错误码和结构定义来源是 `kernel/abi.rs`；逐调用×逐错误完整契约见 [ABI_MATRIX.md](ABI_MATRIX.md)，`unsafe` 与锁序审计见 [UNSAFE_AUDIT.md](UNSAFE_AUDIT.md)，全部符号与表格由 `scripts/check-abi.py` 自动校验。

源码按架构与职责清晰分层：
- `kernel/arch/riscv64/`：架构 HAL（`mod.rs`、`mmu.rs`、`plic.rs`、`sbi.rs`、`trap.rs`），隔离 CSR、Sv39、PLIC、SBI 与串口输出锁。
- `kernel/sync.rs`：SMP 同步原语——自旋时自动服务挂起 TLB shootdown 的 `TicketLock`，以及每 hart 独立 64B 缓存行槽 + `SeqCst` Dekker 栅栏的 `PerHartRwLock`。
- `kernel/memory.rs`：Sv39 三级页表、严苛 W^X、空中间页表自动回收、页帧引用与捐赠池、逐页校验 `copy_from_user` / `copy_to_user` / `copy_from_user_to_pa`。
- `kernel/objects/`：能力与对象子系统（`mod.rs`、`capability.rs`、`ipc.rs`、`notify.rs`、`space.rs`、`task.rs`、`untyped.rs`、`syscall.rs`）。
- `kernel/main.rs`：每 hart 启动、陷入分发、无锁/读锁快路径、可切换调度器（轮转 / 固定优先级 / hart 亲和性）、WFI 空闲与同步 TLB 代际。
- `kernel/users/aista_sdk.rs`：无 `std` 用户态 SDK。

## 1. 边界与资源

- **严格微内核边界（R-01）**：S-mode 只保留不能安全移出的特权机制——启动与每 hart 陷阱栈/时钟、SBI、Sv39 页表/物理帧/校验复制、TCB/调度/亲和性与同步 TLB shootdown、能力表与对象状态机、Untyped 物理页重类型与记账、端点/通知/一次性 Reply、PLIC claim/complete 与受限设备 MMIO/DMA 物理地址查询。内核**不解析 ELF**、无文件系统、无网络协议栈、无 POSIX、无 VirtIO/UART 业务驱动。
- **用户态装载与系统服务**：U-mode `init` 负责引导策略，纯 U-mode `elf_loader.rs` 负责标准 ELF64 `PT_LOAD` 解析与 W^X 段映射；真实 U-mode 16550 UART 驱动、持久 UART RPC 服务、纯 U-mode VirtIO-BLK DMA 块设备驱动、Untyped 内存服务、服务注册表（Service Registry）、KV/审计服务及 32 KiB 零拷贝共享环均仅通过标准 syscall/SDK 运行。
- **编译期池上限与透明记账（R-06 / R-07）**：`MAX_HARTS=4`（每 hart 16 KiB 陷阱栈）；`MAX_TASKS=24`、`MAX_CAPS=64`、`MAX_ENDPOINTS=48`、`MAX_NOTIFICATIONS=48`、`MAX_AS=32`、`MAX_REPLIES=48`、`MAX_MMIO=16`、`MAX_UNTYPED=32`、`MSG_DEPTH=2`、`MAX_MSG_CAPS=2`、内联消息 32B；用户物理帧、中间页表页与 Untyped 重类型对象/slab 来自 `ARENA_PAGES=512`（2 MiB）受记账物理池。`SYS_ACCOUNTING_INFO=48` 返回完整 128B `AccountingInfo`，覆盖全部对象池、用户帧、页表页、捐赠池、Untyped 预留页以及静态内核栈/对象池字节数（`kernel_static_bytes`）。
- **细粒度并发与锁序（R-18 / ADR-0021）**：使用全局读写锁 `KERNEL_RW: PerHartRwLock` 搭配细粒度对象锁：
  1. `SYS_HARTID` / `SYS_RDTIME` 在陷阱入口完全无锁执行。
  2. 高频运行期路径（`SYS_CALL` 含同核直交 handoff、`SYS_RECV_REPLY`、`SYS_REPLY`、`SYS_SEND`、`SYS_RECV`、`SYS_NB_RECV`、`SYS_NOTIFY_SIGNAL`、`SYS_NOTIFY_WAIT*`、`SYS_NOTIFY_POLL`、`SYS_YIELD`、`SYS_LOG`、时钟/IPI 抢占）仅持 `KERNEL_RW.read_lock(hart)`，多核可真正并行推进独立端点/通知/任务对。
  3. 仅对象创建/销毁、能力表修改、页表/AS 变更、Untyped 重类型与撤销等冷路径持 `KERNEL_RW.write_lock()`。
  4. 严格全局锁序：`KERNEL_RW` → 至多一把对象 `TicketLock`（`EP_LOCKS` / `NOTIFY_LOCKS` / `REPLY_LOCKS`）→ `SCHED_LOCK` → `CONSOLE_LOCK`，杜绝 AB-BA 死锁。

## 2. 地址空间、页帧、W^X 与同步 TLB

- **Sv39 与 W^X**：内核 root 仅映射低端 MMIO（PLIC 身份页）与内核 RAM 的 S-only 大页；每个用户 AS 维护独立低位 Sv39 页表。`SYS_MAP` / `SYS_PROTECT` 严格执行 **W^X**（同时含 `PROT_WRITE | PROT_EXEC` 返回 `ERR_INVAL`），且要求 frame cap 权限覆盖请求 prot；`PROTECT` 只能降权；设备 MMIO PTE 置软件位 `PTE_IO`，绝不进入帧引用或物理页回收。
- **中间页表回收与回滚安全**：`map_user_inner` 分配 L1/L0 中间页表失败时先清零父级 PTE 再释放新页；`unmap_user` 解除叶项后若 L0/L1 页表变空，先将其从父级摘除，待跨核 `tlb_shootdown_locked` 全部确认后再由 `finish_reclaimed_pts` 归还物理池并递减 `PT_PAGES_USED`。
- **帧引用、捐赠与受控 DMA**：帧/AS/页表页/Untyped slab 均精确引用计数；无别名且无活 PTE 的唯一所有权帧可经 `SYS_FRAME_DONATE` 归还内核 `FRAME_BANK` 复用。AS 最后引用销毁时若当前 hart 正使用该 `satp`，先切回内核 root 再执行同步 shootdown 与递归回收。`SYS_FRAME_DMA_ADDR=50` 仅对持有 `RIGHT_DMA` 的 authority 与具备读写权限的已钉住 Frame 返回物理总线地址，普通任务无法窥探物理地址。
- **同步 TLB Shootdown**：修改映射的 hart 在写锁内刷新本地 TLB、递增全局代际并向全部在线其他 hart 发 IPI；所有自旋锁等待路径（`TicketLock`、`PerHartRwLock`）与安全点持续服务挂起刷新请求并 Release 发布 ACK。危险回收/覆写严格在所有在线 hart 确认后执行（ADR-0003）；强制 IPI 迁移并发 `PROTECT`/`UNMAP` 已在 4 核定向实跑验证。
- **逐页用户校验复制**：S-mode 禁用 SUM；`copy_from_user`、`copy_to_user`、`copy_from_user_to_pa` 按页查 `translate_user` 校验 U 位、叶项与读/写权限，跨页与坏指针原子返回 `ERR_FAULT`。

## 3. 能力、对象、Untyped 与撤销

- **64 位世代标签句柄（ADR-0020）**：每任务 64 槽，记录 kind、对象索引、对象 generation、slot stamp、rights 与来源 `(task,slot,stamp)`。创建/派生/授权/接收返回的句柄在低 8 位编码槽号、bits 16..47 编码槽 stamp（`SYS_CAP_RESOLVE=41` 可显式解析当前本地槽标签）。删除、移动或消耗后槽 stamp 递增，旧带标签句柄与旧裸槽立即 `ERR_BADF`；无标签裸槽仅兼容首次安装（`stamp==1`）。`SYS_CAP_SEND_TAGGED=42` 原子校验并移动 u64 标签数组。
- **能力运算**：`DERIVE` 校验非空权限子集且拒绝高位截断（`requested > u32::MAX` 返回 `ERR_INVAL`）；`CAP_GRANT(tcb,dst_slot,src,rights)` 需 `RIGHT_GRANT` 并在目标精确槽安装后返回新标签；`CAP_DELETE` 禁止删除 task 0 根 authority（`ERR_PERM`）；`REVOKE(root)` 按来源戳闭包删除所有任务中的活后代并保留根，不破坏仍被独立引用钉住的既有映射。
- **对象种类（9 类）**：`AUTHORITY(1)`、`ENDPOINT(2)`、`NOTIFICATION(3)`、`AS(4)`、`TASK(5)`、`FRAME(6)`、一次性 `REPLY(7)`、`MMIO(8)`、`UNTYPED(9)`。
- **Untyped 物理内存与用户供给对象（ADR-0022）**：`SYS_UNTYPED_CREATE=46`（需 `RIGHT_ALLOC_UNTYPED`）从物理池划拨 1..=64 连续页生成 `KIND_UNTYPED` 能力；`SYS_UNTYPED_RETYPE=47`（需 `RIGHT_RETYPE`）可原子划分子区域或重类型为 `OBJ_FRAME`、`OBJ_UNTYPED`、`OBJ_AS`（含 L2 根页）、`OBJ_ENDPOINT`（4 对象/页 slab）或 `OBJ_NOTIFICATION`（8 对象/页 slab）。子对象记录 slab 页引用，全部子对象与 Untyped 本身被撤销/删除后确定性归还全部物理页与对象槽。
- **通知与设备中断**：64 位通知 word 支持 `WAIT_MASK` 与 `POLL`，多等待者按各自 mask 竞争消费；MMIO 能力覆盖受控设备窗口（`0x1000_0000..0x4000_0000`）；PLIC 中断绑定通知实行 claim → U-mode 处理 → `NOTIFY_ACK` complete 语义，驱动死亡自动解绑并允许重启。

### 3.1 对象生命周期、状态机图与线性化边界（R-14）

#### 任务状态机

```mermaid
stateDiagram-v2
    [*] --> Unused
    Unused --> Created: TASK_CREATE
    Created --> Ready: TASK_START
    Ready --> Running: schedule / direct handoff
    Running --> Ready: YIELD / timer / IPI / affinity migrate
    Running --> BlockedSend: SEND (queue full)
    Running --> BlockedRecv: RECV / RECV_REPLY (empty)
    Running --> BlockedNotify: NOTIFY_WAIT / WAIT_MASK (no bits)
    Running --> BlockedWait: TASK_WAIT (target alive)
    Running --> BlockedReply: CALL (waiting reply)
    BlockedSend --> Ready: peer recv / endpoint closed
    BlockedRecv --> Ready: peer send/call / endpoint closed
    BlockedNotify --> Ready: NOTIFY_SIGNAL / PLIC IRQ
    BlockedWait --> Ready: target exit/kill/fault
    BlockedReply --> Ready: REPLY / server death / cancel
    Created --> Dead: TASK_KILL
    Ready --> Dead: TASK_KILL
    Running --> Dead: EXIT / fault / kill_pending IPI
    BlockedSend --> Dead: TASK_KILL
    BlockedRecv --> Dead: TASK_KILL
    BlockedNotify --> Dead: TASK_KILL
    BlockedWait --> Dead: TASK_KILL
    BlockedReply --> Dead: TASK_KILL
    Dead --> Unused: last TCB ref released
```

#### Untyped 与受记账对象生命周期

```mermaid
stateDiagram-v2
    [*] --> ArenaFree
    ArenaFree --> UntypedReserved: UNTYPED_CREATE (1..64 pages)
    UntypedReserved --> SubUntyped: RETYPE(OBJ_UNTYPED)
    UntypedReserved --> FrameActive: RETYPE(OBJ_FRAME)
    UntypedReserved --> AsActive: RETYPE(OBJ_AS)
    UntypedReserved --> SlabBackedObj: RETYPE(OBJ_ENDPOINT / OBJ_NOTIFICATION)
    FrameActive --> Banked: FRAME_DONATE (refs == 1, no PTE)
    Banked --> FrameActive: FRAME_ALLOC (zeroed, gen++)
    FrameActive --> ArenaFree: unmap + shootdown + last cap drop
    AsActive --> ArenaFree: satp switch + shootdown + PT reclaim
    SlabBackedObj --> ArenaFree: last obj ref -> slab_ref_dec == 0
    SubUntyped --> ArenaFree: REVOKE / delete (unallocated tail freed)
    UntypedReserved --> ArenaFree: REVOKE / last Untyped ref == 0
```

#### 并发线性化与锁层级

```mermaid
flowchart LR
    RW["KERNEL_RW (PerHartRwLock: read fastpath / write coldpath)"] --> OBJ["Per-Object TicketLock (at most ONE: EP / NOTIFY / REPLY)"]
    OBJ --> SCHED["SCHED_LOCK (READY_MASK / HART_READY_MASK / RUNNING_MASK)"]
    SCHED --> CON["CONSOLE_LOCK (UART output)"]
```

除完全无锁的 `SYS_HARTID`/`SYS_RDTIME` 外，所有内核共享状态变更均在上述全序锁保护下提交：
- **并发快路径**：持 `KERNEL_RW.read_lock(hart)` 与单一目标对象锁（`EP_LOCKS[ep]` / `NOTIFY_LOCKS[n]` / `REPLY_LOCKS[r]`）在线性化点提交状态；阻塞路径在释放对象锁**之前**完成 `sched_park_current(hart, cur)`，彻底消除远程早唤醒竞态。
- **冷路径与危险回收**：持 `KERNEL_RW.write_lock()` 与全部在线 hart 的同步 TLB shootdown 屏障后再释放/复用物理页或页表页。

| 对象 | 状态/所有权字段 | 合法转移（实现入口） | 回收与可观察失效 |
|---|---|---|---|
| Task | `Unused → Created → Ready ↔ Running`；5 种 `Blocked*`；终态 `Dead`；`priority`、`affinity_mask`、`refs` | `task_create`→Created；`task_start`→Ready；调度/直交→Running；`task_affinity` 置位掩码并对违规运行核发 IPI 迁移；阻塞入队与唤醒；`exit`/`kill`/故障→Dead | `finish_task_locked` 解绑全部等待/Reply/能力/AS 并唤醒父等待者；Dead 态保留僵尸至最后 TCB 引用归零，槽复用递增世代并拒绝旧标签 |
| Capability/槽 | valid、kind、idx、对象世代、rights、每槽 stamp、来源 `(task,slot,stamp)` | 创建/派生/授权/带标签传递安装；失败全回滚；`CAP_DELETE`（禁删 root 0）；`REVOKE` 按来源闭包清活后代保留根 | 删除/移动/消耗/撤销/退出后递增值槽 stamp，旧带标签句柄与旧裸槽均 `ERR_BADF` |
| Endpoint/Reply | Endpoint：独立 `EP_LOCKS`、队列（深度 2）、收发队列、可选 slab 页；Reply：原子位图 `REPLY_USED_MASK`、独立 `REPLY_LOCKS`、caller/状态 | 读锁快路径下完成 direct handoff `CALL`→`RECV_REPLY`→`REPLY`、阻塞收发与原子带标签能力移动；Reply 只能由内核安装到调用方指定空槽且不可 derive/grant | 至多一次回复，重放/伪造拒绝，服务或调用者死亡确定唤醒（`ERR_NOENT`）；6 处故障注入点证实失败不出队、不半安装、可重试 |
| Notification | 独立 `NOTIFY_LOCKS`、64 位 word、等待队列、绑定 PLIC IRQ、可选 slab 页 | 读锁快路径下 `signal` 按等待者 mask 部分消费并唤醒、`wait_mask`/`poll`、PLIC claim 投递 | 最后引用释放自动禁用并解绑 PLIC IRQ、清等待队列、递减 slab 页引用 |
| AddressSpace | 世代、引用、Sv39 根页、attached 计数 | 写锁下 `MAP`/`UNMAP`/`PROTECT`/`MMIO_MAP`；强制 W^X；空 L0/L1 页表自动摘除并在 shootdown 后回收 | 最后引用销毁时若当前核使用该 `satp` 先切内核 root，同步 shootdown 后递归回收全部页表与帧引用 |
| Frame/MMIO | 物理帧引用/世代/bank 标志；MMIO 受控窗口与 `PTE_IO` | 分配/Untyped 重类型/映射/只降权保护/捐赠复用/`SYS_FRAME_DMA_ADDR`；MMIO 映射不入帧引用计数 | 帧引用归零且跨核 shootdown 完成后归还池；MMIO 销毁不释放设备地址 |
| Untyped | `KIND_UNTYPED`：物理基页、总页数、已分配偏移、当前活跃子对象/slab 计数 | `UNTYPED_CREATE` 预留连续页；`UNTYPED_RETYPE` 原子派生子 Untyped/Frame/AS/Endpoint(slab)/Notification(slab) | `REVOKE`/删除归还全部未分配尾页；子对象全部释放后 slab 页引用归零并归还物理池 |

> 说明：本节提供完整实现状态机与并发线性化审计（R-14），不替代机械化形式证明（Coq/Isabelle/Verus 属 v2.0 范围）。

## 4. 系统调用 ABI

`ecall`：号在 `a7`，参数 `a0…a4`，返回值写 `a0`（`isize`；负值为错），版本号 `ABI_VERSION = 0x0001_0000`。**所有接收能力句柄的参数使用 64 位带标签句柄**（低 8 位槽、bits 16..47 槽 stamp；由创建/派生/接收/授权返回，或由 `CAP_RESOLVE` 显式解析当前本地槽）。裸槽仅首次安装（`stamp==1`）兼容；删除、移动或槽复用后旧标签和旧裸槽均返回 `ERR_BADF`。`CAP_GRANT` 的 `dst_slot`、`RECV_REPLY`/`RECV_CAPS` 的目的槽是裸槽索引，安装后必须使用内核返回或解析出的当前标签。完整逐调用×逐错误×参数×原子性矩阵见 [ABI_MATRIX.md](ABI_MATRIX.md)。

| 号 | 名称 | 参数 (a0…a4) | 语义/结果 |
|---:|---|---|---|
| 1 | LOG | ptr,len | 校验后向串口输出，len≤512（读锁复制，锁外输出） |
| 2 | EXIT | code | 记录状态并终止任务 |
| 3 | YIELD | — | 读锁快路径 Running→Ready 重调度，恢复时写回返回 0 |
| 4 | ENDPOINT | auth | 消费 authority 新建端点，返回带标签 SEND\|RECV cap |
| 5 | DERIVE | old,rights | 对当前有效句柄派生非空权限子集（拒绝高位截断），返回新标签 |
| 7 | SEND | ep,ptr | 读锁快路径发送 32B；队列满则阻塞 |
| 8 | RECV | ep,ptr | 读锁快路径接收 32B；空则阻塞 |
| 9 | NB_RECV | ep,ptr | 读锁快路径非阻塞接收，空返 AGAIN |
| 10 | HARTID | — | 无锁返回当前物理 hart id（0..3） |
| 11 | CAP_DELETE | handle | 按标签删当前任务单枚 cap，task 0 根 authority 返 PERM，旧标签 BADF |
| 12 | REVOKE | handle | 按标签递归撤销来源闭包内活后代，保留根 |
| 13 | CAP_GRANT | tcb,dst_slot,src,rights | 源用标签，授权到目标精确空槽，成功返回目标新标签 |
| 14 | AS_CREATE | auth | 新 AS cap（MAP\|UNMAP\|PROTECT），失败回滚不漏页 |
| 15 | FRAME_ALLOC | auth | 优先消费捐赠池并清零，返回 R\|W\|X\|DONATE frame cap |
| 16 | FRAME_WRITE | frame,ptr,len,off | 逐页校验用户源后写帧，不跨页 |
| 17 | MAP | as,frame,va,prot | 强制 W^X，映射一页并取映射引用，失败回滚中间页表 |
| 18 | UNMAP | as,va | 解除一页，摘除空 L0/L1 页表，同步 shootdown 后减帧引用并回收页表 |
| 19 | PROTECT | as,va,prot | 只降权且强制 W^X，跨核同步失效完成后返回 |
| 20 | TASK_CREATE | auth,as,entry,sp,arg | 绑定 AS 创建 Created TCB 并返回 TCB 标签，AS 可多任务共享 |
| 21 | TASK_START | tcb | Created→Ready，按亲和性置 `HART_READY_MASK` 并唤醒空闲核 |
| 22 | TASK_WAIT | tcb,out | 阻塞等退出并写 u64 状态；检测等待环返 BUSY |
| 23 | TASK_KILL | tcb | 杀目标；Running 置 `kill_pending` 并向目标核发 IPI |
| 24 | NOTIFY_CREATE | auth | 新通知 cap |
| 25 | NOTIFY_SIGNAL | notif,bits | 读锁快路径 OR 入 word 并按等待者掩码唤醒 |
| 26 | NOTIFY_WAIT | notif,out | 读锁快路径阻塞等非零 word，消费并写回 u64 |
| 27 | IRQ_CREATE | auth,irq | 绑定 PLIC 源到新通知并设阈值使能 |
| 28 | NOTIFY_ACK | notif | IRQ 通知 complete 再使能；普通通知 INVAL |
| 29 | NOTIFY_WAIT_MASK | notif,out,mask,flags | 读锁快路径按 mask 阻塞(0)或轮询(1)消费 |
| 30 | NOTIFY_POLL | notif,out,mask,unused | 读锁快路径按 mask 轮询；非零 a3 返 INVAL |
| 31 | CALL | ep,send_ptr,recv_ptr | 读锁快路径同步调用（支持同核直交 handoff），一次 Reply 后写回 |
| 32 | RECV_REPLY | ep,out,slot | 读锁快路径收调用并在精确空槽安装 Reply；故障不出队可重试 |
| 33 | REPLY | reply,ptr | 读锁快路径校验用户载荷并至多一次回复，失败可重试 |
| 34 | CAP_SEND | ep,msg,handles,count | 旧 u16 槽接口（仅 stamp==1 可移动），原子随 32B 消息发送 |
| 35 | RECV_CAPS | ep,msg,slots,slot_count | 原子接收消息及携带能力到精确目的槽，失败全回滚 |
| 36 | FRAME_DONATE | frame | 仅无别名且无活 PTE 时归还复用 bank，否则 BUSY 且保持原句柄 |
| 37 | MMIO_CREATE | auth,base,pages | 在受控设备窗口创建 MMIO cap |
| 38 | MMIO_MAP | as,mmio,va,prot | 映射设备页（置 `PTE_IO`），prot 受限且走同步 shootdown |
| 39 | RDTIME | — | 无锁只读单调虚拟 ticks |
| 40 | TEST_FAULT | site,a1,a2,a3 | 仅 `aista_fault_suite` 构建启用（支持 6 个确定性注入点），普通内核返 NOSYS |
| 41 | CAP_RESOLVE | slot | 显式解析本任务当前有效裸槽并返回最新带标签句柄 |
| 42 | CAP_SEND_TAGGED | ep,msg,handles,count | 原子校验并移动 u64 标签句柄数组随 32B 消息发送 |
| 43 | SCHED_POLICY | auth,mode | 切换调度策略：0=RoundRobin（默认）/1=FixedPriority |
| 44 | TASK_PRIORITY | tcb,priority | 设置存活 TCB 优先级 `0..=7`（需 TCTL） |
| 45 | ACCOUNTING | — | 紧凑只读 6 池占用快照（全零参数） |
| 46 | UNTYPED_CREATE | auth,pages | 需 `RIGHT_ALLOC_UNTYPED`；划拨 `1..=64` 连续物理页创建 `KIND_UNTYPED` |
| 47 | UNTYPED_RETYPE | untyped,obj_kind,param | 原子重类型为 `OBJ_FRAME`/`OBJ_UNTYPED`/`OBJ_AS`/`OBJ_ENDPOINT`/`OBJ_NOTIFICATION` |
| 48 | ACCOUNTING_INFO | out,len | 写入完整 128B `AccountingInfo`（对象池、页表、用户帧、捐赠池、Untyped 与静态字节数） |
| 49 | TASK_AFFINITY | tcb,hart_mask | 设置 TCB 亲和性掩码（0=任意在线核）；运行在禁核时立即 IPI 强制迁移 |
| 50 | FRAME_DMA_ADDR | auth,frame | 需 `RIGHT_DMA` 与读写 Frame cap；返回钉住页帧物理 DMA 地址 |

编号 6 及 51 以上未使用（测试专用 40 在普通构建返回 `ERR_NOSYS`）。本表与 `kernel/abi.rs`（49 个调用、9 个错误码、22 个权限位、`ABI_VERSION = 0x0001_0000`）、`docs/ABI_MATRIX.md` 以及内核分派臂由 `scripts/check-abi.py` 机器校验保持零漂移。

### 4.1 负返回值约定（机器核对）

系统调用成功返回非负值；失败返回以下负错误码。任何错误路径均保持失败原子性，不得半提交消息、配额或能力状态。

| 符号 | 值 |
|---|---:|
| ERR_PERM | -1 |
| ERR_NOENT | -3 |
| ERR_BADF | -9 |
| ERR_AGAIN | -11 |
| ERR_NOMEM | -12 |
| ERR_FAULT | -14 |
| ERR_BUSY | -16 |
| ERR_INVAL | -22 |
| ERR_NOSYS | -38 |

## 5. 调度、空闲、驱动、服务栈与验证边界

### 5.1 调度机制、亲和性与 WFI 空闲

- **策略分离（R-16）**：调度机制与 `SCHEDULER_POLICY` 分离；`SYS_SCHED_POLICY=43` 在 `0=RoundRobin` 与 `1=FixedPriority`（权重 `0..=7`，同权轮转）间切换。
- **Hart 亲和性与强制 IPI 迁移（R-08 / R-15 / R-17）**：`SYS_TASK_AFFINITY=49` 为任意存活 TCB 设置物理核掩码（`0` 表示任意在线核，非零须与在线 hart 有交集），更新 `HART_READY_MASK`；若目标正在被禁核上运行，立即发送软件 IPI 强制让出并迁移到合法核。已在 `-smp 4` 验证强制在 hart 1→2→3 迁移并与 `PROTECT`/`UNMAP` 同步 TLB shootdown 并发执行。
- **低竞争空闲与硬件 WFI**：无就绪任务且存在可唤醒源时，空闲 hart 不再自旋争抢全局锁，而是先无锁检测本地就绪位图/TLB 代际，确认无待办工作且外部中断可唤醒时置 `WFI_IDLE_MASK` 并执行 `wfi` 休眠；任务入队或中断到达时定向 IPI 唤醒。

### 5.2 用户态设备驱动与受控 DMA（G4）

- **16550 UART 驱动与持久 UART 服务**：支持受保护 MMIO 映射、轮询发送、PLIC IRQ10 中断驱动发送、外部 socket RX 唤醒与驱动死亡解绑重启；并实现持久 `uart_service.rs` RPC 服务向无特权客户端提供串口输出。
- **纯 U-mode VirtIO-BLK 块设备 DMA 驱动（ADR-0023）**：S-mode 零 VirtIO 代码。`virtio_blk_driver.rs` 在 U-mode 探测 VirtIO-MMIO v2 槽（`0x1000_1000..0x1000_9000`）与 PLIC IRQ（1..8），完成 VirtIO 1.2 特性协商，通过 `SYS_FRAME_DMA_ADDR=50` 获取用户帧 DMA 总线地址建立 Virtqueue 描述符表与数据缓冲，在 QEMU `-smp 1/2/4` 完成真实 512 字节块设备 DMA 写入、DMA 读回校验与委托 PLIC 中断确认（`kernel/test-virtio.sh`）。

### 5.3 用户态装载器与微内核服务栈（G3 / G5）

- **纯 U-mode ELF64 加载器（`elf_loader.rs`）**：解析真实 RV64 ELF64 文件头与 `PT_LOAD` 程序头，在用户态分配页帧、复制 `.text`/`.rodata`/`.data`、零填充 `.bss`，按 ELF 段标志强制 W^X 映射进目标 AS 并装载启动（实跑 `elf_demo.rs` 含 4 KiB `.bss` 验证）。
- **Untyped 内存服务（`mem_service.rs`）与 32 KiB 零拷贝共享环（`ring_service.rs` / `ring_client.rs`）**：内存服务持 Untyped 能力实施按客户端配额发放/拒绝与撤销回收；共享环基于 `sdk::ring`（1 控制页 + 4 数据页 = 16 KiB 无锁 SPSC 环 + 通知门铃）跨独立 AS 零拷贝传输 32 KiB 载荷并全字节校验。
- **服务注册表（`registry_service.rs`）与多服务协作**：支持按名称注册、更新替换、查询并交付派生 `RIGHT_SEND` 能力；无特权 `service_client.rs` 仅持注册表只发能力即可发现并调用持久 `uart_service.rs` 与其他服务；KV → 独立审计服务三层 RPC 及在途服务死亡恢复全路径通过。

### 5.4 验证与 v2.0 边界

- **QEMU v1.0.0 验证覆盖**：`scripts/regression.sh all`（ABI 漂移检查 + smoke `-smp 1/2/4` + 8×4 核 stress + boot 基准）、6 点确定性故障注入（`test-fault.sh` `-smp 1/2/4`）、强制 IPI 迁移 + 并发 TLB shootdown（`test-migrate.sh` `-smp 4`）、4 核合法变更 SMP 并发 fuzzer + 伪随机风暴 + 世代句柄压测（`test-random.sh` `-smp 1/2/4`）、真实外部 UART RX（`test-uart-rx.sh` `-smp 1/2/4`）、真实 VirtIO-BLK DMA 块设备驱动（`test-virtio.sh` `-smp 1/2/4`）及前后同口径 4 核 IPC 扩展性基准（`scripts/bench-ipc.sh`）。
- **明确不宣称范围（v2.0）**：所有运行期证据均为 QEMU RV64 `virt`（E2），不含真实硬件开发板实测（E3）与机械化形式证明。
