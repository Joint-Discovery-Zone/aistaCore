# KokoraCore：文档与源码对照

核对日期：2026-12-17。对照的是本地 `0107e56`（2026-09-28「增加ABIdocs」）与用户下载的两篇 ABI。行号关联同一版本；文档与原始代码优先，不借助 README 的宣传推断能力。

参考对象：[KokoraCore 仓库](https://github.com/zeionl84/KokoraCore)。原文副本是 [架构无关接口](kokora/ABI_COMMON.md) 和 [RV64 寄存器接口](kokora/ABI_RV64.md)；下表中的行号链接指向该仓库的原始源码与文档。

## 结论

**KokoraCore 现有源码是裸机启动骨架；文档是一份尚未落入现有代码的完整内核接口提案。** 8 个对外对象类型、35 个方法、62 个消息寄存器和 U 态到 S 态的调用流程，目前都没有在源码中实现。项目并不满足“所有系统调用已冻结且可用”：`v1.0-final` 是文档作者的自述，与当前实现事实不是同一层证据。此次仅对照，不改动用户下载的 KokoraCore，不把草案直接复制成 aistaCore 的已完成能力。

## 源码实际做了什么

| 范围 | 现有代码证据 | 能力边界 |
|---|---|---|
| 编译与链接 | [Cargo.toml:1–10](https://github.com/zeionl84/KokoraCore/blob/0107e56/Cargo.toml#L1-L10) 指定 Rust 2024、零依赖内核 bin；[.cargo/config.toml:1–8](https://github.com/zeionl84/KokoraCore/blob/0107e56/.cargo/config.toml#L1-L8) 固定 `riscv64gc-unknown-none-elf` 及自定义链接脚本；[linker.ld:1–32](https://github.com/zeionl84/KokoraCore/blob/0107e56/linker.ld#L1-L32) 指定入口 `_start` 和 `0x80200000` 基址 | 提供了编译/链接意图，不证明任何运行时接口可用 |
| 启动与栈 | [main.rs:13–34](https://github.com/zeionl84/KokoraCore/blob/0107e56/src/main.rs#L13-L34) 用一段汇编设置 `sp = BOOT_STACK_TOP`，调用 `rust_main`，预留 16 KiB `.bss.stack` | 没有任务切换、独立内核栈之外的用户栈，或 TCB 切换上下文的路径 |
| 控制台与主循环 | [main.rs:41–93](https://github.com/zeionl84/KokoraCore/blob/0107e56/src/main.rs#L41-L93) 逐字节通过 SBI legacy `ecall`（EID 0x1）打印横幅，打印 S 态说明，然后循环 `wfi` | `ecall` 是打印实现，不读 `a7` 分发内核系统调用，也不是从 S 态陷入的内核调用入口。`wfi` 是等待中断，不是新增调度或中断处理 |
| 异常/陷阱 | [main.rs:100–135](https://github.com/zeionl84/KokoraCore/blob/0107e56/src/main.rs#L100-L135) 有 panic 用 SBI 打印并停在 `wfi`，另有十进制打印辅助函数 | 不写 `stvec`，不保存/恢复用户寄存器，不返回 `sret`，无中断确认或特权地址复制 |
| 缺项 | 文件清单只有上述代码与文档；源码中没有独立的内存、VSpace、调度、IPC 或对象模块 | 没有从页帧到 IPC 的状态机，也没有 syscall 号 0x0001–0x000B 的分发表 |

**“内核打印启动成功”仅意味着进入该打印路径**（或作者报告曾进入），不能推出已经验证 QEMU 启动，更不能推出 U/S 两级调度、隔离与 RPC 已实现。该次审阅引用的审查环境没有独立的固件/虚拟化运行日志。

## 逐项核对

以下行号指向架构无关文档与方法速查表。文档给出 ABI，不代表下列功能已有实现。

| 文档承诺 | 文档依据 | 对照源码 | 判断与设计影响 |
|---|---|---|---|
| 11 个裸 syscall；`call/send/recv/reply/nbsend/nbrecv/replyrecv/yield/signal/wait/invoke` | [syscall 表](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L37-L55)；[RV64 调用流程](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_RV64.md#L47-L71) | 入口只打印和 `wfi` | 全部未接入 CPU ABI；尤其 `yield` 的语义不能对应到当前循环 |
| 对象 Untyped/TCB/Endpoint/Notification/Frame/VSpace/CNode/IRQ Handler | [对象表](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L247-L287) | 没有对应类型 | 全为拟新增对象，不能用文档命名充当实现覆盖 |
| Retype、对象回收、引用计数与物理分配 | [内存与 finalise](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L308-L333) | 仅有静态栈 | 未实现；类型化内存总量/对象内开销/失败回滚必须先定义，不能直接承诺 `total_size` 扣除即可 |
| VSpace/PageTable/Frame 映射及 unmap | [映射流程](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L335-L345)，[Frame/VSpace 方法](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L539-L552) | 链接脚本给内核地址，不是页表 | 未实现 Sv39 页表、权限编码、TLB 刷新、物理页隔离、缺页策略；不能仅因内存结构由 Rust 编写就宣称已经具有地址空间安全隔离 |
| CPtr/192 位能力/派生树、badge、权限位 | [能力与树](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L349-L416) | 没有能力持有或检查 | 全为接口设计；必须把裸指针改译为受管标识，定义撤销对并行调用的影响、无权限授权与授权预算 |
| 4 KiB IPC Buffer 的 58 个扩展字与 62 个能力槽 | [布局](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L430-L466)，[寄存器](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_RV64.md#L25-L45) | 没有用户缓冲区或复制路径 | 未实现；文档自身需先修正映射，详见下一节 |
| `reply` 凭内核保存的一次性能力回信，`replyrecv` 合并回复与接收 | [回复](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L155-L165)，[回复接收](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L190-L203) | 没有调用/回复路径 | 未实现；须验证只回复确切的挂起调用，不能把客户端 badge 或偶然的持久槽位当作万能 reply 授权 |
| Notification 位 OR、`wait` 原子取走并清除返回的置位位 | [signal/wait/poll](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L588-L621) | 没有对象或等待队列 | 未实现，是原型阶段可独立验证的语义；需要多等待者竞争、清零竞态与取消边界 |
| 优先级抢占轮转、10 ms 片、每核运行队列、亲和性与 IPI | [调度](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L624-L653) | 单一入门栈与 `wfi` | 未实现，无定时器设置、异常入口、多个调度队列、IPI 或时钟测试 |
| Frame IPC 传递后的跨 VSpace MAP、零拷贝共享环形缓冲 | [共享内存](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L657-L682) | 无映射与能力传递 | 未实现；零拷贝仅指轮询/信号的数据平面避免栏消息复制，不代表 Ring 的容量、同步与共享内存安全自动成立 |
| IRQ Handler 静态创建，绑定/清除 Notification、ACK/MASK/UNMASK | [IRQ 流程/共享中断](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L289-L306)、[绑定位规则](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L595-L605) | 没有初始化中断线对象，未设置中断入口 | 全部未实现；绑定去重需按“同一线-通知位”还是完整三要素定义，硬件控制不能当纯状态测试成果 |
| 兼容性：未知方法返回 `-ENOSYS` | [冻结策略](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L808-L817) | 没有 syscall/method dispatch | 没有可检验的兼容性策略执行点；现有内核也不会靠文档返回错误码 |

## 设计/文档先行暴露的问题

下列是从文档静态对照发现、值得在实现前写进契约的事项。它们不是实际运行的漏洞演示；没有证据表明某个外部对象已经利用这些设计。

1. **IPC Buffer 偏移重叠，需先统一布局。** [ABI_COMMON.md:42–49](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L442-L449) 规定 `0x020 + 8×58 = 0x1F0`；同表 `send_caps` 从 `0x1F0` 开始。然而 [ABI_RV64.md:252](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_RV64.md#L252) 写 `invoke_args` 在 `0x3e0` 后再加 `0x20` 得 `0x400`，而 `send_caps[62]` 结束于 `0x3E0`，[COMMON 同表](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L450) 说 `invoke_args` 起于 `0x3E0`、保留区起于 `0x420`。这说明要么发送能力实际从 `0x210` 起，`invoke_args` 才到 `0x420`，要么后者的大小应改 32 字节。不能不加说明就同时编码两种偏移。
2. **消息长度位宽与数值范围有差距。** [MessageInfo 表](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L61-L74) 给 length 和 extra_caps 各 6 位，却称合法值最高 62。0–62 要用 7 位表示，或者 6 位最大 63、按命名上限精确拒绝 62/63（需进一步说明是否保留约定值）。当前若直接掩码解码，会把非法字段折叠为合法长度。
3. **“冻结”与可实施性不一致。** [冻结策略](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L808-L817) 同时冻结参数和布局，且不允许修改既有编号和布局；但上述问题、Reply 授权旁路、对象存在周期及对象规格尚未明确。处理方法应是标为待修订提案、开明确的兼容性版本，而非将草案原文绑定为必须复刻的逻辑。
4. **能力模型不能用裸指针表达持久所有权。** [能力结构：`parent` 与 `children` 互指](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L372-L380)，以及 [Untyped 结构：parent 原始指针](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L318-L325) 是概念伪代码，不能直接变成内核的 Rust 表示。在删除、撤销、并发调用和使用者转移时需要世代标识/槽位表/明确的借用与事务边界。缺失 `WRITE`、`COPY` 等授权时禁止借未检查的目标表扩权；不能将“持有一份 capability”解释为拥有原始内核地址。
5. **文档还是规范而非内核证明。** [稳定性与可验证性](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L26-L33) 没有配套不变量、失败原子性及回归测试。例如 [Notification 规则](https://github.com/zeionl84/KokoraCore/blob/0107e56/docs/ABI_COMMON.md#L614-L616) 可用 `mask=0` 取回全部，但不能把普通轮询与受通知量既有位值混为一体：保留谁收发、清除是否丢位、同一调用取消是否放弃已有交付。必须分别设计单次唤醒、一次取走、待处理消息生命周期和失败行为；错误优先级也要写清楚，例如明确权限检查、参数范围检查和内存目标检查的顺序，以及越权目标是否应返回统一错误。

## 对 aistaCore 的建议与本次边界

- **建议方向：先做可检验的宿主运行时，再按同一组契约逐步对齐硬件。** 当前 aistaCore 正在讨论的是进程内 Rust 宿主的能力、同步消息、回复/通知和可取消性；它不等价于 KokoraCore 裸机实现。不宜强行让一个自研 API 在一个提交中覆盖全部 8 对象、多核抢占与硬件映射。
- **优先级：**① 建立明确的“提案/实验实现/硬件就绪”标签；② 调整消息位宽、Buffer 合同和不可绕过的 reply/capability 权限模型；③ 在同一最小对象集内做状态机、限流、负向安全和确定性回归；④ 若对齐 Kokora 端口，独立处理 RISC-V 入口、Sv39、时钟与特权边界，并把真实模拟运行作为提交证据。
- **原型与最终内核的差距：** Rust 的单线程宿主运行时能证明 API 语义和有限的策略/权限边界，不证明 U 态无法直接读写内核内存、不会出现并发数据竞争、或已完成调度器与中断。本审阅不把这些未验证目标写成已完成功能。
- **文档来源与后续：** 本地 `KokoraCore` 与早先 API 快照的同一提交哈希是 `0107e56`；本地 `docs/ABI_COMMON.md`、`docs/ABI_RV64.md` 与 `Downloads` 中下载的两份对应的 SHA-256 相同（`d40c7b55…96bb`、`ee480d4a…a889`）。本报告是对照结论，非运行测试或渗透测试；暂停中的源码原型还未经历编译/测试，未声称可运行，也未推送。
