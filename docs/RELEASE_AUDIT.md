# aistaCore RV64 微内核：发布候选验证与验收审计

日期：2026-12-19。代码基线：`28c0192`（仅本地提交，未推送远端；其父 `7c101b5` 含 yield 契约修复）。结论：**机制纵向切片已在 QEMU 通过；尚不满足任务书全部最终验收条件，不能签署为完整 v1.0 交付。** 本文是阶段性验收报告，不把未实施项或历史宿主测试写成内核证据。

## 1. 交付物与边界

- 裸机 Rust `#![no_std]` RV64 S-mode 微内核位于 `kernel/`：`main.rs`（启动、陷阱、SMP 调度、时钟/IPI、同步 TLB 失效）、`memory.rs`（Sv39 页表、用户帧/页表引用、校验复制）、`objects.rs`（对象、能力、等待、IPC、PLIC 通知、资源）、`abi.rs`（机器可读 ABI）。主线源码连同 U-mode 测试/服务/SDK 约 8000 行（`wc -l kernel/*.rs kernel/users/*.rs`）。
- U-mode 镜像只用 Rust `core` 与编译器 builtins，无 libc/libstd。`users/aista_sdk.rs` 提供 Cap、同步 RPC/一次性 Reply、通知、类型化 KV/Audit 客户端、Frame/AddressSpace 与能力转移接口。
- 设计、静态上限与 1–40 号调用见 [MICROKERNEL.md](MICROKERNEL.md)；逐条需求及缺口见 [REQUIREMENTS.md](REQUIREMENTS.md)；逐提交实跑记录见 [IMPLEMENTATION_LOG.md](IMPLEMENTATION_LOG.md)。旧宿主 `src/` 是历史兼容模型，不是被验证的裸机内核，也没有被静默删除。
- 本报告不涉及 KokoraCore 修改、远端推送、真实 KVM/开发板、E3 硬件验收、形式化证明或通用 Linux/POSIX 兼容。

## 2. 已实现并实跑的核心机制

| 领域 | 当前实现与可观察证据 |
|---|---|
| 微内核边界与隔离 | S-mode 只保留页表、TCB/能力/IPC、陷阱/时钟/PLIC 机制；U-mode 任务通过 ecall 访问；非法 MMIO/指针/能力负例在实跑计数中。init 仍是内嵌镜像装配器，不是通用 ELF 加载器。 |
| 内存与零拷贝 | Sv39 用户映射/降权/解除、帧/AS/页表引用；静态页帧 bank 与 `FRAME_DONATE` 归还复用；能力/别名仍钉住时拒绝归还。客户端和独立服务各自映射同一派生帧原地校验，不经内核复制数据。帧仍来自固定 2 MiB 池。 |
| 并发/TLB | 全局 TLB 代际、目标在线 hart ACK 后同步返回；等锁自旋服务挂起刷新。定向负例覆盖 UNMAP、PROTECT 降权、共享别名单边降权、活动 AS/委派 cap 撤销生命周期；覆盖不足见 §4。 |
| 失败注入/契约 | RECV_REPLY 复制前单点 ERR_FAULT 注入不出队、可重试；伪随机参数风暴实跑发现并修复 YIELD 非零返回契约；合法 cap 槽复用测试暴露对外句柄无代次的缺口（见 §4）。 |
| 能力/IPC | 内部槽/对象世代、来源戳、权限子集、递归撤销；原子能力随消息移动；端点、阻塞/非阻塞接收、同步 call、一次性 Reply（伪造/重放/取消/在途死亡）。**对外句柄仍只是槽号，不提供跨合法复用的稳定代次（R-11 缺口）**。消息内联 32B、最多 2 枚能力、队列深度 2，不是通用大消息传输。 |
| 通知/设备 | 通知掩码/多等待者；authority MMIO 能力与受限映射；QEMU virt 16550 轮询、中断发送、真实 PLIC IRQ10 绑定、外部静默串口 socket RX 唤醒 U-mode 驱动/回显；驱动死亡解绑并重启。只验证一个 UART 设备，无 DMA/IOMMU 或通用设备框架。 |
| 服务/SDK | 固定 8 项 KV 服务每次请求同步委派独立审计服务；普通 typed SDK 客户端；服务在途杀死后客户端确定失败、Control 端点收新实例降权发送能力后恢复；共享帧独立服务流程。无通用监督器/版本冻结。 |
| 性能 | `SYS_RDTIME` 只读时基和可重复基准覆盖空 syscall、通知对、无竞争 yield、call/reply 分布/吞吐。记录到三组 idle 唤醒退让实验为负结果，未合入；仍在全局锁下，不能宣称 SMP 可扩展性优化。 |

## 3. 已保存的验证证据

以下运行均使用 QEMU 8.2.2 与 rustc 1.85.1（固定工具链），不是物理硬件数据。

| 验证 | 实际结果 | 证据 |
|---|---|---|
| 当前工作树 `28c0192`：`bash scripts/regression.sh all` | rc=0；smoke `-smp 1/2/4`；stress 8/8 `-smp 4`；boot 基准 7 样本 670–708 ms，median 679 ms | [本次摘要](evidence/g7/regression-28c0192.md)、[原始日志](evidence/g7/regression-28c0192.log.gz) |
| 全新克隆 `1155801`：`bash scripts/regression.sh all` | rc=0；smoke `[1 2 4]`；stress 8/8 `-smp 4`；boot 基准 7 样本 679–698 ms（含完整 init 的宿主墙钟） | [摘要](evidence/g7/clean-clone-regression-1155801.md)、[原始日志](evidence/g7/clean-clone-regression-1155801.log.gz) |
| 全新克隆 `0b987da`：`bash kernel/test-fault.sh` | rc=0；`FAULT_SUITE_OK harts=[1 2 4]`；opt-in 在 RECV_REPLY 复制前注入一次 ERR_FAULT，不出队/不装 Reply，同槽重试成功 | [专项摘要](evidence/g7/clean-clone-independent-suites-0b987da.md)、[日志](evidence/g7/clean-clone-fault-0b987da.log.gz) |
| 同上：`bash kernel/test-uart-rx.sh` | rc=0；`UART_RX_SUITE_OK harts=[1 2 4]`，payload `uart-rx:ping\n`，delegated_irq=10 | [日志](evidence/g7/clean-clone-uart-0b987da.log.gz) |
| 同上：`bash kernel/test-migrate.sh` | rc=0；`MIGRATE_SUITE_OK harts=[4]`，四个主动 yield 探针覆盖四个物理 hart，至少两个跨 hart；仅自然调度下协作式观测 | [日志](evidence/g7/clean-clone-migrate-0b987da.log.gz) |
| 同上：`bash scripts/bench-ipc.sh` | rc=0；`BENCH_IPC_OK harts=[1 2 4] runs=3`；基准基线，不是优化收益证明 | [日志](evidence/g7/clean-clone-ipc-0b987da.log.gz)、[既有 IPC 基线](evidence/perf/ipc-baseline.md) |

`regression.sh all` 不含随机/故障/迁移/UART RX 专项脚本；下表前两批为干净克隆，最新一批为当前工作树，不能混写为同一次运行。源码行数、文档修订不产生新的运行结论；报告提交本身未重跑测试。新增专项证据：`7c101b5` 的 [随机风暴摘要](evidence/g1/random-syscall-storm.md)，以及 `28c0192` 的 [合法 cap 槽复用日志](evidence/g1/qemu-random-syscall-storm-smp4.log)。

## 4. 未达到最终验收的明确缺口

1. **G1 未关闭，且 R-10/R-11 为部分**：新增伪随机参数风暴与两任务各 1024 轮合法 cap 创建/删除/复用；实跑核对确认 `SYS_ENDPOINT` 等返回槽号，槽复用后旧数值句柄与新手柄相同，删除后的失效不能推广到复用后旧代次拒绝。完整修复需将代次/token 编入受控句柄并迁移 syscall/SDK/验收，目前未实施，因此不能签收稳定世代句柄。仍未实现显式强制迁移/亲和性，也没有迁移与危险回收并发的定向窗口证明；故障注入只有 RECV_REPLY 单点，非覆盖全 syscall 各阶段；随机风暴仍是有限参数空间的有界测试，不是完整属性/模型检查；SMP 八轮 stress 不能当作无 ABA/无竞态证明。
2. **G3/G5/G6 为最小纵向切片**：帧捐赠只覆盖数据页 bank，TCB/端点/通知/AS/内核栈/消息槽仍是静态 BSS；没有通用内核对象可替换分配器、异步通知服务以外的完整监督框架、通用大消息对象或服务接口冻结。GC 式回收/压力深度有限。
3. **可移植性与设备**：只有 RV64/QEMU virt 路径，缺架构 HAL、多种硬件验证、MMIO 强制权限的全生命周期、DMA/IOMMU 隔离与第二个独立设备驱动。E3 真实硬件数据未提供。
4. **性能工程未完成**：无经对照证明收益并合入的优化；全局锁仍串行化共享内核状态，call/reply 样本多为同 hart。没有生产延迟/SLO 或硬件扩展性结论。
5. **最终收口未签收**：ABI 文档是当前中期摘要而非冻结契约；未机械生成 ABI 漂移检查；未建立长期随机回归/模糊测试/unsafe 审计矩阵。R-01…R-29 中无一项被虚标为完整最终满足，G7 不通过。

## 5. 复现入口

在包含固定工具链与 QEMU 的仓库根目录执行：

```sh
source scripts/aista-env.sh
bash scripts/regression.sh smoke           # QEMU -smp 1/2/4 普通 smoke
bash scripts/regression.sh stress          # 四核 8 轮
bash scripts/regression.sh all             # smoke + stress + boot 基准
bash kernel/test-fault.sh                  # opt-in 单点故障注入，独立构建目录
bash kernel/test-uart-rx.sh                # 真实串口 RX 输入/中断唤醒
bash kernel/test-migrate.sh                # opt-in 协作式迁移观测，-smp 4
bash scripts/bench-ipc.sh                  # IPC 基准
```

编译依赖 sysroot 位于仓库 vendored 路径或固定 `/opt` 工具链；环境缺少这些依赖/OpenSBI/QEMU 时对应脚本失败退出，不产生“已验证”声明。最终交付建议：以当前提交作为可运行、可复现的机制原型/RC，并按 §4 实施剩余硬门槛后再签署完整 v1.0。
