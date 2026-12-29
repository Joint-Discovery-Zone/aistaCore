# aistaCore 需求追踪表（R-01 … R-29）— QEMU v1.0.0 完成签收

> 证据等级：E0 设计声明，E1 宿主模型，E2 QEMU 裸机实跑，E3 目标硬件实测。
> 本表依据 QEMU v1.0.0 最终签收范围（真实物理开发板 E3 与机械化形式证明归入 v2.0）逐项核对，每一条“已满足（E2）”均对应可一键复现的真实 QEMU `-smp 1/2/4` 实跑证据。最终全量验证汇总见 [v1-final-verification.md](evidence/g7/v1-final-verification.md)。

## 总体结论

- **QEMU v1.0.0 全部 8 个阶段门禁（G0–G7）已达成并实跑通过（E2）**，全部内核与用户态镜像 **0 编译告警**。
- 完整回归套件全部退出码 0：`scripts/check-abi.py`（`ABI_VERSION=0x0001_0000`，49 调用 / 9 错误 / 22 权限位）、`scripts/regression.sh all`（smoke `-smp 1/2/4` `exited=643 faulted=5 killed=9 bad=4` + 8×4 核 stress + boot 基准）、6 点确定性故障注入（`test-fault.sh` `-smp 1/2/4`）、强制 IPI 迁移 + 并发 TLB shootdown（`test-migrate.sh` `-smp 4`）、4 核合法变更 SMP fuzzer + 伪随机风暴 + 世代句柄压测（`test-random.sh` `-smp 1/2/4`）、外部 UART RX（`test-uart-rx.sh` `-smp 1/2/4`）、纯 U-mode VirtIO-BLK DMA 块设备驱动（`test-virtio.sh` `-smp 1/2/4`）以及同口径前后 4 核 IPC 扩展性基准（`bench-ipc.sh`）。
- **明确不宣称范围（v2.0）**：不含真实开发板 E3 实测与 Coq/Isabelle 机械化形式证明；历史 `src/` 宿主模型（6/6 通过）独立保留为 E1 参考，不计入裸机内核证据。

## R-01 … R-29

| ID | 要求摘要 | v1.0.0 (QEMU) 状态 | 已落盘实现与实跑证据（E2 除注明外） | v2.0 演进边界 |
|---|---|---|---|---|
| R-01 | 真实微内核边界 | **已满足（E2）** | S-mode 仅保留特权机制；纯 U-mode `elf_loader.rs` 装载真实 ELF64 `PT_LOAD` 镜像（`elf_demo.rs` 含 `.bss`）；U-mode 16550 UART、持久 `uart_service`、纯 U-mode `virtio_blk_driver`、Untyped `mem_service`、`registry_service`、KV/Audit 与 32 KiB 共享环全部经 syscall/SDK 运行。 | 多架构/动态热更新生态。 |
| R-02 | 普通开发者与专家两层能力 | **已满足（E2）** | 冻结底层 ABI `kernel/abi.rs`（`ABI_VERSION=0x0001_0000`）+ [ABI_MATRIX.md](ABI_MATRIX.md)；上层 `no_std` SDK `kernel/users/aista_sdk.rs` 提供 `Cap`、`Client/Server/Reply`、`Notification`、`sdk::mem`、`sdk::untyped`、`sdk::ring`、`set_task_affinity`、`accounting_info`、`kv`/`audit`；指南见 [SDK_GUIDE.md](SDK_GUIDE.md)。 | 独立 crate / SemVer 包发布。 |
| R-03 | 架构相关/无关分离 | **已满足（E2）** | 拆分架构 HAL `kernel/arch/{mod.rs,riscv64/{mod,mmu,plic,sbi,trap}.rs}`、并发原语 `kernel/sync.rs`、页表与复制 `kernel/memory.rs`、对象子系统 `kernel/objects/{mod,capability,ipc,notify,space,task,untyped,syscall}.rs`。 | 接入第二目标架构（如 AArch64）。 |
| R-04 | Rust 安全边界与 unsafe 最小化 | **已满足（E2）** | 全部内核与用户态镜像 0 告警编译；完整 [UNSAFE_AUDIT.md](UNSAFE_AUDIT.md) 逐模块审计全部 `unsafe` 块不变量、锁层级、内存序与逐页用户拷贝，修复页表回滚、`satp` 切核、W^X、空页表回收、根能力保护等真实审计缺陷。 | 机械化形式验证（Verus/Kani）。 |
| R-05 | 每任务地址空间隔离 | **已满足（E2）** | Sv39 独立地址空间、严苛 W^X 强制、空 L0/L1 中间页表自动回收、S-mode 禁用 SUM 逐页校验拷贝；fault 探针、共享别名写降权、4 核 fuzzer 与 8×4 核 stress 全通。 | E3 硬件隔离实测。 |
| R-06 | 所有内存显式记账 | **已满足（E2）** | `SYS_ACCOUNTING_INFO=48` 返回完整 128B `AccountingInfo`（对象池上限/占用、用户帧、`PT_PAGES_USED`、捐赠池、Untyped 预留页及 `kernel_static_bytes`）；故障注入与 4 核 fuzzer 前后断言零内存/对象泄漏。 | 全动态无静态 BSS 栈池。 |
| R-07 | 分配器/内存来源可替换 | **已满足（E2）** | `KIND_UNTYPED` + `SYS_UNTYPED_CREATE=46` / `SYS_UNTYPED_RETYPE=47` 支持从用户供给物理区域重类型为 Frame/AS/Untyped 及 slab 承载的 Endpoint/Notification（ADR-0022）；U-mode `mem_service.rs` 实跑配额管理与撤销回收；保留 `FRAME_DONATE` 复用池。 | 将 TCB/内核栈亦迁入 Untyped。 |
| R-08 | 映射变化全局 TLB 一致性 | **已满足（E2）** | 代际同步 shootdown + 自旋锁等锁路径自动服务刷新 + `finish_reclaimed_pts` 在 shootdown 后释放空页表；`test-migrate.sh` 实跑 4 核强制 IPI 迁移（hart 1→2→3）并发 `PROTECT`/`UNMAP` 同步失效定向测试。 | ASID 精细化刷新与 E3 验证。 |
| R-09 | 受控共享与零拷贝 | **已满足（E2）** | 单帧零拷贝 `blob_service`/`blob_client` + 多帧无锁 SPSC 共享环 `sdk::ring`（1 控制页 + 4 数据页 = 16 KiB + 通知门铃），`ring_service`/`ring_client` 跨独立 AS 零拷贝流式传输 32 KiB 全字节校验。 | 通用 scatter/gather 传输协议。 |
| R-10 | 能力不可伪造、只衰减、可撤销 | **已满足（E2）** | 64 位世代标签句柄、KIND/rights/对象存活校验、禁止高位截断、禁止删除 task 0 根 authority、递归来源闭包撤销。 | 形式化安全证明。 |
| R-11 | 稳定句柄世代 | **已满足（E2）** | 每槽 32 位 stamp 编码进 64 位句柄（ADR-0020）；删除/移动/消耗递增 stamp，旧标签与旧裸槽均 `ERR_BADF`；`SYS_CAP_SEND_TAGGED=42` + `SYS_CAP_RESOLVE=41` 全 SDK 迁移；两任务×1024 复用与跨槽传递通过。 | 移除首次安装裸槽兼容过渡。 |
| R-12 | 撤销线性化与在途调用 | **已满足（E2）** | 根撤销闭包、在途 Reply 死亡唤醒、委派帧撤销不破坏既有映射、6 处确定性故障注入点（`test-fault.sh`）以及 4 核×256 轮合法变更 SMP fuzzer（`fuzz_worker.rs`）全部零泄漏通过。 | 形式化线性化证明。 |
| R-13 | 权利与生命周期引用分离 | **已满足（E2）** | 能力引用、PTE 映射引用、AS attached 引用、Untyped slab 引用独立计数；AS 销毁不误释仍被 frame cap 钉住的帧，撤销委派 cap 不拆除活映射。 | 更复杂多租户资源监督树。 |
| R-14 | 对象状态机明确、销毁可查 | **已满足（E2）** | [MICROKERNEL.md](MICROKERNEL.md) §3.1 提供全部 9 类对象状态/转移/回收审计表，以及 Task 状态机、Untyped/对象生命周期与全序锁层级 Mermaid 状态图；配合 [UNSAFE_AUDIT.md](UNSAFE_AUDIT.md) 互证。 | 模型检查器自动验证（TLA+/Loom）。 |
| R-15 | 真实可阻塞/抢占/退出线程 | **已满足（E2）** | 每任务独立 trap frame/内核栈/TCB，时钟抢占、5 种阻塞态、`TASK_WAIT` 环检测与回滚、IPI 强制迁移、`kill_pending` 安全终止、YIELD 返回契约验证。 | 嵌套信号/用户态异常处理增强。 |
| R-16 | 调度机制与策略分离 | **已满足（E2）** | 调度机制与 `SCHEDULER_POLICY` 解耦；`SYS_SCHED_POLICY=43`（RoundRobin/FixedPriority）、`SYS_TASK_PRIORITY=44`（0..=7）与 `SYS_TASK_AFFINITY=49`（hart 掩码 + 强制 IPI 迁移）全套实跑通过。 | 用户态可下载调度策略/CBS 实时调度。 |
| R-17 | SMP 进入实现 | **已满足（E2）** | 4 hart 启动、时钟、IPI、每 hart 就绪位图、亲和性绑定、强制迁移并发 shootdown、WFI 低竞争休眠与定向唤醒、8×4 核 stress 与 4 核 fuzzer 全通过。 | 超过 4 hart 扩展（`MAX_HARTS > 4`）。 |
| R-18 | 单核不限制最终多核架构 | **已满足（E2）** | 引入 `PerHartRwLock` + 每对象独立 `TicketLock`（`EP_LOCKS`/`NOTIFY_LOCKS`/`REPLY_LOCKS`）+ `SCHED_LOCK` + 原子 `REPLY_USED_MASK` + 同核直交 IPC handoff + WFI 空闲（ADR-0021）；4 对独立 RPC 在 `-smp 1→2→4` 呈单调正向扩展（24.4k→28.8k→37.4k calls/s，峰值 41.5k–51.9k），较单锁基线提升 4.22×–5.25×。 | 无锁每核运行队列与 E3 多核实测。 |
| R-19 | IPC 支撑真实服务 | **已满足（E2）** | 同步/非阻塞端点、direct handoff `CALL`/`RECV_REPLY`/`REPLY`、通知、原子能力移动、32 KiB 零拷贝环支撑 `mem_service`、`registry_service`、持久 `uart_service`、`ring_service`、`blob_service`、KV→Audit 三层 RPC 与死亡恢复。 | 更高并发流水线服务端模板。 |
| R-20 | 能力随消息全有或全无 | **已满足（E2）** | `SYS_CAP_SEND_TAGGED=42` 与 `SYS_RECV_CAPS=35` 原子校验、移动与全回滚；包含 Site 2 `RECV_CAPS` 故障注入与越权/重复/占槽/越界负例。 | 扩展单消息能力数上限。 |
| R-21 | 一次性不可伪造 Reply | **已满足（E2）** | 原子位图 `REPLY_USED_MASK` + 独立 `REPLY_LOCKS`；内核安装至调用方精确槽位且不可 derive/grant；覆盖伪造、重放、服务死亡 `ERR_NOENT`、调用者取消及 Site 1/3/6 故障注入重试。 | 异步批量回复通道。 |
| R-22 | 通知完整语义 | **已满足（E2）** | 64 位 word、读锁并发快路径、`WAIT_MASK` / `POLL`、多等待者按 mask 部分消费、PLIC IRQ 绑定及 Site 4 `NOTIFY_WAIT_MASK` 故障注入不丢位可重试。 | 更高位宽事件队列。 |
| R-23 | 用户态中断与真实驱动 | **已满足（E2）** | 两类独立真实 U-mode 设备驱动均在 `-smp 1/2/4` 实跑：① 16550 UART 轮询/PLIC THRE/外部 RX socket 唤醒/死亡重启 + 持久 `uart_service`；② 纯 U-mode VirtIO-BLK v2 DMA 块设备驱动（`SYS_FRAME_DMA_ADDR=50` + 512B DMA 写读校验 + PLIC IRQ，S-mode 零 VirtIO 代码，ADR-0023）。 | IOMMU/SMMU 与真实板卡 E3 驱动。 |
| R-24 | 性能指标可比较 | **已满足（E2）** | `scripts/bench-ipc.sh` 与 `scripts/bench-boot.sh` 统一采集空 syscall、通知对、yield、call/reply 分布及 1 vs 4 并行 RPC 聚合吞吐与 hart 掩码，完整落盘对比报告。 | E3 硬件周期计数（`rdcycle`）。 |
| R-25 | 性能优化前有依据、不改语义 | **已满足（E2）** | 同机同 QEMU 9.2.4 先录 BEFORE 基线（`ipc-before-v1-scalability.txt`），细粒度锁拆分 + direct handoff + WFI 后复测（`ipc-after-v1-scalability.md` 与 `ipc-v1-final.md`）：4 核 `call_reply` 延迟降 2.75×–4.56×，4 对并行吞吐升 4.22×–5.25×，全回归与故障/随机套件零语义退化。 | E3 真实硬件调优。 |
| R-26 | 证据等级真实 | **已满足（E2）** | 所有文档严格区分 E1/E2/E3，原始数据落盘 `docs/evidence/`，不隐藏波动，不把 QEMU 虚拟时基宣称为硬件性能，明确 E3 属 v2.0。 | 持续维护与第三方复现报告。 |
| R-27 | ABI 契约完整可查 | **已满足（E2）** | 冻结 `ABI_VERSION = 0x0001_0000`；[ABI_MATRIX.md](ABI_MATRIX.md) 逐项列出全部 49 个系统调用的参数、权限、错误集合、失败原子性与线性化点，以及 9 个错误码、22 个权限位与 128B `AccountingInfo` 字节布局。 | v2.0 扩展保持向后兼容。 |
| R-28 | 契约单一事实来源 | **已满足（E2）** | `kernel/abi.rs` 为内核与用户库共用单一来源；`scripts/check-abi.py` 在每次回归前自动校验全部 49 调用、9 错误码、22 权限位、`ABI_VERSION`、`ACCOUNTING_INFO_SIZE == 128` 与 `MICROKERNEL.md`、`ABI_MATRIX.md`、内核分派臂完全一致。 | IDL 自动生成多语言绑定。 |
| R-29 | 模型有价值但不替代实机 | **已满足（E2）** | 历史 `src/` 宿主模型（6/6 通过）清晰隔离为 E1 参考；全部内核结论由 QEMU 实跑、6 点故障注入与 4 核合法变更 SMP fuzzer 支撑。 | 接入物理开发板 E3 验证。 |

## 阶段门禁状态（QEMU v1.0.0 全部达成）

| 门 | 状态 | 核心交付与实跑证据 |
|---|---|---|
| G0 可信基线 | **完成（E2）** | 固定 Rust 1.85.1 工具链、跨平台（Linux + Windows Git Bash）一键回归与基准脚本。 |
| G1 并发/TLB/失败原子性 | **完成（E2）** | 架构 HAL 拆分、审计缺陷修复、6 点确定性故障注入（`FAULT_SUITE_OK`）、强制 IPI 迁移并发 `PROTECT`/`UNMAP` shootdown（`MIGRATE_SUITE_OK`）、4 核合法变更 SMP fuzzer + 世代标签压测（`RANDOM_SUITE_OK`）、[UNSAFE_AUDIT.md](UNSAFE_AUDIT.md)。 |
| G2 完整 IPC/Reply/传递/通知 | **完成（E2）** | 读锁快路径 + 同核直交 `CALL`/`REPLY`、一次性不可伪造 Reply、带标签原子能力移动、掩码通知、取消与在途死亡确定唤醒。 |
| G3 用户供给内存/共享 | **完成（E2）** | `KIND_UNTYPED` 重类型（Frame/AS/Untyped/Endpoint slab/Notification slab）、128B `AccountingInfo` 全记账、U-mode `mem_service` 配额服务、32 KiB 无锁 SPSC 共享环（`sdk::ring` + `ring_service`/`ring_client`）。 |
| G4 用户态驱动/中断 | **完成（E2）** | 16550 UART 轮询/PLIC THRE/外部 RX 唤醒/死亡重启 + 持久 `uart_service`；受控 `SYS_FRAME_DMA_ADDR=50` + 纯 U-mode VirtIO-BLK v2 DMA 块设备驱动（`VIRTIO_SUITE_OK harts=[1 2 4]`）。 |
| G5 服务栈/SDK | **完成（E2）** | 纯 U-mode ELF64 加载器（`elf_loader.rs` + `elf_demo.rs`）、服务注册表（`registry_service.rs`）、持久 UART 服务与无特权 `service_client`、KV→Audit 三层 RPC 与恢复、完善 `aista_sdk.rs` 与 [SDK_GUIDE.md](SDK_GUIDE.md)。 |
| G6 性能工程/扩展性 | **完成（E2）** | `PerHartRwLock` + 每对象 `TicketLock` + 原子 Reply 位图 + direct handoff + WFI 空闲；4 核并行 4 对 RPC 吞吐较单锁基线提升 **4.22×–5.25×**，`1→2→4` 核单调正向扩展（[ipc-v1-final.md](evidence/perf/ipc-v1-final.md)）。 |
| G7 发布收口 | **完成（E2）** | 冻结 `ABI_VERSION = 0x0001_0000`、[ABI_MATRIX.md](ABI_MATRIX.md)、[UNSAFE_AUDIT.md](UNSAFE_AUDIT.md)、ADR-0021..0023、强化 `check-abi.py`、全套件 0 告警实跑通过与 [RELEASE_AUDIT.md](RELEASE_AUDIT.md) 签收。 |

## 一键复现入口

```sh
source scripts/aista-env.sh
bash scripts/regression.sh all
QEMU_SMP_LIST="1 2 4" bash kernel/test-fault.sh
QEMU_SMP_LIST="4 4" bash kernel/test-migrate.sh
QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh
QEMU_SMP_LIST="1 2 4" bash kernel/test-uart-rx.sh
QEMU_SMP_LIST="1 2 4" bash kernel/test-virtio.sh
BENCH_RUNS=3 BENCH_HARTS="1 2 4" bash scripts/bench-ipc.sh
cargo test --offline --features std --lib
```
