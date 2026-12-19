# aistaCore RV64 微内核：QEMU v1.0 验收审计（未签收）

日期：2026-12-19。代码基线：`7b5b8cc` 加上后续文档/调度策略增量（`main`，已推送
`https://github.com/zeionl84/aistaCore.git`）。结论：**QEMU 内的真实 U-mode
微内核纵向机制可构建、可复跑，稳定世代句柄和只读调用锁旁路已实现并有实跑证据；
但仍不满足任务书全部最终验收条件，不能签署为完整 v1.0。** 本文覆盖早期以
`28c0192` 为基线的审计；不再把已关闭的 R-10/R-11 缺口写成现状。真实硬件 E3 属
2.0 目标，本报告不作任何硬件性能或隔离结论。

## 1. 交付物与边界

- `kernel/` 是 `#![no_std] #![no_main]` RV64 S-mode 微内核：`main.rs` 负责启动、
  陷阱、SMP 调度、时钟/IPI 和同步 TLB 代际；`memory.rs` 负责 Sv39 页表、用户帧、
  引用和校验复制；`objects.rs` 负责对象、能力、IPC、通知和生命周期；`abi.rs`
  是内核与 U-mode 共用的 ABI 常量来源。
- `kernel/users/` 是 U-mode 镜像、验收程序、无 std 的 SDK 和最小服务。初始化装配器
  仍嵌在镜像内，没有通用 ELF 加载器；这不是 Linux/POSIX 兼容实现。
- 旧 `src/` 和 `Cargo.toml` 是宿主模型/历史来源，不当作裸机内核证据，也没有被静默
  删除。本轮未修改 KokoraCore。
- 逐项状态见 [REQUIREMENTS.md](REQUIREMENTS.md)，逐提交实跑记录见
  [IMPLEMENTATION_LOG.md](IMPLEMENTATION_LOG.md)，设计与调用见
  [MICROKERNEL.md](MICROKERNEL.md)，能力句柄设计见
  [ADR-0020](adr/0020-generation-tagged-handles.md) 等。

## 2. 已实现并实跑的核心机制

| 领域 | 当前实现与证据边界 |
|---|---|
| 微内核边界与内存 | 特权页表、TCB/能力/IPC、陷阱、时钟、PLIC 机制在 S-mode；策略、装载、驱动和服务在 U-mode。独立 AS、Sv39 隔离、帧/页表引用、静态 2 MiB 页帧池的 `FRAME_DONATE` 归还复用、共享同帧零拷贝映射与权限降级均有 QEMU 负例。对象表、内核栈、消息槽仍是静态池，不能称为完整可替换分配器。 |
| 并发/TLB | 全局代际、在线 hart 刷新 ACK、等锁自旋刷新、销毁前同步。定向验证覆盖 UNMAP、PROTECT 降权、共享别名单边降权、活动 AS/委派能力撤销生命周期。仍有协作式自然迁移观测，不是强制迁移或全窗口形式化证明。 |
| 能力与 IPC | **64 位带标签句柄**绑定槽与 stamp，统一解码/返回/删除/REPLY/FRAME_DONATE；删除/移动后旧标签与旧裸槽拒绝，槽复用后新标签不同；合法跨任务传递使用 `SYS_CAP_SEND_TAGGED=42` 的 u64 标签，SDK `send_to`/`receive_cap` 已迁移。同步 call、一次性 Reply（伪造/重放/取消/在途死亡）、通知掩码/多等待者、小消息内联与原子能力移动有实跑负例。内联消息 32B、至多 2 能力、队列深度 2；不是通用大消息/异步数据流对象。 |
| 设备/中断 | 受保护 MMIO 能力、真实 U-mode 16550 轮询与 PLIC 发送、IRQ10 通知、外部串口 socket RX 唤醒和回显、驱动死亡解绑与重启；1/2/4 hart 通过。只覆盖一个 UART，无通用驱动模型、DMA/IOMMU 或第二类独立设备。 |
| 服务/SDK | no_std SDK 提供 Cap、同步 RPC/一次性 Reply、通知、typed `KvClient`/`AuditClient`、Frame/AddressSpace 和能力转移。固定 8 项 KV 服务同步委派独立审计服务，普通 typed 客户端与在途服务死亡恢复；另有独立共享帧零拷贝服务示例。没有通用监督器/版本冻结。 |
| 性能 | 一键基准记录空只读 syscall、通知对、无竞争 yield、call/reply 分布/吞吐及 hart 位置。合入并实跑了只读 `SYS_HARTID`/`SYS_RDTIME` 旁路全局锁：前后各 3 次 QEMU 虚拟时基对照，详见 §3。其余共享状态路径仍经全局锁。 |

| 调度策略新增验收 | `QEMU_SMP_LIST="1 2 4" bash scripts/regression.sh smoke` rc=0，三个配置均 all checks passed；`bash kernel/test-random.sh` rc=0；`bash scripts/regression.sh all` rc=0。普通测试计数为 635/5/9/4（新增三 guard 正常退出，负例计数不变） | [策略验收日志](evidence/sched/qemu-scheduler-policy.log)、[完整回归摘要](evidence/g7/regression-scheduler-policy.log.gz) |
| ABI 漂移机器检查 | `python3 scripts/check-abi.py` 输出 `ABI_CHECK_OK syscalls=44 numbers=1..45 dispatch=44 errors=9`；`bash scripts/regression.sh smoke` 先过该检查，再通过 `-smp 1/2/4`。检查覆盖调用名/编号、分派存在性及错误符号/数值，不替代逐参数×逐错误契约。 | [ABI 检查记录](evidence/g7/abi-drift-check.log) |
| 资源占用观测 | `SYS_ACCOUNTING=45` 只读返回 tasks/endpoints/notifications/address_spaces/frames/arena_pages 六个占用字节；非零保留参数 INVAL；QEMU smoke `-smp1/2/4` 校验范围、无效参数与重复读取一致。它不提供配额、不使静态对象表可回收，也不覆盖全部内核内存。 | [实现](../../kernel/objects.rs) |
| 对象状态表 | `docs/MICROKERNEL.md` §3.1 增 Task、Capability、Endpoint/Reply、Notification、AS、Frame/MMIO 状态/所有权、转移入口、线性化及回收失效表。它是代码审计摘要；全局锁内提交的论证与测试不构成形式化线性化证明。 | [生命周期摘要](MICROKERNEL.md) |
## 3. 当前验证证据（QEMU 8.2.2 + rustc 1.85.1）

| 验证 | 结果 | 证据 |
|---|---|---|
| `7b5b8cc` 代码树：`bash scripts/regression.sh all` | rc=0；smoke `-smp 1/2/4` 全部初始化断言通过；stress 8/8 `-smp 4`；boot 7 样本写入同次报告 | [本轮回归日志](evidence/g7/regression-7b5b8cc.log.gz)、[启动样本](evidence/perf/boot-baseline.md) |
| `7b5b8cc` 代码树：`QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` | rc=0；每 hart 数包含无能力伪随机参数风暴与世代标签/槽复用/带标签传递专项 | [随机专项脚本](../../kernel/test-random.sh)、[实现记录](IMPLEMENTATION_LOG.md) |
| `7b5b8cc`：IPC 优化前/后各 `BENCH_RUNS=3 bash scripts/bench-ipc.sh` | 均 rc=0；空只读调用 ns/op 中位：1 hart 774→412，2 hart 823→360，4 hart 1395→402 | [对照总结](evidence/perf/ipc-fastpath.md)、[前](evidence/perf/ipc-before-fastpath.md)、[后](evidence/perf/ipc-after-fastpath.md) |
| 独立干净克隆 `0b987da`：fault/UART RX/migrate/IPC 专项 | 分别通过；fault 注错不出队可重试，UART RX 外部输入唤醒，迁移仅协作观测 | [摘要](evidence/g7/clean-clone-independent-suites-0b987da.md) 及其中原始日志链接 |
| 独立干净克隆 `1155801`：`bash scripts/regression.sh all` | rc=0；证明更早机制基线可从干净检出复跑 | [摘要](evidence/g7/clean-clone-regression-1155801.md)、[原始日志](evidence/g7/clean-clone-regression-1155801.log.gz) |
| 世代标签与传递专项（`a694e1f`、`4c605de`） | 随机 -smp1/2/4 与回归通过；旧代次和旧裸槽在复用后 BADF，新标签不能伪造、旧标签重放拒绝 | [标签传递日志](evidence/g1/qemu-random-tagged-transfer-smp4.log)、日志末尾记录见 [IMPLEMENTATION_LOG.md](IMPLEMENTATION_LOG.md) |

`regression.sh all` 不包含全部 opt-in 专项脚本；上表区分当前工作树与历史干净
克隆。所有数值是虚拟时基/QEMU 相对结果，不是目标板周期、真实吞吐或 E3 证据。

## 4. 未达到最终验收的明确缺口

1. **R-10/R-11 的核心 QEMU 缺口已关闭。** 旧首次安装裸槽兼容入口限定为
   `stamp==1`，此后必须持当前带标签句柄；这不是对任意裸 u16 的长期兼容承诺。
2. **G3 仅部分完成。** 捐赠页帧可由用户供给并归还复用，但 TCB、端点、通知、AS、
   内核栈、消息槽仍为静态 BSS；没有统一资源账目、可耗尽回滚的通用分配器或可替换
   内存对象服务。
3. **G6 只取得专项优化，不等于共享 IPC 可扩展。** 本次旁路了无共享状态的只读
   调用；通知、RPC、映射、能力修改仍在粗粒度全局锁下，call/reply 多数样本仍同
   hart。没有生产延迟目标或硬件扩展性结论，本轮不宣称 R-18 完成。
4. **调度/并发证明有限。** R-16 已最小实现可选 RoundRobin/FixedPriority 策略和
   权重接口，但不是用户态可下载策略者或严格全局优先级屏障，不保证实时性/公平性；
   G1 的迁移是自然调度下协作观测，全路径故障注入、长期合法变更随机并发、形式化
   线性化证明未完成。R-14 状态机表、R-27 逐调用×逐错误 ABI 矩阵仍是
   中期状态。不能由有限随机通过推导“无竞态/无 ABA”。
5. **设备/服务栈为最小纵向切片。** 只有 QEMU UART 驱动；无一般设备模型、DMA/IOMMU、
   完整监督/资源管理及冻结版本 SDK。真实硬件 E3 留待 2.0。
6. **G7 审计可复核但未签收。** 当前报告如实标出上述缺口；没有以测试增量、文档
   修订或虚拟时基数值替代未完成硬门槛，也未把历史宿主模型计入内核证据。

## 5. 复现入口

在具备固定工具链和 QEMU 的仓库根目录执行：

```sh
source scripts/aista-env.sh
bash kernel/build-standalone.sh
bash scripts/regression.sh all
QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh
bash kernel/test-fault.sh
bash kernel/test-uart-rx.sh
bash kernel/test-migrate.sh
BENCH_RUNS=3 BENCH_REPORT=/tmp/aista-ipc.md bash scripts/bench-ipc.sh
```

最终签署建议：以当前 `main` 作为可运行、可复现、诚实标注剩余门槛的 QEMU 发布
候选/审计版本；完成 §4 的 G3 通用资源、G6 共享 IPC 优化、调度策略扩展/ABI 错误契约收口及对应
证据后，才标记完整 v1.0。
