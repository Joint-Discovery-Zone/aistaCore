# aistaCore

阶段性验收审计见 [RELEASE_AUDIT.md](docs/RELEASE_AUDIT.md)：机制纵向切片已实跑，完整 v1.0 的门槛与当前缺口分别列出，不将 RC 表述为最终签收。
aistaCore 是一个可在 QEMU RISC-V 64 `virt` 上启动的独立、`no_std` Rust 微内核。本仓库当前处于 **v1.0 路线实施中，尚未达到完整 v1.0 验收**；G0 已完成，G1–G6 有已合入并实跑的增量，G7 发布门尚未通过。已实现和已验证的范围严格以下文、[实施日志](docs/IMPLEMENTATION_LOG.md) 与最新复核为准；[需求追踪表](docs/REQUIREMENTS.md) 已按 2026-12-19 的中期审计更新，逐项保留尚未达到最终验收的缺口。

内核只保留机制：Sv39 独立地址空间、物理帧与引用计数、SMP 启动/抢占与同步 TLB shootdown、可撤销能力、同步端点、一次性 Reply、原子能力随消息、通知与 PLIC 中断委托、受权限检查的设备 MMIO 能力与先认领后完成（complete）的真实 PLIC 用户中断通知。程序装载、启动策略和测试逻辑都在 U-mode 的 `init` 中实现；内核不解析 ELF，也不包含文件系统、网络协议或设备业务驱动。当前 U-mode UART 测试驱动验证受保护 MMIO、真实发送、PLIC 中断驱动和阻塞驱动死亡/解绑/重启，尚未实现设备 DMA、完整服务化或服务重启策略。

## 快速开始

依赖：Rust 1.85.1（带 `riscv64gc-unknown-none-elf` core 库）、`ld.lld`、`riscv64-linux-gnu-objcopy`、`qemu-system-riscv64`（默认 OpenSBI 1.3）。不需要 Cargo、crates.io、libc 或 libstd 构建内核。

```sh
source scripts/aista-env.sh       # 自动发现固定版本工具链与 vendored RV64 sysroot

bash scripts/regression.sh smoke  # 干净构建 + QEMU -smp 1/2/4 回归，失败非零退出
bash scripts/regression.sh stress # 多核压力入口
bash scripts/regression.sh bench  # 启动墙钟基线
bash scripts/regression.sh bench-ipc # U-mode 系统调用与同步 RPC 基线
bash scripts/regression.sh all    # smoke + stress + bench
```

若工具链不在脚本默认位置，可显式设置：

```sh
RUSTC=/path/to/rustc-1.85.1 AISTA_NONE_SYSROOT="$PWD/vendor/rust-std-1.85.1" \
  bash scripts/regression.sh smoke
```

每个回归模式先运行 `python3 scripts/check-abi.py`，检查 `kernel/abi.rs`、ABI 文档调用表与内核分派符号是否漂移（覆盖调用名、编号、分派存在性以及错误符号/数值）。

更细的配置仍可直接调用内核脚本：`QEMU_SMP_LIST=4 bash kernel/test-qemu.sh`、`AISTA_STRESS_RUNS=5 bash scripts/regression.sh stress`。

## 当前已验证范围

- commit `9391dc2`：`scripts/regression.sh smoke` 退出码 0；`-smp 1`、`-smp 2`、`-smp 4` 均在线并真正执行用户任务，末尾 `QEMU_SMOKE_OK harts=[1 2 4]`。完整日志见 `docs/evidence/g0/qemu-smoke.log`。
- 工具链：rustc 1.85.1 (4eb161250 2025-03-15)，LLVM 19.1.7；Ubuntu LLD 18.1.3；GNU Binutils objcopy 2.42；QEMU 8.2.2；OpenSBI v1.3。
- 启动到关机的宿主墙钟基线（7 次，`-smp 1`，含 init 验收工作）：min 473 ms / median 490 ms / mean 493 ms / max 539 ms。这是 QEMU 相对趋势，不是目标硬件绝对性能。见 `docs/evidence/perf/boot-baseline.md`。
- U-mode 系统调用/RPC 微基准（`scripts/bench-ipc.sh`，经只读 `SYS_RDTIME` 读取 QEMU 虚拟时基）：`-smp 1/2/4` 各 3 次，只读 `SYS_HARTID`/`SYS_RDTIME` 在 trap 入口旁路全局锁后，空 `SYS_HARTID` 中位约 0.36–0.42 us（优化前 0.77/0.82/1.40 us 对应 1/2/4 hart，见 `docs/evidence/perf/ipc-fastpath.md`）；同步 call/reply 每次 256 个样本的中位数约 418–456 ticks（约 41.8–45.6 us，按 100 ns/tick 换算），p95 约 528–1194 ticks、max 约 1271–7771 ticks，吞吐约 1.59–2.24 万次/秒。只读调用已不再随 hart 数增加而变慢；当前调度下 256 次调用仅 0–2 次由不同 hart 服务，尚不能给出纯跨核 IPC 或扩展性结论。原始 9 次运行及分布见 `docs/evidence/perf/ipc-baseline.md`；这些是 QEMU 相对数值，不是目标硬件性能。 首次针对空闲核锁竞争的三组退让实验未取得一致收益（广播 IPI 明显拖慢 4 核 RPC），未合并，详见 `docs/evidence/perf/idle-wait-experiment.md`。
- 独立 RPC 并行基线（`scripts/bench-ipc.sh` 的 `BENCH_PARALLEL` 行，报告 `docs/evidence/perf/ipc-parallel-baseline.md`）：1 对与 4 对独立客户端/服务端，每客户端 128 次同步 call/reply，从共享通知门到全部退出的聚合吞吐。`-smp1/2/4` 各 3 次的中位吞吐，单对/四对分别约 17.7k/18.6k、17.8k/21.2k、16.8k/18.5k calls/sec：工作量增至 4×而吞吐近乎平台，且多核运行观测到所有 hart 的跨核执行。该负例定位共享 IPC 路径的扩展性缺口，不是并行已经优化的证据；没有 hart 亲和性，数值仅 QEMU 相对趋势。
- 历史宿主消息模型 `cargo test --offline --features std --lib`：6 passed。该结果属于 E1 历史语义实验，不计入内核能力。

独立 `bash kernel/test-fault.sh` 编译时仅对测试内核启用 `aista_fault_suite`，在 `-smp 1/2/4` 注入一次 `SYS_RECV_REPLY` 用户复制失败，断言返回 `ERR_FAULT` 后原调用仍在队列中、同槽重试得到原请求并只回复一次（`FAULT_SUITE_OK harts=[1 2 4]`）；普通内核不含该注入钩子。独立 `bash kernel/test-migrate.sh`（`AISTA_MIGRATE_SUITE=1`，默认 `-smp 4`）运行四个主动 yield 的探针，记录各任务实际执行的物理 hart 位图，要求四个 hart 全部被覆盖且至少两个任务跨 hart 执行；它观测当前无亲和性调度器下的协作式迁入，不是强制迁移或危险回收窗口测试。独立 `bash kernel/test-random.sh`（`AISTA_RANDOM_SUITE=1`，默认 `-smp 4 4`）启动四个无能力任务，各执行 4096 次确定性伪随机选择：只读时钟/hart、YIELD，以及随机未知调用号和无效句柄上的预期失败；要求返回契约成立、绝不阻塞/panic、退出码为 0。同一套件还启动两个仅获降权 authority 的任务，各执行 1024 次创建/删除/复用 endpoint cap 槽的合法循环，验证创建成功、错误类型拒绝、删除后旧数值句柄立即 BADF。现已实现64位世代标签句柄及 tagged 传递：复用后旧带标签句柄与旧裸槽都被拒绝，新标签不同；复用后的能力可经 `SYS_CAP_SEND_TAGGED` 安全移动，SDK 已迁移，详见 ADR-0020 与 R-11。当前 `-smp 4` 串口包含故意负例的计数 `exited=637 faulted=6 killed=10 bad=4 harts_used=4 status=2`；故障与杀死是验收的一部分，脚本同时要求目标 init 输出、`init: all checks passed` 与 `exit task=0 code=0`。

G1、G2、G3 共享帧、G4 MMIO 与 G5 最小服务栈增量的证据见 `docs/IMPLEMENTATION_LOG.md`：当前 `bash scripts/regression.sh smoke` 在 QEMU `-smp 1/2/4` 通过，包含同步 TLB shootdown 与资源耗尽、通知掩码/多等待者、三轮回调、一次性 Reply 的伪造/重放/取消、原子能力随消息（含跨 hart），只读/读写 MMIO 授权、真实 U-mode 16550 轮询/中断发送，以及阻塞驱动被杀后的解绑与重启。新增 `sdk::mem` 高层 Frame/AddressSpace：普通客户端把派生帧能力传给独立服务，双方各自映射同一物理页并原地校验/写回，再解除映射、回收页帧。用户态新增 `aista_sdk.rs` 的无 `std` 能力/同步 RPC/通知封装，以及只通过高层接口访问的固定容量 KV 资源服务和普通客户端；KV 服务在应用每次请求前同步调用独立审计服务并验证计数，证明服务之间通过真正 IPC 协作。带未完成调用的 KV 服务被杀死时客户端得到确定 `NoEntry`，随后经控制端点接收新实例的发送能力并继续工作，审计服务本身不重启。当前普通串口结束计数为 `exited=637 faulted=6 killed=10 bad=4`，均为测试套件内的正常负例。新增 `SYS_TASK_AFFINITY=46` 每任务 hart 亲和性掩码（需 TCTL，约束调度器只在指定在线 hart 上选中该任务），并补齐对 `SYS_CALL` 直投复制失败返回 `ERR_NOENT`、`RECV_REPLY` 指定槽安装、过期保留回复槽、地址空间池耗尽回滚的普通验收；独立 `bash kernel/test-deadlock.sh`（`AISTA_DEADLOCK_SUITE=1`，默认 `-smp 1 2 4`）在只有 `SYS_CALL` 阻塞调用者时要求内核报告 `AISTA_DEADLOCK blocked=1 status=1` 而非 `AISTA_DONE`（输出 `DEADLOCK_SUITE_OK harts=[1 2 4]`）。独立 `kernel/test-uart-rx.sh` 经串口 socket 向真实 16550 输入 `uart-rx:ping\n`，在 `-smp 1/2/4` 验证未来外部输入唤醒阻塞的 U-mode 驱动、回显和完整退出（日志见 `docs/evidence/g4/qemu-external-uart-rx.log`）；该套件编译时单独启用，不计入普通 smoke 计数。

## 仓库结构与真相来源

| 路径 | 说明 |
|---|---|
| `kernel/` | **主线**：裸机微内核与用户态测试镜像（`abi.rs`、`main.rs`、`memory.rs`、`objects.rs`、`users/`）。 |
| `docs/REQUIREMENTS.md` | R-01…R-29 持久化追踪与证据等级。 |
| `docs/IMPLEMENTATION_LOG.md` | 阶段进度、未修复问题与下一步续作点。 |
| `docs/adr/` | 关键设计决定及理由。 |
| `docs/MICROKERNEL.md` | 机制内核 ABI/设计（随实现更新）。 |
| `scripts/` | 统一回归、环境与基准入口。 |
| `src/`, `Cargo.toml`, `docs/DESIGN.md` | **历史宿主内实验**：能力/端点消息状态机，不启动裸机内核，不代表 aistaCore 内核能力。 |
| `docs/KOKORA_AUDIT.md`, `docs/kokora/` | 历史外部审计/参考材料，只作教训与对比，不是 aistaCore 规格。 |

## 当前限制（诚实范围）

- **并发验收未关闭**：已实现同步代际跨 hart TLB shootdown、共享 AS 引用，以及 PROTECT/UNMAP/共享别名/活动 AS 生命周期/撤销的 QEMU 定向负例；已观测到主动 yield 任务在四个物理 hart 上迁移（仍缺强制迁移与危险回收窗口耦合覆盖）、仅有单点确定性故障注入；新增只读/预期失败方向的小型伪随机系统调用风暴，但仍缺合法变更操作的随机并发/属性测试，不能把“压力通过”当作无竞态证明。
- **性能门未关闭**：已建立 QEMU 内只读时基与空 syscall、通知、yield、call/reply 基线；尚无跨核专用负载的完整剖析，也没有带来一致收益并合入的快路径优化。E3 真实板卡数据未取得。
- **内存来源仍是过渡实现**：用户态可取回已捐赠且仅剩所有权引用的页帧；对象存储、内核栈与消息缓冲仍是固定静态池，不是完整可替换用户供给内存服务；尚无由用户映射承载的超大消息传输对象。
- **零拷贝边界**：共享方式是两个地址空间映射同一帧；它们是既定共享通道，不是内核替大消息复制队列做零拷贝。IPC 仍为 32 字节内联消息，Reply 与随消息能力有固定上限；不支持任意数量能力或通用 scatter/gather。
- **驱动与服务是纵向切片**：真实 U-mode 16550 驱动验证 MMIO、PLIC 中断、RX 唤醒、死亡解绑与重启；尚无多设备共享、DMA、完整用户态驱动接口或设备服务发现。最小 SDK、KV、独立审计、恢复与共享帧示例已实跑，但尚无版本化稳定 ABI、通用资源管理器或生产级服务监督策略。
- **内核仍是原型**：全局单锁、静态分区与固定上限保留；没有 v1.0 ABI 冻结、生产加固、形式化验证或硬件性能结论。

G1–G7 的推进与验收证据持续写入 [实施日志](docs/IMPLEMENTATION_LOG.md)；需求状态随提交持续更新；早期初始快照保留在实施日志中，不通过删除历史制造已完成印象。
