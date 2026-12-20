# aistaCore 需求追踪表（R-01 … R-29）— 2026-12-19 G7 中期复核

> 证据等级：E0 设计声明，E1 宿主模型，E2 QEMU 裸机实跑，E3 目标硬件实测。本表状态严格限定于当前已提交实现与实跑证据，不把“有接口/有一次绿灯”写成生产证明。G1–G6 保留未关闭缺口，所以**没有任何条目达到完整最终验收的“满足”**。旧初始快照历史保存在实施日志；本表取代其能力描述，不得被 README 当作过期文件。当前 HEAD `9c95052`，未推送。

## 总体结论

- 裸机 QEMU RV64 微内核主线真实存在；S-mode 特权操作与 U-mode 装载/驱动/服务策略分离，普通内核无注入钩子。
- 最新完整普通回归：`scripts/regression.sh smoke` 在 `-smp 1/2/4` 通过（637/6/10/4 均为预期负例；含新增 affinity/直投故障/过期回复槽/AS 池耗尽用例，fault suite 计数 638/6/10/4）；四核 stress 8/8 通过；独立 UART RX 与 opt-in fault suite 有各自实跑证据（E2）。
- 没有 E3 目标板数据；没有完整 v1.0 ABI 冻结、性能改进前后一致收益或形式化验证。全局单锁、固定对象池与静态内核缓冲区保留。

## R-01 … R-29

| ID | 要求摘要 | 当前状态 | 已落盘实现 / 实跑证据（E2 除注明外） | 尚未满足 / 下一步 |
|---|---|---|---|---|
| R-01 | 真实微内核边界 | 已实现/待强化 | `kernel/main.rs`,`memory.rs`,`objects.rs` 只放特权机制；策略/装载/驱动在 `kernel/users/init.rs` 与各 U-mode 镜像；隔离、MMIO、服务实跑记录见实施日志。 | init 嵌入内核镜像，无通用 ELF/模块加载与可替换系统服务启动规范。 |
| R-02 | 普通开发者与专家两层能力 | 已实现/待强化 | raw ABI `kernel/abi.rs`; no_std SDK `kernel/users/aista_sdk.rs` 含 Cap、RPC/Reply、通知、typed KV、Audit、Frame/AS；普通客户端与独立服务通过高层接口实跑。 | 仅纵向示例，未冻结稳定版本化 SDK/ABI；无文档化长期兼容承诺。 |
| R-03 | 架构相关/无关分离 | 部分 | Sv39/页表在 `memory.rs`，SBI/陷阱/调度入口在 `main.rs`，对象层集中 `objects.rs`。 | 未用 trait/模块形成可移植 arch HAL；hart id、PLIC、SBI 细节仍与通用对象逻辑耦合。 |
| R-04 | Rust 安全边界与 unsafe 最小化 | 部分 | no_std；unsafe 集中在硬件/静态池/页表操作，用户复制逐页校验。 | 没有完整 unsafe 安全不变量审计/证明；固定 `static mut` 仍多，未跑 Miri/形式化；不能称内存安全已证明。 |
| R-05 | 每任务地址空间隔离 | 已实现/待强化 | Sv39 独立根；fault 探针 cause=13/15；G1/G3 多个定向 U-mode 负例与四核 stress 通过。 | 共享/迁移并发覆盖仍有限；无长期 fuzz 或硬件隔离测试。 |
| R-06 | 所有内存显式记账 | 部分 | 页帧/TLB/PTE 引用计数与回收测试；G3 捐赠帧、别名拒绝、耗尽回滚与压力。 | 新增只读 `SYS_ACCOUNTING=45`（SDK `accounting_snapshot`）报告六个固定池占用字节，但未覆盖内核栈/消息槽；对象表与内核栈仍是静态 BSS、未统一可耗尽回滚，`ARENA_PAGES=512` 为过渡。 |
| R-07 | 分配器/内存来源可替换 | 部分 | G3 sole-owner frame donation -> reusable bank；用户可供给帧并在释放 PTE 引用后取回。 | 只覆盖用户页帧；内核对象/内核栈/消息缓冲无用户供给策略接口；不是完整内存对象服务。 |
| R-08 | 映射变化全局 TLB 一致性 | 部分 | 代际同步 shootdown，等锁路径服务刷新；定向 PROTECT/UNMAP/shared-alias fault/AS 生命周期与四核 stress；`test-migrate.sh` 观测四个主动 yield 探针覆盖全部四个物理 hart 且至少两个任务跨 hart，ADR 0003。 | 迁移仅自然调度下协作式观测，缺强制迁移、迁移与危险回收并发定向窗口及更广负载；shootdown 成本高，未做性能/硬件验证。 |
| R-09 | 受控共享与零拷贝 | 已实现/待强化 | Frame/AS 能力派生、双 AS 共享同帧、只读降权、用户映射原地校验；`blob_service`/`blob_client` 高层零拷贝示例实跑。 | 共享是显式同帧映射，不是通用大消息传输对象；无 scatter/gather、可增长共享缓冲或跨核一致性 fuzz。 |
| R-10 | 能力不可伪造、只衰减、可撤销 | 已实现（QEMU） | 64位带标签句柄统一解码、KIND/rights/对象存活检查、删除后旧标签/裸槽失效、权限子集与截断拒绝、递归撤销；错误类型与槽复用负例实跑。 | 旧首次安装裸槽兼容入口受 stamp==1 限定；不把并发验证/形式化证明作为 v1.0 签收门槛。 |
| R-11 | 稳定句柄世代 | **已实现（QEMU）** | 64位句柄编码槽+每槽 stamp；自动分配/阻塞回复返回带标签句柄，删除/移动后旧标签拒绝，槽复用新标签不同；新增 SYS_CAP_SEND_TAGGED=42 传递 u64 标签句柄，SDK send_to/receive_cap 已迁移；两任务×1024创建/删除/复用后旧标签与旧裸槽均 BADF，跨槽接收重新贴当前标签；-smp1/2/4 通过。 | 旧 SYS_CAP_SEND 的 u16 原始槽接口仅兼容每任务槽首次安装；裸槽数值在首次安装前不是已签发句柄，SYS_CAP_RESOLVE 显式解析当前标签。 |
| R-12 | 撤销线性化与在途调用 | 已实现/待强化 | 根及来源戳递归撤销；通知/回复撤销、阻塞取消/杀死、委派 frame 能力撤销不破坏已建映射的新增定向用例。 | 无常驻在途抢占窗口的全量随机压力或形式化证明；新增无能力只读/预期失败伪随机风暴，未覆盖合法变更操作随机并发。 |
| R-13 | 权利与生命周期引用分离 | 已实现/待强化 | cap/TCB/PTE/共享 AS 引用分离；活动 AS 最后引用销毁但 frame cap 仍钉住帧的 Case4；释放后新 AS 重映射实跑。 | 高层服务监督/资源管理器仍最小，整体生命周期未生产验证。 |
| R-14 | 对象状态机明确、销毁可查 | 部分（状态表已补） | Task/Endpoint/Reply/Notification/AS/Frame/MMIO 有状态/世代/清理路径；资源与生命周期负例。`docs/MICROKERNEL.md` §3.1 已补对象状态、合法转移入口、线性化与回收失效表。 | 表为实现审计摘要，不是形式化/模型检查证明；缺逐对象时序图与弱内存模型验证，跨类型完整收口未签收。 |
| R-15 | 真实可阻塞/抢占/退出线程 | 已实现/待强化 | 每任务 trap frame/内核栈/TCB；时钟抢占、阻塞、退出、杀死、共享 AS；wait 环拒绝并完整回滚；随机风暴发现并修复 YIELD 的返回未写回问题，现可观察返回 0。 | 无用户调度策略接口、优先级或亲和性；只有自然调度下协作式迁移观测，未构造强制迁移测试。 |
| R-16 | 调度机制与策略分离 | 已实现（QEMU，最小机制） | 策略状态独立于选取/切换机制；默认 RoundRobin；`SYS_SCHED_POLICY=43`（需 ALLOC_TASK authority）可在运行时选择 FixedPriority，`SYS_TASK_PRIORITY=44`（需 TCTL）设置 TCB 0..=7 权重；`SYS_TASK_AFFINITY=46`（需 TCTL）把 TCB 绑定到非零且仅在线的 hart 位图，`pick_ready_locked` 只选当前 hart 位被置位的 Ready 任务（与两种策略正交，下一次选中生效）；新任务默认权重 0、亲和性全部 hart，init 权重 7，复用清零/恢复；QEMU `-smp1/2/4` 用 guard 占 hart 测试排序/拒绝、用单 hart 探针跨抢占观察 SYS_HARTID 恒定并恢复默认均通过。 | 权重/模式/亲和性由特权任务经内核接口设置，尚无独立用户态可下载策略者、全局严格优先级屏障或动态在线 hart 策略；不宣称实时性、优先级反转安全或公平性。 |
| R-17 | SMP 进入实现 | 已实现/待强化 | 四 hart 启动/定时/IPI/跨核唤醒/同步 shootdown；四核 stress 8/8、定向跨核门控测试；每 hart 用户任务实跑。 | 无亲和性策略、明确迁移保证与大核心扩展性；单锁限制。 |
| R-18 | 单核不限制最终多核架构 | 部分 | 多 hart 实跑；每 hart 栈/当前任务/IDLE 标记。 | 全部共享对象仍单锁；G6 未取得一致吞吐提升，不能称可扩展。 |
| R-19 | IPC 支撑真实服务 | 已实现/待强化 | 同步/非阻塞端点、同步 call/recv_reply/one-shot reply、通知、至多 2 叶能力原子转移；KV->独立审计链+普通客户端恢复实跑。 | 内联 32B、固定队列深度；无通用大消息/流控/健壮监督；稳定性有限。 |
| R-20 | 能力随消息全有或全无 | 已实现/待强化 | move 语义、接收槽/权限验证、无效目标/容量不足回滚；定向验证拒绝越权不占槽。 | 仅固定上限小集合；无长期并发随机 fuzz 结论。 |
| R-21 | 一次性不可伪造 Reply | 已实现/待强化 | 内核安装 Reply cap；伪造/重放/转发拒绝、服务死亡 ERR_NOENT、调用者取消、三轮回调实跑。 | 固定容量/内联 32B；与更复杂多并发服务调用压力有限。 |
| R-22 | 通知完整语义 | 已实现/待强化 | word、wait/poll/mask、多等待者按 mask 部分消费；G5 通知门与 G4 驱动信号使用。 | 64-bit、并发高频 signal/wait 压力有限；无形式化验证。 |
| R-23 | 用户态中断与真实驱动 | 已实现/待强化 | 受保护 MMIO cap/页映射权限；真实 U-mode 16550 轮询、PLIC 中断发送、socket RX 外部唤醒、驱动死亡解绑/重启实跑，1/2/4 hart。 | 只一个 UART；无一般设备模型、多共享设备、DMA/IOMMU、完整孤儿 IRQ 压力；空闲核仍轮询 PLIC claim。 |
| R-24 | 性能指标可比较 | 部分（基线+只读快路径+并行负例） | `scripts/bench-ipc.sh` 测空 syscall/通知/yield/RPC 分布吞吐，并新增 1 vs 4 独立 RPC 对的起跑门到退出聚合吞吐与观测 hart 位图；`docs/evidence/perf/ipc-parallel-baseline.md` 三次/配置显示四对吞吐仅约单对 1.05×/1.19×/1.10×（smp1/2/4 中位），未随核数扩展。 | 仅 QEMU 相对时基；共享 IPC/RPC 的全局锁/迁移瓶颈尚未优化，并行测量无亲和性、无硬件绝对性能或实时性结论。 |
| R-25 | 性能优化前有依据、不改语义 | **已实现（QEMU，专项）** | 改动前先测同版 IPC 基线；只读核号/时基旁路全局锁（`trap_handler` 纯观察快路径），前后各 3 次：4 hart 空只读调用中位 1395→402 ns/op，1 hart 774→412，2 hart 823→360；完整回归/随机通过，详见 `docs/evidence/perf/ipc-fastpath.md`。 | 仅覆盖无共享状态的只读调用；IPC/通知/RPC/映射仍经全局锁，未证明其多核线性扩展；不以固定周期目标或硬实机性能签收。 |
| R-26 | 证据等级真实 | 已实现/待强化 | 日志/追踪区分 E1/E2/E3；E3 明确缺失；每增量记录失败、限制与命令。 | 持续执行；未有目标硬件证据与独立复现者报告。 |
| R-27 | ABI 契约完整可查 | 部分（调用表已对齐） | `kernel/abi.rs` 是常量单一来源；`docs/MICROKERNEL.md` §4/§4.1 已补全 1..46 号调用（45 为只读池占用快照 ACCOUNTING，46 为 `TASK_AFFINITY`）与 9 个负错误值（含 43 `SCHED_POLICY`、44 `TASK_PRIORITY`）（含 41 `CAP_RESOLVE`、42 `CAP_SEND_TAGGED`），说明 64 位标签、目的裸槽与返回标签、错误值表、旧 u16 仅首次安装及只读快路径边界。 | 仍是摘要表，没有逐调用×逐错误的完整状态转移/线性化矩阵；调用表已由 `scripts/check-abi.py` 机器检查；未冻结版本化 ABI。 |
| R-28 | 契约单一事实来源 | 部分（调用表机器检查） | ABI 常量由同一 `kernel/abi.rs` 给内核与用户库；用户镜像直接引用。`scripts/check-abi.py` 在每个 `scripts/regression.sh` 模式前核对常量/文档 §4 的 45 个名称与编号（1..46，无重复）、§4.1 的 9 个错误符号/数值及 `objects.rs`/`main.rs` 的 45 个分派符号，证据 `docs/evidence/g7/abi-drift-check.log`。 | 机器检查仅覆盖调用名/编号/分派存在性；错误符号/数值已由同一脚本核对，结构偏移、各调用错误集合/优先级与参数语义仍手工审计，尚非生成的类型化 ABI。 |
| R-29 | 模型有价值但不替代实机 | 部分 | 历史宿主 6 测试明确不计内核证据；核心结论来自 QEMU U-mode 实跑；存在确定性通知门与注入钩子。 | 无属性模型/fuzz 最小复现工坊与长期随机并发结果；宿主旧模型未纳入当前回归核心。 |

## 门禁状态（2026-12-19，`7b5b8cc` main）

| 门 | 状态 | 证据与剩余工作 |
|---|---|---|
| G0 可信基线 | 完成 | `8c3b857`；固定工具链、smoke 1/2/4、启动时延、日志/ADR。 |
| G1 并发/TLB/失败原子性 | 核心已实跑，未全签收 | `f1ba0ab`,`f8d82d4`,`1575834`,`9c95052` 定向降权/UNMAP/共享写、AS 生命周期、撤销、RECV_REPLY 单点注入；`a694e1f` 修 R-11 核心，`7b5b8cc` 随机/回归通过；缺强制迁移、所有路径故障注入与长期合法变更随机并发。 |
| G2 完整 IPC/Reply/传递/通知 | **QEMU 功能验证通过（核心）** | call/reply、一次性 Reply、带标签原子能力移动、通知 mask/poll、取消杀死、多轮回调实跑；固定 32B/2 cap/深度2 的边界明确。 |
| G3 用户供给内存/共享 | 部分完成 | frame donation bank、共享零拷贝、别名拒绝与耗尽回滚；静态对象/内核栈与通用大消息对象未替换。 |
| G4 用户态驱动/中断 | QEMU 最小纵向完成 | MMIO、UART 真实轮询/中断/RX/死亡解绑重启，1/2/4 hart；单设备，无 DMA/通用驱动框架/E3。 |
| G5 服务栈/SDK | QEMU 最小栈完成 | no_std SDK、KV+独立审计+普通客户端、在途死亡恢复、共享帧服务、驱动服务；缺通用监督/冻结 ABI/更广服务。 |
| G6 性能工程/扩展性 | **经证据支持专项优化，部分完成** | `7b5b8cc` 只读调用旁路全局锁，三 hart 配置前后对照见 `docs/evidence/perf/ipc-fastpath.md`；通知/RPC/映射仍串行，无全面 SMP 扩展性/E3。 |
| G7 发布收口 | 审计已更新，未签收 | `docs/RELEASE_AUDIT.md` 按 `7b5b8cc` 记录功能、证据、明确缺口；ABI 表已对齐 1..46 号但逐错误契约仍保留；调度最小可切换策略已实现；缺通用资源、共享 IPC 优化、逐错误/参数 ABI 矩阵与完整最终签收（调用表漂移已机器检查）。 |

## 复现入口

```sh
source scripts/aista-env.sh
bash scripts/regression.sh smoke
AISTA_STRESS_RUNS=8 bash scripts/regression.sh stress
bash scripts/bench-ipc.sh
bash kernel/test-uart-rx.sh
bash kernel/test-fault.sh
QEMU_SMP_LIST="1 2 4" bash kernel/test-deadlock.sh
```

普通与 opt-in 套件的证据记录在 `docs/IMPLEMENTATION_LOG.md`；没有运行的检查不得写成通过。
