# aistaCore RV64 微内核：设计与 ABI

本文件对应当前主线 `kernel/`（2026-12-19 中期复核，提交 `aceb1ff` 之后未改变 ABI）。它不再描述早期 0.3 快照。唯一机器可读的调用号/权限/错误值来源是 `kernel/abi.rs`；实现位于 `main.rs`（启动/陷阱/调度/TLB）、`memory.rs`（Sv39/帧/复制）、`objects.rs`（能力/对象/IPC）；SDK 在 `users/aista_sdk.rs`。

## 1. 边界与资源

- S-mode 只保留不能安全移出的机制：启动/每 hart 陷阱栈与计时器、SBI、Sv39 页表/页帧/拷贝校验、TCB/调度/同步 TLB shootdown、能力表/对象状态机、端点/通知/Reply、PLIC claim/complete 与中断通知。内核不解析 ELF、无文件系统/网络/POSIX/设备业务驱动。
- U-mode `init` 选择装载布局并启动其他镜像；真实 U-mode UART 驱动/服务/客户端通过同一 syscall/SDK 路径运行。普通内核只嵌入 init；没有通用动态加载器或内核模块 ABI。
- 编译期上限（`objects.rs`）：`MAX_HARTS=4`，每 hart 16 KiB 陷阱栈；`MAX_TASKS=16`、`MAX_CAPS=64`、`MAX_ENDPOINTS=32`、`MAX_NOTIFICATIONS=32`、`MAX_AS=24`、`MAX_REPLIES=32`、`MAX_MMIO=16`、`MSG_DEPTH=2`、`MAX_MSG_CAPS=2`；普通内联消息 32B。用户页帧来自 `ARENA_PAGES=512`（2 MiB）静态池，页表原页也出自此池。TCB/端点/通知/AS 描述符、内核栈、消息槽是静态 BSS，不是用户供给内存；不要把帧捐赠 bank 解读为整个内核可替换分配器。
- 全局 `KERNEL_LOCK` 串行化所有共享内核状态；用户任务在锁外并行，最多四 hart。这是正确性过渡方案，不是可扩展性结论。

## 2. 地址空间、页帧与同步 TLB

- 内核 root 只映射低端 MMIO 与 RAM 的 S-only 恒等大页；用户 AS 另建低位 Sv39 页表。`SYS_MAP` 仅映射用户页且要求 frame cap 权限覆盖请求 prot；`PROTECT` 只能降权；`UNMAP` 回收 PTE 与帧引用前完成危险转换的同步失效。
- 帧/AS/页表页引用计数；帧还可“捐赠”进仅剩所有权引用的 reusable bank，之后可重新分配。仍被 PTE、别名或能力引用的帧拒绝捐赠。AS 最后引用销毁时递归回收页表并递减映射帧；cap 的权限引用与 PTE 的映射引用独立，撤销委派 cap 不破坏既有映射（Case5）。
- 代际协议：修改映射的 hart 在锁内本地刷新，递增全局 TLB 代际并向所有在线其他 hart 发 IPI；目标 hart 在安全点执行 `sfence.vma` 后 Release 发布 ACK。持锁等待前所有自旋路径服务挂起刷新，避免“持锁者等 ACK、目标等锁”。危险回收/覆写只在所需 ACK 完成后发生，不以永久 BUSY 替代。ADR 0003；缺口是尚无强制任务迁移定向/系统化压力证明。
- 用户复制/日志/scalar 输出逐页走 `translate_user` 检查 U 位、叶项和读写/执行权限；S-mode 不启用 SUM。失败返回 `ERR_FAULT`。

## 3. 能力、对象与撤销

- 每任务 64 槽，cap 记录 kind、对象索引、对象 generation、slot generation/stamp、rights 与父来源 `(task,slot,stamp)`。创建/派生返回的句柄编码低 8 位槽和位 16..47 的槽 stamp（`SYS_CAP_RESOLVE=41` 可显式解析当前标签）；删除、移动或消耗后槽 stamp 递增，旧带标签句柄立即 BADF，槽被合法复用后新手柄标签不同。为兼容旧调用，无标签槽号仅在某任务某槽首次安装（stamp==1）时有效。`SYS_CAP_SEND_TAGGED=42` 接受 u64 标签句柄数组并原子转移；旧 `SYS_CAP_SEND` 的 u16 原始槽接口只在源 stamp==1 时接受。接收方在目的槽重新安装能力后，通过 `SYS_CAP_RESOLVE(slot)` 取得当前标签；SDK 的发送/接收已迁移到该路径。错误类型、权限不足、越权派生/授权仍 fail closed。
- `DERIVE` 在调用者表内派生子集权限；`CAP_GRANT(tcb,dst,src,rights)` 需 `RIGHT_GRANT` 并检查目标槽忙/权限，全部成功才安装。`CAP_DELETE` 删除单枚（root 禁止）；`REVOKE(root)` 按来源戳闭包删除所有任务中的活后代、保留根，释放引用但不会拆掉其他独立引用仍钉住的资源。
- 对象种类：AUTHORITY(1)、ENDPOINT(2)、NOTIFICATION(3)、AS(4)、TASK(5)、FRAME(6)、一次性 REPLY(7)、MMIO(8)。Task 状态含 Created/Ready/Running/BlockedSend/BlockedRecv/BlockedNotify/BlockedWait/BlockedReply/Dead（精确枚举见 `kernel/objects.rs:113-124`）；等待图由任务等待链与对象等待队列管理，`TASK_WAIT` 环拒绝且不留下半阻塞；退出/杀死/故障清理所有队列/回复/能力/AS 引用并唤醒父等待者。
- 通知为 64 位 word；`WAIT_MASK` 按掩码阻塞消费，`POLL` 非阻塞，多等待者按各自 mask 竞争消费；退出清理等待引用。
- MMIO 能力由 authority 的 `RIGHT_ALLOC_MMIO` 创建，只允许受控低端设备窗口；`MMIO_MAP` 强制 U 页映射和授权 prot，映射变更同样进入全局 shootdown。PLIC 中断绑定通知，必须先 claim/处理再 ack/complete，驱动死亡解绑并允许重启。


### 3.1 对象生命周期与线性化边界（实现审计表）

下表是对当前代码的审计摘要，不是形式化证明。除 §5 的两个只读快路径外，对象表、能力表、等待队列与页表结构的变更都在内核全局锁内提交；TLB 等锁路径先服务 shootdown。客户机观察点在释放锁并返回/切换到 U-mode 后生效。持有能力引用不等同于拥有对象使用权：每次调用仍检查有效标签、对象种类、世代与权限。

| 对象 | 状态/所有权字段 | 合法转移（实现入口） | 回收与可观察失效 |
|---|---|---|---|
| Task | `Unused → Created → Ready ↔ Running`；阻塞态 `BlockedSend/Recv/Notify/Wait/Reply`；终态 `Dead`；`refs` 含调度器引用及能力引用 | `task_create` 建 Created；`task_start`→Ready；调度器选中→Running；yield/时间片/软中断→Ready；阻塞调用入队并置对应 Blocked；完成/唤醒→Ready；`task_wait` 可阻塞于 BlockedWait；`exit` 或 `kill`→Dead；Running 被杀先置 `kill_pending` 并 IPI，在目标下次陷阱由内核完成终止 | `finish_task_locked` 解绑等待、释放能力与 AS 所有权/引用、记录退出状态并唤醒 waiter；能力引用使 Dead TCB 保留为僵尸，最后引用释放后槽可复用，世代递增、旧标签拒绝 |
| Capability/槽 | 每槽 valid、对象种类/索引/世代、权限、槽 stamp；来源 `(task,slot,stamp)` | 创建/派生/显式解析/授权安装得到带标签句柄；发送/调用时在最终成功路径原子移动并清源槽；`CAP_DELETE` 删除非根；`REVOKE(root)` 删除来源闭包中的活后代而保留根 | 删除、移动、消耗、撤销或任务清理后标签失效；世代/槽戳不符拒绝；对象引用随活能力持有/释放；根撤销与最终提交在全局锁下线性化，失败不半移动多能力 |
| Endpoint/Reply | Endpoint 有世代、引用、有界消息队列及收发等待队列；Reply 有 caller、回复/取消标志 | Endpoint 由 authority 创建；发送在直接交付/入队/阻塞间择一；接收在取消息/接受发送者/阻塞间择一；Call 创建一次性 Reply 并移交给服务；服务 `REPLY` 只允许一次回复并唤醒调用者；调用者取消/死亡使在途 Reply 失效 | 成功回复或显式取消后重放拒绝；端点死亡/清理由对象引用及队列清理决定；回复缓冲的用户复制失败保持调用仍在队列可重试（测试钩子验证），失败路径不能既交付又保留 |
| Notification | 世代、引用、64 位 word、等待队列、绑定 IRQ | authority/IRQ 绑定创建；signal 原子 OR 并唤醒满足 mask 的等待者；wait 消费满足位、超时/条件由用户态实现；masked wait 与多 waiter 竞争在锁内结算 | 最后一个引用释放时禁用绑定 IRQ 并清等待引用；阻塞任务死亡从队列移除；旧世代/被撤销标签失效 |
| AddressSpace | 世代、引用、Sv39 根、owner task、映射项、全局 TLB 代际 | authority 创建；MAP/UNMAP/PROTECT/MMIO_MAP 检查能力、范围与冲突并更新页表；PROTECT 只允许降权子集；共享 AS 的映射变化触发同步 shootdown | owner 退出或最后引用释放后，在确认其他 hart 已刷新后销毁用户页表并释放页帧/中间表引用；仍在线任务不能借用永久 BUSY 绕过刷新 |
| Frame/MMIO | 对象世代、引用；页帧还记录分配/映射/内核 ARENA 来源；MMIO 固定受控窗口 | 页帧分配/捐赠/映射增加对应引用，解除映射/删除能力/销毁 AS 释放引用；MMIO 能力仅覆盖批准窗口，按授权 prot 强制 U 映射；映射与取消映射均进入 shootdown | 页帧引用归零且所有危险映射已全局失效后归还 ARENA；MMIO 引用归零后可复用，旧带标签句柄因世代/槽戳失效；内核不会在未确认刷新时覆写旧映射帧 |

仍缺逐对象时序图、弱内存模型形式化或自动化状态机模型检查；这些缺口保留在 R-14/G1 的未完成项中。

## 4. 系统调用 ABI

`ecall`：号在 `a7`，参数 `a0…a4`，返回值写 `a0`（`isize`；负值为错）。**所有接收能力句柄的参数使用 64 位带标签句柄**（低 16 位槽、上部槽 stamp；由创建/派生/接收/授权返回，或由 `CAP_RESOLVE` 显式解析当前本地槽）。裸槽只在首次安装（`stamp==1`）兼容；删除、移动或槽复用后旧标签和旧裸槽均拒绝，错误为 `ERR_BADF`。`CAP_GRANT` 的 `dst_slot`、`RECV_REPLY`/`RECV_CAPS` 的目的槽是裸槽索引，返回值/接收安装后必须使用内核返回或解析出的当前标签。错误：`ERR_PERM=-1`、`ERR_NOENT=-3`、`ERR_BADF=-9`、`ERR_AGAIN=-11`、`ERR_NOMEM=-12`、`ERR_FAULT=-14`、`ERR_BUSY=-16`、`ERR_INVAL=-22`、`ERR_NOSYS=-38`。私有未授权调用返回 NOSYS/INVAL；不是每个错误组合都在每个号上穷举，G1 合同审计仍未关闭。

| 号 | 名称 | 参数 (a0…a4) | 语义/结果 |
|---:|---|---|---|
| 1 | LOG | ptr,len | 校验后向串口输出，len≤512 |
| 2 | EXIT | code | 记录状态并终止任务 |
| 3 | YIELD | — | 当前 Running→Ready 后重调度，恢复时返回 0（陷阱路径须写回 Ready 任务结果） |
| 4 | ENDPOINT | auth | 消费 authority 新建端点，返回带标签 SEND\|RECV cap |
| 5 | DERIVE | old,rights | 对当前有效句柄派生非空权限子集，返回新标签 |
| 7 | SEND | ep,ptr | 发送 32B；可能阻塞或失败 |
| 8 | RECV | ep,ptr | 接收 32B；空则阻塞 |
| 9 | NB_RECV | ep,ptr | 非阻塞接收，空返 AGAIN |
| 10 | HARTID | — | 当前物理 hart id（0..3） |
| 11 | CAP_DELETE | handle | 按标签删当前任务单枚 cap，root 拒绝/旧标签 BADF |
| 12 | REVOKE | handle | 按标签递归撤销活后代，保留根 |
| 13 | CAP_GRANT | tcb,dst_slot,src,rights | 源用标签，授权到目标裸空闲槽，成功返回目标新标签 |
| 14 | AS_CREATE | auth | 新 AS cap（MAP\|UNMAP\|PROTECT） |
| 15 | FRAME_ALLOC | auth | 分配清零帧，返回 R\|W\|X\|DONATE 等 frame cap |
| 16 | FRAME_WRITE | frame,ptr,len,off | frame 用标签；校验用户源后写帧，不改映射，长度/偏移不跨页 |
| 17 | MAP | as,frame,va,prot | 两能力用当前标签；映射一页并取映射引用，权限须为源能力子集 |
| 18 | UNMAP | as,va | 解除一页，所有在线 hart 完成 TLB 失效后减引用，可返回错误 |
| 19 | PROTECT | as,va,prot | 只降权，跨 hart 同步失效完成后返 |
| 20 | TASK_CREATE | auth,as,entry,sp,arg | 两能力用标签；绑定 AS 创建 Created TCB 并返回 TCB 标签，AS 可供后续共享 |
| 21 | TASK_START | tcb | tcb 用标签，Created→Ready |
| 22 | TASK_WAIT | tcb,out | tcb 用标签，阻塞等退出并写 u64；环 BUSY |
| 23 | TASK_KILL | tcb | tcb 用标签；杀目标，Running 置 kill_pending 并 IPI |
| 24 | NOTIFY_CREATE | auth | 新通知 cap |
| 25 | NOTIFY_SIGNAL | notif,bits | OR 入 word 并按等待者掩码交付 |
| 26 | NOTIFY_WAIT | notif,out | 阻塞等非零 word，消费并返 u64 |
| 27 | IRQ_CREATE | auth,irq | 绑定 PLIC 源到新通知 |
| 28 | NOTIFY_ACK | notif | IRQ 通知 ack/complete 再使能；普通通知 INVAL |
| 29 | NOTIFY_WAIT_MASK | notif,out,mask,flags | flags=0 阻塞/1 轮询，按 mask 消费 |
| 30 | NOTIFY_POLL | notif,out,mask,unused | mask 轮询；非零 a3 应拒绝 |
| 31 | CALL | ep,send_ptr,recv_ptr | ep 用标签；发 32B 阻塞调用，一次性 Reply 到达后用户结果写回 |
| 32 | RECV_REPLY | ep,out,slot | 收调用消息并在指定空槽安装 Reply；错误不吞调用 |
| 33 | REPLY | reply,ptr | reply 用标签；校验用户请求，至多一次回复；旧/伪造/已取消失败且不重复回复 |
| 34 | CAP_SEND | ep,msg,handles,count | ep 用标签；旧接口，handles 为 u16 裸槽且仅 stamp==1 可移动；原子随 32B 消息发送 |
| 35 | RECV_CAPS | ep,msg,slots,slot_count | ep 用标签；slots 为裸目的槽，数量须等于消息携带数；成功返回安装数并重新生成当前标签；失败整体回滚 |
| 36 | FRAME_DONATE | frame | frame 用标签；仅将无别名/活 PTE 的帧还给用户可复用 bank，失败不改归属 |
| 37 | MMIO_CREATE | auth,base,pages | 受权限检查创建设备 MMIO cap |
| 38 | MMIO_MAP | as,mmio,va,prot | 两能力用标签；映射设备页，prot 受限，走同步 shootdown |
| 39 | RDTIME | — | 只读虚拟单调 ticks（基准用，无副作用） |
| 40 | TEST_FAULT | — | 仅 `aista_fault_suite` 测试内核存在；全零参数 arm 一次用户复制故障，其余构建返 NOSYS |
| 41 | CAP_RESOLVE | slot | 裸槽只在此显式解析入口接受；有效当前槽返回新带标签句柄，空槽 BADF |
| 42 | CAP_SEND_TAGGED | ep,msg,handles,count | ep 用标签；handles 指向 count 个本机当前标签（小端 u64），全部校验并原子移动后随 32B 消息发送，失败不改能力/队列 |
| 43 | SCHED_POLICY | auth,mode | 需携带 `RIGHT_ALLOC_TASK` 的 authority；mode=0 轮转（默认）/1 固定优先级（每 hart 在就绪任务中取最高 priority，平手轮转），其他值 INVAL |
| 44 | TASK_PRIORITY | tcb,priority | tcb 用当前标签且需 TCTL；priority 0..=7，范围外 INVAL，Dead/空槽 BADF；轮转策略忽略该值，固定优先级策略在下一次选中时生效 |
| 45 | ACCOUNTING | — | 只读固定池快照；五个参数必须全零否则 INVAL；返回小端打包字节：tasks,endpoints,notifications,address_spaces,frames,arena_pages,0,0 |
| 46 | UNTYPED_CREATE | auth,pages | 需携带 `RIGHT_ALLOC_UNTYPED` 的 authority；划拨 `1..=64` 连续物理页创建 `KIND_UNTYPED` 能力（`RIGHT_RETYPE\|RIGHT_DONATE`） |
| 47 | UNTYPED_RETYPE | untyped,obj_kind,param | 从 `untyped`（需 `RIGHT_RETYPE`）原子重类型为 `OBJ_FRAME`/`OBJ_UNTYPED`/`OBJ_AS`/`OBJ_ENDPOINT`/`OBJ_NOTIFICATION`，失败全回滚；销毁释放全部剩余页与 slab |
| 48 | ACCOUNTING_INFO | out,len | 校验用户缓冲（`len == 128`）后写入完整 `AccountingInfo`（版本、全部对象池、页表页、用户帧、捐赠池、Untyped 预留页及静态栈/对象池字节数） |
| 49 | TASK_AFFINITY | tcb,hart_mask | tcb 用当前标签且需 TCTL；`hart_mask=0` 表示任意在线 hart，非零掩码须与在线 hart 有交集否则 INVAL；目标运行在被禁核时发 IPI 强制迁移 |
| 50 | FRAME_DMA_ADDR | auth,frame | 需携带 `RIGHT_DMA` 的 authority 与具备读写权限的 Frame 能力；返回该钉住页帧的物理 DMA 总线地址（普通任务无 `RIGHT_DMA`，不可获知物理地址） |

编号 6 及 46 以上未使用（测试专用 40 在普通构建返回 NOSYS）。`MAX_MSG_CAPS=2`、`MSG_DEPTH=2`、消息 32B，Reply 一次性且不可转发；能力随消息移动而非复制，失败保持全有或全无。发送到阻塞接收者、队列满时发送阻塞、接收者故障等路径的具体状态清理见 `objects.rs` 与实施日志；本表与 `kernel/abi.rs` 的 1..45 号常量、`objects.rs` dispatch 已对齐；它仍不是每个调用×每种失败组合的穷举错误矩阵，G7 未签收。

### 4.1 负返回值约定（机器核对）

系统调用成功返回非负值；失败返回以下负错误码。错误路径不得同时交付消息/配额或删除能力。此表只定义数值约定；每个调用接受哪些错误、检查顺序和失败后对象状态仍须逐项审计，不能由本表推断。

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

## 5. 调度、中断与当前验证边界

- 每 hart 在定时器（约 10 ms QEMU 时间片）/软件 IPI/外部中断/同步 syscall 返回路径持全局锁更新 TCB 与选择 Ready 任务；切 AS 写 `satp` 并本地 `sfence.vma`。无亲和性、优先级、用户调度策略或可替换调度器。
- 外部中断：S-mode 读 PLIC claim，按 IRQ 绑定的通知发位；绑定/解绑/确认和 U-mode MMIO 分发由 cap 强制。真实 16550 UART 发送、PLIC 中断发送、socket RX 唤醒及驱动死亡重启已在 QEMU `-smp 1/2/4` 实跑；仍只一个设备，无 DMA/IOMMU/通用驱动框架或 E3。
- 服务：SDK 的 Cap/RPC/一次性 Reply/通知/Frame/AS/typed KV/Audit；固定 8 项 KV 服务在每次请求前调用独立审计服务，普通客户端与服务间的在途死亡返回 NoEntry，经控制端点接收新实例降权能力；共享帧客户端/服务各自映射同一帧做零拷贝原地校验。没有通用服务监督、版本 ABI 冻结或生产加固。
- 验证：普通 smoke 1/2/4、四核 8 次 stress、UART RX、opt-in fault suite、IPC 基线；详见实施日志与 `docs/evidence/`。G1 强制迁移/全路径故障注入、G6 一致收益优化与 E3、G7 最终干净复跑均未完成；本设计与 ABI 不得被宣传为 v1.0 已验收。
## 调度机制与可切换策略

内核只实现可信的 trap frame、抢占时间片与每 hart 选取就绪 TCB 的机制；策略是独立的
`SCHEDULER_POLICY`（`kernel/main.rs`）。默认 `0=RoundRobin` 保持原有行为并忽略优先级。
`SYS_SCHED_POLICY=43` 由携带 `RIGHT_ALLOC_TASK` 的 authority 在运行时选中
`1=FixedPriority`；`SYS_TASK_PRIORITY=44` 用 TCTL 能力设置存活 TCB 的 0..=7 权重。
固定优先级下每个 hart 在就绪任务中选择最大 priority，平手沿用原轮转游标；它不是
全局优先级屏障，空闲 hart 可同时运行较低权重任务。优先级是调度策略元数据，不授予
任何能力/内存权限。init 在切到固定优先级前已创建新任务权重为 0，自身权重为 7；普通
验收测试会切到模式 1，用三个 guard 负载占住可能空闲的 hart，验证高权重探针先于 init
的唤醒通知被调度、低权重任务尚未运行且之后仍能完成，最后恢复模式 0。该测试是 QEMU
E2 策略机制证据，不是实时性/优先级反转或全负载调度公平性证明；用户态可下载策略者
和内核态独立策略模块尚未实现。

## 只读观察系统调用的无锁快路径

`SYS_HARTID` 与 `SYS_RDTIME` 不读写任何共享内核对象。`trap_handler` 在 U-mode
ecall 入口直接返回调用 hart 号或读取 time CSR 并推进 `sepc`，不再获取全局对象锁；
其余系统调用仍持锁。定时器/IPI 抢占路径不变，挂起杀死在下一次定时器/IPI trap
被观察。QEMU 前后对照及中心值见 `docs/evidence/perf/ipc-fastpath.md`；该优化不改变
IPC/RPC 的全局锁边界，也不构成硬件性能结论。
