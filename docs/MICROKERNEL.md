# aistaCore RV64 微内核：设计与实现

本文描述 `kernel/` 中可实际启动的 aistaCore 0.2 原型。它是一份**多核（SMP，最多 4 个 hart）、协作式、固定资源上限的教学/原型微内核**：在 QEMU `riscv64 virt` 上由 OpenSBI 以 S-mode 引导，运行独立地址空间中的 U-mode 任务，通过能力句柄进行同步消息 IPC。多核启动由 S-mode 内核通过 SBI HSM 完成，用户态不负责启动或调度 CPU；内核共享状态由一把粗粒度自旋锁保护，用户任务在锁释放后可由不同 hart 并行执行。它不是 Linux/POSIX 兼容内核，也没有经过形式化验证或安全认证。

## 1. 边界与可信计算基（TCB）

内核只保留四类机制：

1. **内存**：物理页分配、Sv39 地址空间、用户指针显式校验与数据复制。
2. **执行**：任务装载、唯一的内核入口 `ecall`、陷阱保存/恢复、协作式调度。
3. **通信**：端点、32 字节消息、发送/接收阻塞与唤醒、能力句柄。
4. **最小控制台**：内核日志与关机，经 SBI 调用固件。

内核约 1200 行 Rust（`#![no_std]`、无 alloc、无外部依赖），加上 ABI 与启动/陷阱汇编。用户镜像由同一份 `abi.rs` 定义调用号，不链接 libstd、libc 或任何内核符号。SBI 固件与内核是 TCB；`init` 是初始信任根，因为它拥有唯一可创建任务的权限。

多核方面已经实现：引导 hart 启动次级 hart、每 hart 独立陷阱栈、每 hart 当前任务槽与 `satp`、全局就绪队列、粗粒度内核自旋锁、多 hart 汇总收尾。**没有实现**：定时器抢占、核间中断（IPI）、每对象细粒度锁、无锁队列、抢占式多核负载均衡、CPU 热插拔、NUMA、缓存一致性协议级验证、用户态 ELF 解析器、页交换/按需分配、文件系统、网络、fork/exec 兼容语义、RPC 回复能力、能力撤销、审计等。

## 2. 启动与内存布局

`qemu-system-riscv64 -machine virt -bios default` 将 OpenSBI 放在 `0x80000000`，并把引导 hart 的控制权交给 `0x80200000` 的内核 `_start`，此时代理约定 `a0 = boot hart id`。`_start` 先按 hart id 从 `HART_STACKS` 选出本 hart 的 16 KiB 内核陷阱栈，再清零 `.bss`（只能由引导 hart 清一次，且发生在启动任何次级 hart 之前），把 hart id 放入 `tp` 后调用 `kmain(hartid)`。`kmain` 安装 `stvec`、装载 `init`、通过 SBI HSM 拉起其余 hart、等待上线屏障，然后进入调度并由 `enter_first`/`trap_restore` 首次 `sret` 到 U-mode。

| 区域 | 虚拟/物理地址 | 权限与用途 |
|---|---|---|
| OpenSBI | `0x80000000`–`0x80200000` | M-mode 固件 |
| 内核镜像 | `0x80200000` 起，LMA 同址 | S-mode RX/R |
| 内核静态数据 | `.bss`，`__bss_start`–`__bss_end`，16 KiB 对齐 | 每 hart 16 KiB 陷阱栈 `HART_STACKS`（4 个）、任务表、端点表、页帧池 |
| 内核直接映射 | `0x80000000`–`0xBFFFFFFF`，根页表 `root[2]` | 1 GiB 叶，R/W/X 且 U=0：S-mode 恒等访问 |
| 用户代码 | `0x40000000` 起，最多 4 页 | U、R、X；无写权限 |
| 用户栈 | `0x4FFFC000`–`0x50000000`，4 页 | U、R、W；无执行权限 |
| 用户可寻址范围 | `0x0000000000`–`0x3FFFFFFFFF`（38 位） | Sv39 低半区；每任务一套根/中间页表 |

**每个任务有独立的 Sv39 根页表**。`create_address_space` 分配根页并放置 S-only 的 RAM 恒等叶；`map_user` 只允许在 VPN[2] ≠ 2 的用户区分配三级页表并写入 U 叶。装载时把镜像页从内核缓冲区复制到各自物理页并映射成 RX，栈映射成 RW；不同任务的相同 VA 指向不同物理页。切换任务时写 `satp` 并执行 `sfence.vma`。

### SMP 启动、每 hart 状态与共享地址空间

1. **引导 hart 与 HSM**：`MAX_HARTS = 4`，hart 索引等于 OpenSBI 传入的物理 hart id，目前假定 id 为 `0..N-1` 的连续值（QEMU `virt` 满足）。引导 hart 在 `kmain` 中把 `ONLINE_COUNT` 置为 1，然后对每个 `h != hartid` 调用 SBI HSM（EID `0x48534D`，FID 0）`hart_start(h, secondary_entry, 0)`。返回 0 计入 `expected`；不存在的 hart 会返回错误并被跳过。
2. **次级 hart 入口**：`secondary_entry` 用 `a0`（hart id）计算同一布局中的独立栈顶，调用 `secondary_main(hartid)`。后者安装本 hart 的 `stvec`、把本 hart 栈顶写入 `sscratch`、把 hart id 写入 `tp`，以 `Release` 语义递增 `ONLINE_COUNT`，然后等待引导 hart 将 `BOOT_RELEASE` 置 1。
3. **统一上线屏障**：引导 hart 等到 `ONLINE_COUNT >= expected`，打印 `aista: harts online=N`，再以 `Release` 置 `BOOT_RELEASE = true`；此刻 `.bss` 清零和 `init` 装载均已完成，所有 hart 才开始在 `KERNEL_LOCK` 下竞争并领取任务。
4. **每 hart 陷阱栈**：`HART_STACKS` 是 `.bss` 中 16 KiB 对齐的 4×16 KiB 数组。U-mode 运行时 `sscratch` 保存本 hart 栈顶；`trap_vector` 做 `csrrw sp, sscratch, sp` 后得到本 hart 栈顶，保存 288 字节陷阱帧。由于基址与每槽都按 16 KiB 对齐，入口直接用 `hart = (sp - HART_STACKS) >> 14` 恢复 hart 索引（硬编码位移与 `HART_STACK_SIZE=16384` 有编译期断言对应），把 `hart` 作为第二参数传给 `trap_handler(frame, hart)`。
5. **`tp` 的内核用法**：S-mode 入口把 hart id 暂存 `tp` 以传给 Rust；用户原本的 `tp` 已在陷阱帧偏移 32 保存，退出时由 `trap_restore` 恢复。因此在 U-mode 中 `tp` 仍完全属于用户。
6. **每 hart `satp`**：任务可能在不同调度点迁移到其他 hart；`switch_address_space(root)` 总是写入当前 hart 的 `satp` 并执行 `sfence.vma`。所有任务的根页表都把 `root[2]` 指向同一个 S-only 1 GiB 恒等叶，所以内核代码和 `.bss`（包括全部 hart 陷阱栈）在任意任务的地址空间中都可被 S-mode 直接访问；硬件页表遍历保证 U-mode 无法访问这些页面。

### 软件地址校验

RISC-V S-mode 不启用 SUM，内核无法直接解引用 U 页；同时内核仍显式校验每个用户指针：`translate_user(task, va, write)` 遍历该任务页表，拒绝空项、非叶项、缺少 U 位、无读/写权限的页，并拒绝越过 38 位 VA 范围与地址回绕。`copy_from_user` 只读校验后的物理页，`copy_to_user` 先整体校验写权限、再逐字节写入并以 `fence rw, rw` 排序。所有内核/用户数据交换都经过内核栈或端点缓冲区，用户任务之间没有共享映射。

## 3. 任务与调度

固定 `MAX_TASKS = 4`，槽 0 是 init，槽 1–3 供其派生。每个任务保存：状态、根页表、`TrapFrame`（x0–x31、`sepc`、`sstatus`、`scause`、`stval`，288 字节）和 8 格能力表。任务状态：

- `Unused`：未使用；
- `Ready`：可运行；
- `Running`：正在某个 hart 的 U-mode 中执行；每个 `Running` 任务在任一时刻只属于一个 hart，由 `HART_CURRENT[hart]` 记录归属；
- `BlockedSend { ep, msg }`：端点邮箱已满，线程阻塞并把消息副本留在内核；
- `BlockedRecv { ep, ptr }`：端点邮箱空，阻塞等待下一条消息；
- `Dead { code }` / `Faulted`：已退出或因非法访问被隔离终止。

调度是**非抢占的全局轮转**：仅在 `SYS_YIELD`、阻塞或退出/故障时重新选择。`SCAN_CURSOR` 在 `KERNEL_LOCK` 内递增，`pick_ready_locked(hart)` 从游标起找第一个 `Ready`，把它改为 `Running`、写入 `HART_CURRENT[hart]` 并记 `HART_USED[hart] = true`。陷阱处理先看当前任务是否仍为 `Running`：若是（普通系统调用返回、或进入阻塞发送但邮箱仍空而立即完成），则保留当前任务继续运行；否则当前 hart 立即进入领取循环，或在该 hart 空闲时竞争并唤醒/接力其他就绪任务。

当某 hart 找不到 `Ready` 且系统中也没有任何 `Running` 时，`system_quiescent_locked()` 为真：若仍有 `BlockedSend/BlockedRecv` 则打印 `AISTA_DEADLOCK blocked=… harts_used=…`，否则打印 `AISTA_DONE exited=… faulted=… status=… harts_used=…`，随后经 SBI SRST 关机。该判定与收尾都在持有 `KERNEL_LOCK` 时发生，且调用 `shutdown()` 前从不释放锁，因此不会有两个 hart 同时收尾或在收尾后又有新任务被调度。`harts_used` 是曾实际领取并进入 U-mode 的 hart 数量（仅用于诊断）。

调度是非抢占的：进入 U-mode 时 `sstatus.SIE=0`，也没有时钟中断或 IPI。因此一个纯计算死循环任务会永久占用它所在的 hart，内核无法把它抢下来；原型的其他 hart 仍可在锁外运行其他任务。若一个任务阻塞或退出，它所在的 hart 会重新参与就绪队列竞争，任务也可以迁移到其他 hart。

### 并发控制与锁

- **锁实现**：`KERNEL_LOCK` 是 `AtomicBool` 单字自旋锁；`acquire` 用 `compare_exchange_weak(false, true, Acquire, Relaxed)`，`release` 用 `store(false, Release)`；失败路径 `core::hint::spin_loop()` 忙等。没有优先级继承、公平队列、超时或死锁检测。
- **保护范围**：`TASKS`（状态、陷阱帧、能力）、`ENDPOINTS`、物理页池 `ARENA/NEXT_PAGE`、`HART_CURRENT`、`HART_USED`、`SCAN_CURSOR` 以及所有内核日志/收尾状态，均在持有该锁时访问。所有系统调用处理、发射到用户、故障记账与调度选择都在同一临界区内。
- **锁外执行**：从 `pick_ready_locked` 返回下一个 `Running` 任务前释放锁，随后回到 U-mode；U-mode 运行期间不持有任何内核锁，因此不同 hart 上的用户任务可以真正并行执行。下一次 `ecall` 或异常进入陷阱向量后，Rust `trap_handler` 第一件事是获取锁，再读写共享状态。
- **陷阱栈无锁访问**：`trap_vector` 在获取锁之前只访问本 hart 的私有陷阱栈（由 `sscratch` 定位）和 `stvec`/CSR，不触碰共享数据；`HART_STACKS` 的各槽互不重叠。内核日志和 panic 也从持锁路径输出（panic 时不释放锁，直接关机）。
- **IPC 跨任务访问**：发送者把消息写入阻塞接收者的用户缓冲区时，接收者状态为 `BlockedRecv`，不属于任何 hart 且不会运行；该操作仍在 `KERNEL_LOCK` 下完成，所以接收者不可能同时被另一个 hart 调度执行。唤醒只把接收者改回 `Ready`，不直接在锁内执行它。
- **可扩展性边界**：单把粗锁使所有系统调用串行化，并可能让空闲 hart 在忙等时持续争抢；这对当前 4 hart 原型足够，但不是可扩展的多核设计，也没有经过 litmus test、Miri/模型检验或形式化的内存一致性证明。

## 4. 陷阱与故障隔离

每个 hart 的 `stvec` 都指向 4 字节对齐的 `trap_vector`。入口把用户 `sp` 与 `sscratch` 交换到**本 hart 的陷阱栈**，保存 31 个通用寄存器和 `sepc/sstatus/scause/stval` 为 288 字节 `TrapFrame`；随后从 `sp` 推导 hart 索引，把该栈顶重新写回 `sscratch`，以 `a0 = 帧指针, a1 = hart 索引` 调用 Rust `trap_handler`。`trap_handler` 先获取 `KERNEL_LOCK`，再依据 `HART_CURRENT[hart]` 恢复当前任务、处理陷阱并在必要时选择下一个任务。`enter_first` 供首次进入 U-mode 使用：它把选中任务的陷阱帧复制到目标 hart 栈顶下方，再跳到 `trap_restore`；此后每次陷入都走同一条恢复路径。

- **`cause == 8`（U-mode ecall）**：分发系统调用，写入 `a0` 返回值；RISC-V 的 `sepc` 指向 ecall 本身，因此内核把保存的 `sepc` 加 4 再返回或挂起，防止重复执行同一条 ecall。
- **其他 U-mode 异常（如缺页、非法指令）**：只把当前任务标成 `Faulted`，打印 cause、`stval`、`pc`，随后调度其他任务；该任务的页表与能力不再被运行。内核没有尝试修复或重启它。
- **S-mode 异常**：视为内核缺陷，打印 hart、cause、`sepc`、`stval` 诊断并 panic。

`trap_restore` 从帧恢复 `sepc`，把 `sstatus` 设为 `SPP=0, SPIE=1, SIE=0, SUM=0`（返回 U-mode 且暂时关中断），恢复寄存器与用户 `sp`、`tp` 后 `sret`。因为调度点是陷阱出口，每 hart 上下文切换就是写本 hart 的 `satp`、把选中任务帧复制到本 hart 的陷阱栈帧位置，不需要另外的汇编协程切换器；旧任务的完整状态已保存在共享 `TASKS[cur].frame` 中。

QEMU 实测证明了两条硬件边界：

- probe 任务从 U-mode 读取内核地址 `0x80200000` → `cause=13`（load page fault），`stval=0x80200000`；内核与 init 继续运行，日志附带执行该任务的 `hart=`。
- probe 任务向自己代码页 `0x40000000` 写入 → `cause=15`（store page fault），`stval=0x40000000`；text 页只读生效。`-smp 4` 实测两个探针可在不同次级 hart 上分别被隔离，而 init/echo 仍完成 IPC 验收。

## 5. 能力与端点 IPC

### 能力表

每个任务启动时能力表为空。`SYS_ENDPOINT` 创建端点并返回一个全权限（`RIGHT_SEND|RIGHT_RECV`）句柄。能力是每任务 8 格的句柄；句柄只能由内核写入。`SYS_DERIVE(old, rights)` 只能生成原权限的子集，不能放大权限；`SYS_SPAWN(image, cap0, cap1, arg)` 由 init 调用，把指定句柄复制进新任务的槽 0/1。能力没有撤销或传递协议，句柄号不复用（每任务上限内）。

内核在每次 `SYS_SEND/SYS_RECV` 都重新从调用者能力表查句柄并检查权限位：只有 RECV 的句柄不能发送，只有 SEND 的句柄不能接收；未知/空句柄返回 `ERR_BADF`，权限不足返回 `ERR_PERM`。系统调用本身是全局的：任何 U 任务都可以创建端点、派生自身权利或创建探针任务（`SYS_SPAWN` 实际上仅 init 可用，返回 `ERR_PERM`）。

### 消息与阻塞语义

`MAX_ENDPOINTS = 8`，每端点有一个 32 字节邮箱（4 个 `u64`）。消息总是被复制：内核先把发送者缓冲区复制到自己的 `Message`，接收时再写入接收者校验过的缓冲区。不共享页面。

同步语义：

1. **发送**：若该端点有阻塞接收者，直接把复制后的消息投递给它、唤醒接收者；否则若邮箱空，入邮箱立即成功；否则发送者转为 `BlockedSend` 并保留消息副本。
2. **接收**：若邮箱有消息，复制给调用者并清空邮箱；随后若存在 `BlockedSend`，把最早阻塞发送者的消息提升进邮箱、唤醒该发送者，从而保持 FIFO 消息顺序。邮箱空且有阻塞发送者时直接交付（防御性路径）；邮箱空且无发送者时，非阻塞 `SYS_NB_RECV` 返回 `ERR_AGAIN`，阻塞 `SYS_RECV` 进入 `BlockedRecv`。
3. **指针校验时机**：阻塞接收在挂起前就校验接收缓冲区可写；唤醒时缓冲区属于同一任务同一地址空间，不再失效。非法指针立即返回 `ERR_FAULT`，不阻塞。
4. **退出**：`SYS_EXIT` 记录退出码；最后一个任务离开后停止机器。阻塞任务若永远得不到配对，会以 `AISTA_DEADLOCK` 结束而不是挂死。

### 系统调用 ABI（`aista_abi` v1）

调用号在 `a7`，参数 `a0`–`a3`，返回值写入 `a0`（`isize`，负值为错误）。

| 号 | 名称 | 参数 | 返回 |
|---|---|---|---|
| 1 | `SYS_LOG` | `a0=ptr, a1=len≤512` | 0 或 `ERR_FAULT/ERR_INVAL` |
| 2 | `SYS_EXIT` | `a0=code` | 不返回 |
| 3 | `SYS_YIELD` | — | 0（让出并重新调度） |
| 4 | `SYS_ENDPOINT` | — | 新端点全权限句柄或 `ERR_NOMEM` |
| 5 | `SYS_DERIVE` | `a0=old_handle, a1=rights` | 新句柄或错误 |
| 6 | `SYS_SPAWN` | `a0=image, a1=cap0, a2=cap1, a3=arg` | 任务槽号或错误 |
| 7 | `SYS_SEND` | `a0=handle, a1=ptr` | 0 或错误（可能阻塞） |
| 8 | `SYS_RECV` | `a0=handle, a1=ptr` | 0 或错误（可能阻塞） |
| 9 | `SYS_NB_RECV` | 同 RECV | 0、`ERR_AGAIN` 或错误 |
| 10 | `SYS_HARTID` | — | 调用任务当前所在物理 hart 号（非负） |

错误码：`ERR_PERM=-1`、`ERR_AGAIN=-11`、`ERR_NOMEM=-12`、`ERR_FAULT=-14`、`ERR_BADF=-9`、`ERR_INVAL=-22`、`ERR_NOSYS=-38`。

镜像选择子为固定的 `IMAGE_ECHO=1`、`IMAGE_PROBE=2`（init 内嵌为启动镜像 0）。镜像由 `include_bytes!` 链入内核，没有运行时文件系统或 ELF 解析。

## 6. 随内核交付的三个 U-mode 镜像

- **init**（`kernel/users/init.rs`）：启动时用 `SYS_HARTID` 打印当前 hart（`init: running on hart N`）；创建请求/回复两个端点，派生 echo 的 recv-only 和 send-only 句柄；验证反向权利被拒；验证未映射地址与只读代码页作为收/发缓冲区被拒；派生两个故障探针与 echo；发送三条确定性消息并逐字验证四项变换（原值、按位取反、加序号、异或常量）；最后发送关机消息并退出 0。
- **echo**（`kernel/users/echo.rs`）：只持有槽 0（请求端 RECV）和槽 1（回复端 SEND），循环接收、变换、回复；首次回复成功后用 `SYS_HARTID` 记录执行 hart（`echo: first reply sent on hart N`）；收到关机魔数后退出 0。
- **probe**（`kernel/users/probe.rs`）：按 arg 故意执行一次非法读或非法写，预期永不返回。

该 init 程序就是可重复的验收测试：它既验证权限/IPC/指针校验，也依赖内核对故障的隔离。

## 7. 资源上限与取舍

| 资源 | 数值 | 说明 |
|---|---:|---|
| 任务 | 4 | 1 init + 最多 3 子任务；退出后槽不回收 |
| 端点 | 8 | 创建后不回收 |
| 每任务能力 | 8 | 无撤销/删除 |
| 消息 | 32 B | 固定复制，无零拷贝 |
| 物理页池 | 128 页 = 512 KiB | bump 分配，无释放；镜像/页表/栈均来自此池 |
| 用户代码 | ≤4 页 | 超过则 `load_task` 失败 |
| 用户栈 | 4 页 | 0x4FFFC000 起向低地址增长 |
| hart | 4 | 物理 hart id 假定为 `0..MAX_HARTS-1`；在线的次级 hart 由 SBI HSM 启动 |
| 每 hart 内核陷阱栈 | 16 KiB | `.bss` 中 `HART_STACKS` 的独立槽，16 KiB 对齐 |

这些上限让原型可在 QEMU 上对 1–4 hart 做可重复验证，但限制通用性。尤其当前内核锁是一把全局自旋锁：它能保证共享内核状态的互斥，但会让所有陷入内核的操作串行化，空闲 hart 也只能忙等；任务无抢占、无 IPI。下一步优先级应是：定时器中断与抢占、IPI 与空闲 hart 休眠、细粒度锁或无锁数据结构、物理页回收、能力撤销与通知、用户态映像加载器与并发正确性验证；在此之前不应把该原型用于多租户或生产隔离。

## 8. 构建与验证

需要 `rustc`（带 `riscv64gc-unknown-none-elf` 的 core/compiler_builtins）、`ld.lld`、`riscv64-linux-gnu-objcopy`、`qemu-system-riscv64`（含 OpenSBI `-bios default`）。`kernel/build-standalone.sh` 不需要 Cargo 或 crates.io；它只调用 rustc/lld/objcopy。若 rustc 的 sysroot 不在默认位置，用 `AISTA_NONE_SYSROOT` 指向含 `lib/rustlib/riscv64gc-unknown-none-elf/lib` 的 sysroot。

```sh
RUSTC=/path/to/rustc kernel/build-standalone.sh
RUSTC=/path/to/rustc kernel/test-qemu.sh
```

产出：`target/qemu/kernel/kernel.elf`、`target/qemu/user/{init,echo,probe}.elf`、三个 `.bin`，以及按核数命名的 `target/qemu/qemu-smoke-smp1.log`、`qemu-smoke-smp2.log`、`qemu-smoke-smp4.log`（最后一次通过运行的副本另存为 `target/qemu/qemu-smoke.log`）。`test-qemu.sh` 默认依次以 `-smp 1`、`-smp 2`、`-smp 4` 启动 `qemu-system-riscv64 -machine virt -bios default -m 128M -display none -serial file:… -monitor none -kernel kernel.elf`；可用 `QEMU_SMP_LIST="4"` 只跑指定核数（范围 1..4），用 `QEMU_TIMEOUT` 调整单次超时。每次启动要求：

- QEMU 经 SBI SRST 正常退出（`rc=0`），串口包含 `aista: harts online=N`（`N` 为请求核数）以及 `AISTA_DONE exited=2 faulted=2 status=0 harts_used=…`；
- `harts_used` 在 `1..N` 内；当 `N ≥ 2` 时要求 `harts_used ≥ 2`，即至少一个次级 hart 真正领取并进入过 U-mode 任务，排除“所有次级 hart 只上线却从不执行用户任务”的假多核；
- 权限/IPC/故障隔离/关机断言全部通过；禁止出现 `init: FAILED`、`probe: survived`、`KERNEL PANIC`、`AISTA_DEADLOCK`、`S-mode exception`、`trap without current task`。

2026-12-18 在本工作区实测（rustc 1.85.1, QEMU 8.2.2/OpenSBI 1.3）`-smp 4` 的串口核心内容：

```text
aistaCore: QEMU RV64 microkernel (SMP)
aista: harts online=4
init: user mode online
init: running on hart 0
init: capability rights enforced
init: invalid pointers rejected
aista: fault task=1 cause=13 stval=0x80200000 pc=0x4000004e hart=1
aista: fault task=2 cause=15 stval=0x40000000 pc=0x4000007e hart=2
echo: first reply sent on hart 1
init: echo reply 0 verified
init: echo reply 1 verified
init: echo reply 2 verified
init: echo replies verified
echo: shutdown received
init: all checks passed
aista: exit task=3 code=0
aista: exit task=0 code=0
AISTA_DONE exited=2 faulted=2 status=0 harts_used=4
```

由于调度竞争，具体哪个 hart 运行哪个任务、日志先后顺序与 `harts_used` 可以随运行变化（例如 `-smp 4` 观察到 `harts_used=4` 或 `3`）；脚本只要求范围正确且多核运行至少有两个 hart 执行过 U-mode 任务。上述默认配置（`-smp 1/2/4`）全部通过，另外重复运行 5 轮 `-smp 2` 与 `-smp 4` 也全部通过。

这证明上述原型的多 hart 启动、Sv39 隔离、权限拒绝、IPC 阻塞/唤醒、故障隔离与关机路径在这些 QEMU 配置下运行成功；它不是并发压力测试、锁正确性的形式化证明、内存耗尽测试、形式化互操作或多核内存一致性证明。仓库根目录的 `src/` 与 `docs/DESIGN.md` 保留原有的宿主端点状态机库和文档，与 `kernel/` 的裸机实现是两个可分别验证的组件。
