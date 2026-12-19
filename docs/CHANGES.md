# aistaCore 未提交改动总结

本文记录当前工作区中相对 `main`（`b1faf28`）的全部未提交改动，按主题分组并标注代码位置。改动尚未创建提交。

## 0. 概览

| 类别 | 文件 | 说明 |
|---|---|---|
| 新增 | `kernel/sync.rs` | FIFO ticket 自旋锁与锁顺序约定 |
| 新增 | `kernel/objects/`（8 个文件） | 由原 `kernel/objects.rs`（1647 行）按机制拆分 |
| 新增 | `kernel/tests/acceptance.rs` | 由原 `kernel/users/init.rs` 迁出的 U-mode 验收套件 |
| 新增 | `kernel/tests/users/*.rs`（5 个） | 由 `kernel/users/` 迁出的测试镜像 |
| 删除 | `kernel/objects.rs`、`kernel/users/{child,echo,probe,spinner,waiter}.rs` | 内容已迁移 |
| 修改 | `kernel/main.rs` | 双锁、整行日志、UXL、`satp` 切换、空闲中断轮询、`kill_pending` 兜底 |
| 修改 | `kernel/memory.rs` | 帧引用计数、W^X、可执行映射计数、unmap 回收页表、按页段拷贝 |
| 修改 | `kernel/user_common.rs` | 用户态 `LogLine` 整行日志辅助 |
| 修改 | `kernel/build-standalone.sh`、`kernel/test-qemu.sh` | 新目录布局、新增验收项 |
| 修改 | `README.md`、`docs/MICROKERNEL.md` | 同步机制说明与已知边界 |

已跟踪文件的净变化：`14 files changed, 415 insertions(+), 2668 deletions(-)`；新增文件合计 2786 行。

---

## 1. 模块拆分：把机制和验收策略分开

**问题**：`kernel/objects.rs` 单文件 1647 行把能力、任务、IPC、通知、中断、地址空间、系统调用七种机制混在一起；`kernel/users/init.rs` 653 行里绝大部分是验收策略而非内核机制，视觉上让内核显得比实际庞大。

**改动**：

- `kernel/objects.rs` → `kernel/objects/`，按机制拆分并各自拥有自己的状态：
  - `mod.rs`（356 行）共享类型、常量、引用计数；`Task` 新增 `log_bytes` 字段
  - `capability.rs`（324 行）独占 `CAP_STAMPS`
  - `task.rs`（391 行）独占 `TASKS`、`STATS_*`、等待队列
  - `ipc.rs`（152 行）独占 `ENDPOINTS`
  - `notify.rs`（173 行）独占 `NOTIFICATIONS`
  - `irq.rs`（83 行）PLIC 常量与寄存器访问
  - `space.rs`（235 行）独占 `ADDRESS_SPACES`
  - `syscall.rs`（76 行）系统调用分发与 `sys_log`
- `kernel/users/init.rs` 缩到 27 行，只负责把验收套件作为模块引入并转交 `acceptance::run()`；验收策略全部迁到 `kernel/tests/acceptance.rs`（741 行）。
- 五个测试镜像从 `kernel/users/` 迁到 `kernel/tests/users/`，`build-standalone.sh` 的服务循环随之调整。

---

## 2. 并发与同步：拆分单一大锁

**问题**：控制台输出与内核对象状态共用同一把锁，慢速串口 I/O 会阻塞所有 hart 的对象操作。

**改动**：

- 新增 `kernel/sync.rs`：用 FIFO ticket 自旋锁（`next`/`owner` 两个 `AtomicUsize`）替换原来的 test-and-set，避免 barging 与饥饿。
- `kernel/main.rs` 拆成两把锁：`KERNEL_LOCK`（对象与调度器状态）与 `CONSOLE_LOCK`（SBI 串口）。锁顺序固定为 `KERNEL_LOCK → CONSOLE_LOCK`，控制台锁持有期间绝不反向取内核锁。
- `sys_log`（`kernel/objects/syscall.rs`）在 `KERNEL_LOCK` 下把缓冲区拷到本 hart 内核栈，**释放** `KERNEL_LOCK`，在 `CONSOLE_LOCK` 下输出整行，再重新取回 `KERNEL_LOCK`。窗口期内当前任务仍为 Running，其他 hart 无法 `finish_task_locked` 它，也无法修改它的 AS（`as_busy_other_hart` 返回 `ERR_BUSY`）。
- 新增 `LogLine`（内核 256 字节 / 用户 192 字节缓冲）：一条日志在单次 `CONSOLE_LOCK` 临界区内整行发出，不同 hart 的行不会拆开或交错。
- 退出日志过滤：零退出码的非 init 任务不再打印，串口行数从 604 降到 2。

---

## 3. 第一轮安全修复

### 3.1 销毁当前 AS 前先切回内核页表

`finish_task_locked` 会 `destroy_address_space`，若当前 hart 的 `satp` 仍指向该根页表，就会释放正在使用的页表。

- `kernel/main.rs:563`（`kill_pending` 路径）、`kernel/main.rs:652`（用户态 fault 路径）：在 `finish_task_locked` 前调用 `switch_address_space(kernel_root())`
- `kernel/objects/task.rs:228` 的 `sys_exit`：同样先切回内核页表

### 3.2 强制 W^X

- `kernel/memory.rs:204` `user_pte_flags` 拒绝 `PROT_WRITE | PROT_EXEC`，返回 `ERR_INVAL`
- 新增 `PAGE_EXEC_MAPS: [u32; ARENA_PAGES]` 与 `frame_exec_map_inc/dec`、`frame_exec_mapped`
- `kernel/objects/space.rs:84` `sys_frame_write` 在帧存在可执行映射时返回 `ERR_BUSY`
- `sys_map`/`sys_unmap`/`sys_protect`/`destroy_address_space` 同步维护计数；帧释放时清零

### 3.3 引用计数溢出不再 panic

- `PAGE_REFS` 从 `u16` 改为 `u32`，新增 `MAX_FRAME_REFS = 1 << 20`（`kernel/memory.rs:41`）
- `frame_ref_inc` 返回 `bool`，越界或溢出返回 `false` 而不是 panic
- `obj_ref_inc`（`kernel/objects/mod.rs:227`）改为返回 `bool`；`cap_alloc_locked` 在失败时返回 `ERR_NOMEM`
- `sys_map` 先 `frame_ref_inc` 再 `map_user`，映射失败时回滚引用

### 3.4 root authority 不变量

`kernel/objects/capability.rs`：

- `cap_remove_locked:133` 拒绝删除 `KIND_AUTHORITY`（`SYS_CAP_DELETE` 返回 `ERR_BADF`）
- `sys_derive:185`、`sys_cap_grant:291` 对 authority 返回 `ERR_PERM`
- `allowed_rights:71` 对 authority 返回 `None`，封死绕过路径

### 3.5 `SYS_LOG` 配额与控制字符过滤

`kernel/objects/syscall.rs`：

- 每任务 `log_bytes` 配额 `MAX_LOG_BYTES_PER_TASK = 8192`（第 6 行），超出返回 `ERR_PERM`
- 非打印字符（除 `\n` `\r` `\t` 和 `0x20..=0x7e`）替换为 `?`，过滤终端控制序列
- `Task.log_bytes` 在任务槽回收时清零

### 3.6 U-mode 返回时的 `sstatus`

`kernel/main.rs:181` 把写死的 `li t0, 0x20` 改为 `li t0, 0x200000020`，显式设置 `UXL=2`（64 位 U-mode），避免在真实硬件上写入保留值 `UXL=0`。

### 3.7 验收状态语义

`bad` / `status` 现在只反映初始任务（槽 0）的非零退出；子任务以退出码 42 结束属于正常任务状态传递。验收从 `bad=1 status=2` 变为 `bad=0 status=0`。

---

## 4. 第二轮独立审计修复

### 4.1 空闲 hart 无法接收中断（严重）

陷阱入口硬件会清空 `sstatus.SIE`，内核没有任何地方重新打开它，因此 hart 在 S-mode 空闲自旋时**不会陷入**。后果：驱动任务阻塞在 `SYS_NOTIFY_WAIT`、且没有其他可运行任务时，委托中断一直挂起，内核立刻判定 `AISTA_DEADLOCK` 并关机——整套 `SYS_IRQ_CREATE` + `SYS_NOTIFY_ACK` 机制在真实场景下不可用。

- 新增 `kernel/objects/irq.rs:78` `poll_idle_external_irq_locked`：轮询本 hart 的 PLIC claim 寄存器（无挂起时返回 0、无副作用），有挂起时走与陷入完全相同的 claim/disable/complete/signal 路径
- 接入点：`kernel/main.rs:531`（`start_hart` 空闲循环）、`kernel/main.rs:687`（`trap_handler` 空闲循环），都在重新取得 `KERNEL_LOCK` 之后

### 4.2 `kill_pending` 在目标转入阻塞/让出时丢失（严重）

`SYS_TASK_KILL` 对运行中目标只置 `kill_pending` 并发 IPI，靠目标下次陷入生效。若目标恰好先 `ecall` 进入阻塞系统调用：此时目标 hart 在 S-mode 关中断、IPI 挂起；系统调用把状态改成 Blocked 后清掉 `HART_CURRENT`，hart 换别的任务并 `sret`——挂起的 IPI 落到**新任务**身上，被杀任务的 `kill_pending` 永远无人检查，该任务连同它持有的端点/通知等待引用和地址空间永久滞留。

- `kernel/main.rs:612`：`sys_dispatch` 返回后，若 `kill_pending` 已置位且状态不再是 `Running`/`Unused`/`Dead`，先 `switch_address_space(kernel_root())` 再立即 `finish_task_locked(..., Killed)`。同时覆盖 `SYS_YIELD`。

### 4.3 `SYS_UNMAP` 泄漏空页表页（严重，可耗尽物理页池）

原 `unmap_user` 只清叶 PTE，从不回收上级页表页。持有 AS + Frame 能力的任务只要把**同一个帧**映射到 N 个各需独立 level-0 页表的 VA 再全部 unmap，就能在自身不占用任何帧的情况下永久泄漏 N 个页表页，足以让后续所有 `SYS_FRAME_ALLOC` / `SYS_AS_CREATE` 返回 `ERR_NOMEM`。

- `kernel/memory.rs:315` `unmap_user` 改为自行走三级路径：清叶后若 level-0 表变空则回收并清 level-1 项，level-1 也空则一并回收（`table_is_empty:348`）
- 恒等叶（`vpn2 == 0` / `vpn2 == 2`）因为本身是叶项，不会被动到

### 4.4 `SYS_UNMAP` 泄漏 AS 独占的裸页

引导镜像页和引导栈页是裸页（`PAGE_IS_FRAME == false`），原 `sys_unmap` 只处理帧，非帧叶子解映射后既不归还也不记账。

- `kernel/objects/space.rs:189`：非帧叶子调用 `raw_free`，与 `destroy_address_space` 的处理保持一致

### 4.5 逐字节遍历页表放大持锁时间（可用性）

`user_range_ok` 和两个 copy 函数原本对**每个字节**做一次完整三级页表遍历。`SYS_FRAME_WRITE` 4096 字节约 2.4 万次 volatile PTE 读，而且全程持有 `KERNEL_LOCK`、S-mode 关中断——一个任务可以靠紧凑循环长时间独占内核锁饿死其他 hart。

- `kernel/memory.rs:478` 新增 `page_run(va, len)`：同页所有字节共享同一个叶 PTE，因此范围校验与拷贝都按页段进行（最坏情况从 ~2.4 万次遍历降到 ~24 次）
- `copy_from_user` / `copy_to_user` 改为页段循环，保留"先整体校验再写"的语义，不会留下半截写入
- `kernel/objects/space.rs:101` `sys_frame_write` 同样改为页段复制

---

## 5. 验收套件

`kernel/tests/acceptance.rs` 新增两项测试：

- `test_security_invariants()`：root authority 删除返回 `ERR_BADF`、派生返回 `ERR_PERM`；`PROT_WRITE|PROT_EXEC` 映射返回 `ERR_INVAL`；可执行帧上的 `SYS_FRAME_WRITE` 返回 `ERR_BUSY`；清理后资源正常回收
- `test_page_table_reclaim()`（第 679 行）：把同一帧映射到 400 个各需独立 level-0 页表的 VA 再全部 unmap，随后在 AS **仍存活**的情况下再映射 400 个新帧；若 unmap 未归还空页表页，ARENA 会在此处耗尽

`kernel/test-qemu.sh` 增加 `init: page table reclaim passed` 与 `init: security invariants passed` 两条串口断言，并要求 `bad=0 status=0`。

---

## 6. 验证结果

- 构建无警告（`bash kernel/build-standalone.sh`）
- `-smp 1/2/4` 全部通过：

  ```text
  init: memory, frames and task lifecycle reclaim passed
  init: page table reclaim passed
  init: irq delegation bookkeeping passed
  init: security invariants passed
  init: all checks passed
  aista: exit task=0 code=0
  AISTA_DONE exited=607 faulted=2 killed=2 bad=0 harts_used=4 status=0
  QEMU_SMOKE_OK harts=[1 2 4]
  ```

- 回归测试有效性已验证：临时禁用页表回收后重跑，得到 `init: FAILED frame alloc rc=18446744073709551604`（即 `ERR_NOMEM`）、`bad=1 status=2`，脚本按预期失败
- 48 次跨 `-smp 1/2/3/4` 的独立启动，0 异常（无 panic / deadlock / FAILED / 计数偏差），总耗时 20 秒；空闲 PLIC 轮询没有引入可观测延迟
- 宿主库（`src/`，与 `kernel/` 独立）未受影响

---

## 7. 复查后确认不可达、未改动的项

- **`sys_task_wait` 不持有目标 TCB 引用**：等待者只能在目标存活时阻塞（`sys_task_wait` 对 Dead 立即返回、对 Unused 由 `object_alive` 返回 `ERR_BADF`），而目标死亡时 `finish_task_locked` 会扫描全部 `BlockedWait` 唤醒等待者。目标槽位只有在 Dead 且无 cap 时才回收，此时已无等待者，因此不存在 stale wait。
- **全部 `panic!` 路径**（refs 下溢、endpoint finalized with waiters、`destroy_as: dangling leaf`、`raw_free: bad page` 等）：按引用计数不变量逐条推导均不可达；且 panic 在持 `KERNEL_LOCK` 时只取 `CONSOLE_LOCK`（符合锁序）后关机，不会死锁。
- **`vpn2 == 0` 低端 MMIO 恒等叶**：与 `vpn2 == 2` 一样是叶项，`map_user` / `unmap_user` 的 `is_leaf` 检查会拒绝，不会被用户覆盖或回收。
- **算术溢出**：构建开启 `-C overflow-checks=on`，所有用户可控算术（`offset`/`len`、`ptr + len`、`refs + 1`）都有前置边界或 `checked_add` / `saturating_add`。

---

## 8. 仍然存在的架构边界

已写入 `README.md` 与 `docs/MICROKERNEL.md`，不作为可利用漏洞处理：

- 任务、能力、IPC 与内存对象仍由单一 `KERNEL_LOCK` 保护（只把控制台拆出去），非可扩展多核；系统调用全程在 S-mode 关中断下执行，最长路径决定最坏持锁时间。
- 未实现跨 hart TLB shootdown：单任务单 AS 归属 + 修改他 hart 运行中 AS 返回 `ERR_BUSY` + 每次切换 `satp` 时 `sfence.vma`，当前架构下没有 stale TLB 路径。
- W^X 是**逐映射**的：同一帧可在两个 AS 中分别以 RW 和 RX 映射，`PAGE_EXEC_MAPS` 只拦内核中转的 `SYS_FRAME_WRITE`，不拦经 RW 映射的直接写（需两个任务各自持有对应权限的 Frame cap）。
- `trap_restore` 写入固定 `sstatus`，U-mode 的 `sstatus.FS` 恒为 0，浮点指令会以非法指令故障结束。
- 引导镜像整段按 RX 映射，镜像内 `.data` / `.bss` 在 U-mode 只读；当前 `init` 无可变静态区，一般用户镜像需自行用 `SYS_FRAME_ALLOC` + `SYS_MAP` 建立可写数据段。
- 固定资源上限、无动态堆；外部中断通路只做机制级书签验证，未接真实驱动，未验证中断风暴/多源优先级/设备复位。
- 无形式化验证、无 fuzz/litmus 测试、无真实硬件验证。
- `status_exit` 掩掉高 32 位，init 退出码 ≥ 2^32 会被当作 0；init 持有 root authority，非提权路径。
- `notify_signal_locked` 用 `irq & 63` 位，source ≥ 64 时位号复用；每个通知只绑一个 source，无实际歧义。
