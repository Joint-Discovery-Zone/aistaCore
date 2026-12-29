# aistaCore v1.0.0 冻结 ABI 完整契约矩阵（R-27 / R-28）

- **ABI 版本**：`ABI_VERSION = 0x0001_0000`（v1.0.0）
- **单一事实来源**：`kernel/abi.rs`
- **机器校验**：`scripts/check-abi.py` 在每次回归前核对全部 49 个系统调用号（1..50，6 保留）、9 个错误码、22 个权限位、`ABI_VERSION`、`ACCOUNTING_INFO_SIZE == 128` 及 `kernel/objects/*.rs` + `kernel/main.rs` 分派入口。
- **调用约定（RV64）**：`ecall`，`a7` 为调用号，`a0..a4` 为参数，返回值写 `a0`（`isize`，非负为成功，负值为错误码）。除 `SYS_EXIT` 不返回外，其余调用均推进 `sepc += 4` 并保护所有 callee-saved 寄存器。
- **句柄编码**：64 位世代标签句柄 `handle = (stamp << 16) | slot`（低 8 位为槽 `0..63`，位 `8..15` 必须为 0，位 `16..47` 为每槽单调世代戳，位 63 为 0）。首次安装槽（`stamp == 1`）兼容裸槽值；删除、移动、消耗或槽复用后旧标签与旧裸槽均立即返回 `ERR_BADF`。

## 1. 错误码表（机器核对）

| 符号 | 数值 | 通用语义 |
|---|---:|---|
| ERR_PERM | -1 | 能力权限不足、非法提权、尝试删除根 authority 或缺少 `RIGHT_DMA` |
| ERR_NOENT | -3 | 目标映射不存在（UNMAP/PROTECT）或在途调用/回复已被取消或服务端已死 |
| ERR_BADF | -9 | 无效/过期世代标签句柄、错误对象类型、空槽或已死亡 TCB |
| ERR_AGAIN | -11 | 非阻塞操作无就绪数据或有界队列已满（不改变任何对象/能力状态） |
| ERR_NOMEM | -12 | 物理页池、Untyped 剩余页、对象池或能力槽已满（失败前完整回滚） |
| ERR_FAULT | -14 | 用户指针未映射、跨页含无权页、地址回绕或对只读页写入 |
| ERR_BUSY | -16 | 目标能力槽已被占用、PLIC IRQ 已绑定、WAIT 形成环或帧仍被别名/PTE 钉住 |
| ERR_INVAL | -22 | 参数越界、保留位非零、高位权限掩码截断、W^X 冲突、长度或对齐非法 |
| ERR_NOSYS | -38 | 未定义系统调用号或非测试内核中的 `SYS_TEST_FAULT` |

## 2. 权限位表（机器核对）

| 符号 | 掩码位 | 适用对象 |
|---|---|---|
| RIGHT_SEND | `1 << 0` | Endpoint |
| RIGHT_RECV | `1 << 1` | Endpoint |
| RIGHT_NOTIFY | `1 << 2` | Notification |
| RIGHT_WAIT | `1 << 3` | Notification |
| RIGHT_MAP | `1 << 4` | AddressSpace |
| RIGHT_UNMAP | `1 << 5` | AddressSpace |
| RIGHT_PROTECT | `1 << 6` | AddressSpace |
| RIGHT_GRANT | `1 << 7` | Task (TCB) |
| RIGHT_TCTL | `1 << 8` | Task (TCB) |
| RIGHT_READ | `1 << 9` | Frame / MMIO |
| RIGHT_WRITE | `1 << 10` | Frame / MMIO |
| RIGHT_EXEC | `1 << 11` | Frame |
| RIGHT_ALLOC_AS | `1 << 12` | Authority |
| RIGHT_ALLOC_TASK | `1 << 13` | Authority |
| RIGHT_ALLOC_FRAME | `1 << 14` | Authority |
| RIGHT_ALLOC_IPC | `1 << 15` | Authority |
| RIGHT_ALLOC_IRQ | `1 << 16` | Authority |
| RIGHT_DONATE | `1 << 17` | Frame / Untyped |
| RIGHT_ALLOC_MMIO | `1 << 18` | Authority |
| RIGHT_RETYPE | `1 << 19` | Untyped |
| RIGHT_ALLOC_UNTYPED | `1 << 20` | Authority |
| RIGHT_DMA | `1 << 21` | Authority |

## 3. `AccountingInfo` 二进制布局（`ACCOUNTING_INFO_SIZE = 128` 字节，`#[repr(C)]`）

16 个小端 `u64` 字段顺序排列：`abi_version`, `tasks_used`, `tasks_max`, `endpoints_used`, `notifications_used`, `as_used`, `replies_used`, `mmios_used`, `untyped_used`, `arena_pages_used`, `arena_pages_total`, `user_frames_used`, `pt_pages_used`, `banked_frames`, `untyped_pages_reserved`, `kernel_static_bytes`。

## 4. 逐系统调用 × 检查顺序 × 错误集合 × 原子性与线性化矩阵

锁层级缩写：`NONE`（无锁快路径）、`RD`（`KERNEL_RW.read_lock`）、`WR`（`KERNEL_RW.write_lock`）、`EP`（每端点 `EP_LOCKS[ep]`）、`NT`（每通知 `NOTIFY_LOCKS[n]`）、`RP`（每回复 `REPLY_LOCKS[r]`）、`SC`（`SCHED_LOCK`）、`CON`（`CONSOLE_LOCK`）。

| 号 | 名称 | 参数 (a0..a4) | 锁路径 | 检查顺序与可能错误集合 | 失败原子性与线性化点 |
|---:|---|---|---|---|---|
| 1 | LOG | ptr,len | RD→CON | `len>512`→`ERR_INVAL`; `copy_from_user`→`ERR_FAULT` | 先校验并复制到内核栈再释放 `RD` 写串口，失败无输出 |
| 2 | EXIT | code | WR | 无失败路径（不返回） | 在 `WR` 下解绑等待、撤销能力、释放 AS 并唤醒 `TASK_WAIT` |
| 3 | YIELD | — | RD(+SC) | 无失败路径，恒返回 `0` | 无其他就绪任务时零锁切换；否则 `SC` 下置 Ready 并重调度 |
| 4 | ENDPOINT | auth | WR | `auth`→`ERR_BADF`/`ERR_PERM`; 池满/槽满→`ERR_NOMEM` | 槽满时回滚释放新分配端点；线性化于 `WR` 释放前 |
| 5 | DERIVE | old,rights | WR | `old`→`ERR_BADF`; `rights>u32::MAX`或0或非法位→`ERR_INVAL`; 越权→`ERR_PERM`; 槽满→`ERR_NOMEM` | 拒绝高位截断；失败不增对象引用、不占槽 |
| 7 | SEND | ep,ptr | RD+EP(+SC) | `ep`→`ERR_BADF`/`ERR_PERM`; `copy_from_user`→`ERR_FAULT`; 阻塞接收者坏指针→降级 `WR` 使其 Fault | 直投或入队/阻塞在 `EP` 下原子提交；复制失败不修改队列 |
| 8 | RECV | ep,ptr | RD+EP(+SC) | `ep`→`ERR_BADF`/`ERR_PERM`; `user_range_ok`→`ERR_FAULT`; 队头含 Reply/Cap→`ERR_INVAL`; `copy_to_user`→`ERR_FAULT` | 不消费带 Reply/Cap 消息；复制失败不出队 |
| 9 | NB_RECV | ep,ptr | RD+EP(+SC) | 同 `RECV`，队空→`ERR_AGAIN` | 非阻塞，失败不入队不改状态 |
| 10 | HARTID | — | NONE | 无失败路径，返回 `0..MAX_HARTS-1` | 陷入入口纯观察，无共享内存读写 |
| 11 | CAP_DELETE | handle | WR | `handle`→`ERR_BADF`; task 0 根 authority→`ERR_PERM` | 删除槽并递增 stamp，释放 1 引用；失败不改槽 |
| 12 | REVOKE | handle | WR | `handle`→`ERR_BADF` | 在 `WR` 下按 `(parent_task,slot,stamp)` 闭包删除全部活后代、保留根 |
| 13 | CAP_GRANT | tcb,dst_slot,src,rights | WR | `tcb`→`ERR_BADF`/`ERR_PERM`; `src`→`ERR_BADF`; `dst_slot>=64`或高位/非法位→`ERR_INVAL`; 越权→`ERR_PERM`; 目标死→`ERR_INVAL`; 目标槽忙→`ERR_BUSY` | 全量校验后原子安装到精确 `dst_slot`；失败不占目标槽 |
| 14 | AS_CREATE | auth | WR | `auth`→`ERR_BADF`/`ERR_PERM`; 页池/AS池/槽满→`ERR_NOMEM` | 任一分配失败调用 `destroy_address_space` 全回收 root+L1 |
| 15 | FRAME_ALLOC | auth | WR | `auth`→`ERR_BADF`/`ERR_PERM`; 页池/槽满→`ERR_NOMEM` | 优先消费捐赠池并清零；槽满回滚帧引用 |
| 16 | FRAME_WRITE | frame,ptr,len,off | WR | `frame`→`ERR_BADF`/`ERR_PERM`; `len+off>4096`→`ERR_INVAL`; `copy_from_user_to_pa`→`ERR_FAULT` | 页级预校验后写入，失败不部分写入帧 |
| 17 | MAP | as,frame,va,prot | WR | `as`/`frame`→`ERR_BADF`/`ERR_PERM`; `prot`含 W^X 或 0 或 `W&!R`→`ERR_INVAL`; 越权→`ERR_PERM`; 未对齐/核区/已占→`ERR_INVAL`; PT不足→`ERR_NOMEM` | 中间页表失败清零父 PTE 并回收新建 PT；成功后全核 TLB shootdown |
| 18 | UNMAP | as,va | WR | `as`→`ERR_BADF`/`ERR_PERM`; 未映射→`ERR_NOENT` | 清叶 PTE 及空 L0/L1 链 → 全核 TLB shootdown → 释放空 PT 与非 IO 帧引用 |
| 19 | PROTECT | as,va,prot | WR | `as`→`ERR_BADF`/`ERR_PERM`; `prot`非法/W^X→`ERR_INVAL`; 未映射→`ERR_NOENT`; 尝试升权→`ERR_PERM` | 只降权，写 PTE 后全核同步 TLB shootdown |
| 20 | TASK_CREATE | auth,as,entry,sp,arg | WR | `auth`/`as`→`ERR_BADF`/`ERR_PERM`; `attached`满→`ERR_NOMEM`; `entry`非 RX 或 `sp`未对齐/不可写→`ERR_INVAL`; TCB/槽满→`ERR_NOMEM` | 槽满时完整回滚 TCB 与 `as.attached` 引用 |
| 21 | TASK_START | tcb | WR | `tcb`→`ERR_BADF`/`ERR_PERM`; 非 `Created`→`ERR_BUSY` | `Created→Ready` 并更新 `HART_READY_MASK` |
| 22 | TASK_WAIT | tcb,out | WR | `tcb`→`ERR_BADF`/`ERR_PERM`; 自等→`ERR_INVAL`; 形成等待环→`ERR_BUSY`; `out`坏指针→`ERR_FAULT` | 先做等待图无环检查；Dead 立即写状态，否则入 `BlockedWait` |
| 23 | TASK_KILL | tcb | WR | `tcb`→`ERR_BADF`/`ERR_PERM`; 自杀→`ERR_INVAL` | Dead 幂等返 0；Running 置 `kill_pending` 并发 IPI；其余立即终止 |
| 24 | NOTIFY_CREATE | auth | WR | `auth`→`ERR_BADF`/`ERR_PERM`; 池/槽满→`ERR_NOMEM` | 槽满回滚通知对象 |
| 25 | NOTIFY_SIGNAL | notif,bits | RD+NT(+SC) | `notif`→`ERR_BADF`/`ERR_PERM`; `bits==0`→`ERR_INVAL`; 匹配等待者坏指针→降级 `WR` 使其 Fault | 预校验匹配等待者指针后原子 OR 并按各自 mask 消费交付 |
| 26 | NOTIFY_WAIT | notif,out | RD+NT(+SC) | `notif`→`ERR_BADF`/`ERR_PERM`; `out`坏指针→`ERR_FAULT` | 等价 `NOTIFY_WAIT_MASK(mask=u64::MAX, flags=0)`；复制失败不丢位 |
| 27 | IRQ_CREATE | auth,irq | WR | `auth`→`ERR_BADF`/`ERR_PERM`; `irq==0||irq>1023`→`ERR_INVAL`; 已绑定→`ERR_BUSY`; 池/槽满→`ERR_NOMEM` | 配置 PLIC 优先级/使能/阈值=0；槽满回滚并禁用 IRQ |
| 28 | NOTIFY_ACK | notif | WR | `notif`→`ERR_BADF`/`ERR_PERM`; 非 IRQ 通知→`ERR_INVAL` | 重新使能已认领/完成的 PLIC 源 |
| 29 | NOTIFY_WAIT_MASK | notif,out,mask,flags | RD+NT(+SC) | `mask==0||flags>1`→`ERR_INVAL`; `notif`→`ERR_BADF`/`ERR_PERM`; `out`坏指针→`ERR_FAULT`; 轮询无位→`ERR_AGAIN` | 仅在 `copy_to_user` 成功后清除交集位（Site 4 故障注入验证） |
| 30 | NOTIFY_POLL | notif,out,mask,unused | RD+NT | `unused!=0`→`ERR_INVAL`; 其余同 `WAIT_MASK(flags=1)` | 非阻塞轮询，无匹配位返 `ERR_AGAIN` |
| 31 | CALL | ep,send_ptr,recv_ptr | RD+EP(+SC) | `ep`→`ERR_BADF`/`ERR_PERM`; `recv_ptr`/`send_ptr`坏→`ERR_FAULT`; 队列满→`ERR_AGAIN`; Reply 满→`ERR_NOMEM` | 原子分配 Reply；阻塞接收者存在时直投并同核 Handoff（Site 6 验证零泄漏） |
| 32 | RECV_REPLY | ep,out,slot | RD+EP(+SC) | `ep`→`ERR_BADF`/`ERR_PERM`; `slot>=64`→`ERR_INVAL`; `out`坏→`ERR_FAULT`; `slot`忙→`ERR_BUSY`; 队头含 Cap→`ERR_INVAL` | 复制成功后在精确 `slot` 安装一次性 Reply 并返回带标签句柄（Site 1 验证可重试） |
| 33 | REPLY | reply,ptr | RD+RP(+SC) | `reply`→`ERR_BADF`; `copy_from_user`→`ERR_FAULT`; 已回复/取消/调用者死→消费 cap 返 `ERR_NOENT` | `copy_from_user` 失败保留 Reply 供重试（Site 3）；成功或取消均消耗能力防重放 |
| 34 | CAP_SEND | ep,msg,handles,count | WR | `ep`→`ERR_BADF`/`ERR_PERM`; `count>2`→`ERR_INVAL`; 指针坏→`ERR_FAULT`; 源非 `stamp==1`/非叶/权威/Reply→`ERR_BADF`; 重复源→`ERR_INVAL`; 队列满→`ERR_AGAIN` | 全有或全无移动语义，任意失败不移动任何能力 |
| 35 | RECV_CAPS | ep,msg,slots,slot_count | WR | `ep`→`ERR_BADF`/`ERR_PERM`; `slot_count>2`→`ERR_INVAL`; 指针坏→`ERR_FAULT`; 队空→`ERR_AGAIN`; 数量不符/槽越界/重复→`ERR_INVAL`; 目的槽忙→`ERR_BUSY` | 全校验及 `copy_to_user` 后原子安装（Site 2 验证失败不占槽、不出队） |
| 36 | FRAME_DONATE | frame | WR | `frame`→`ERR_BADF`/`ERR_PERM`; 存在别名或活 PTE (`refs!=1`)→`ERR_BUSY` | 唯一引用原子转入内核捐赠池并递增槽 stamp；失败原句柄不变 |
| 37 | MMIO_CREATE | auth,base,pages | WR | `auth`→`ERR_BADF`/`ERR_PERM`; 非对齐/0页/>8页/越出 `0x1000_0000..0x4000_0000`→`ERR_INVAL`; 池/槽满→`ERR_NOMEM` | 槽满回滚 MMIO 对象 |
| 38 | MMIO_MAP | as,mmio,va,prot | WR | `as`/`mmio`→`ERR_BADF`/`ERR_PERM`; `prot`非法/W^X→`ERR_INVAL`; 越权→`ERR_PERM`; `va`冲突/越界→`ERR_INVAL`; PT不足→`ERR_NOMEM` | 多页中途失败回滚已映射前缀、回收空 PT 并执行 TLB shootdown |
| 39 | RDTIME | — | NONE | 无失败路径，返回 64 位单调虚拟 ticks | 陷入入口纯观察，无锁无副作用 |
| 40 | TEST_FAULT | site | WR | 非 `aista_fault_suite` 构建或 `a1..a4!=0`→`ERR_NOSYS` | 仅测试内核编译入，装填单次确定性故障钩子（site 1..6） |
| 41 | CAP_RESOLVE | slot | WR | `slot>=64`/空槽/对象已死→`ERR_BADF` | 仅解析调用者本槽当前有效世代标签，不复活旧标签 |
| 42 | CAP_SEND_TAGGED | ep,msg,handles,count | WR | 同 `CAP_SEND`，但 `handles` 为 u64 带标签句柄数组，任一旧标签→`ERR_BADF` | 全解码与叶节点校验通过后原子移动并入队 |
| 43 | SCHED_POLICY | auth,mode | WR | `auth`→`ERR_BADF`/`ERR_PERM`; `mode>1`→`ERR_INVAL` | 切换 `0=RoundRobin` / `1=FixedPriority` |
| 44 | TASK_PRIORITY | tcb,priority | WR | `priority>7`→`ERR_INVAL`; `tcb`→`ERR_BADF`/`ERR_PERM`; Dead→`ERR_BADF` | 更新权重 `0..=7`，下次固定优先级调度生效 |
| 45 | ACCOUNTING | — | WR | 任意 `a0..a4!=0`→`ERR_INVAL` | 兼容 6 字节打包快照（钳位 ≤255，完整值用 48） |
| 46 | UNTYPED_CREATE | auth,pages | WR | `auth`→`ERR_BADF`/`ERR_PERM`; `pages==0||pages>64`→`ERR_INVAL`; 连续页/池/槽满→`ERR_NOMEM` | 划拨连续物理页；槽满回滚释放全部页 |
| 47 | UNTYPED_RETYPE | untyped,obj_kind,param | WR | `untyped`→`ERR_BADF`/`ERR_PERM`; 未知 `obj_kind`或非法 `param`→`ERR_INVAL`; 余页/池/槽满→`ERR_NOMEM` | 预检空闲槽与目标池后原子重类型（支持 Frame/Untyped/AS/Endpoint/Notification） |
| 48 | ACCOUNTING_INFO | out,len | WR | `len!=128`→`ERR_INVAL`; `copy_to_user`→`ERR_FAULT` | 只读原子快照写入 128 字节 `AccountingInfo` |
| 49 | TASK_AFFINITY | tcb,hart_mask | WR | `tcb`→`ERR_BADF`/`ERR_PERM`; `hart_mask`含非法位或与在线核无交集→`ERR_INVAL`; Dead→`ERR_BADF` | 更新亲和掩码与 `HART_READY_MASK`；目标在被禁核运行时发 IPI 强制迁移 |
| 50 | FRAME_DMA_ADDR | auth,frame | WR | `auth`缺少 `RIGHT_DMA`→`ERR_BADF`/`ERR_PERM`; `frame`缺少 `R\|W`→`ERR_BADF`/`ERR_PERM` | 返回钉住页帧的物理 DMA 总线地址，普通任务永不获知物理地址 |
