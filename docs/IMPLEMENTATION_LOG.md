# aistaCore 实施日志

> 每轮从本文件恢复：已完成、证据位置、未修复问题、下一步。日期使用 Asia/Shanghai。

## 2026-12-19 — G0 启动

### 已完成
- 检查 `git status --short --branch`：`main` 干净，HEAD=`9391dc2f736c25355d054792dbce8f3c6439e846`，与远端 `refs/heads/main` 一致；本轮起按新任务书仅本地提交、不推送。
- 读取任务书并建立持久化追踪表 [REQUIREMENTS.md](REQUIREMENTS.md)、ADR 目录与统一回归/基线脚本。
- 发现 `/tmp/aista-rust-1.85.1-x86` 临时工具链随会话环境消失；`/opt/aista-rust` 是 rustc 1.100.1（仅 x86 target），与 `vendor/rust-std-1.85.1` 的 core metadata 不兼容（实测 `error[E0514]: found crate core compiled by an incompatible version of rustc`）。
- 处理：下载并安装 `rust-1.85.1-x86_64-unknown-linux-gnu` 到 `/opt/aista-rust-1.85.1-x86/tool`，配合仓库内 vendored `riscv64gc-unknown-none-elf` sysroot；`scripts/aista-env.sh` 自动发现。

### 未修复 / 风险
- G0 基线尚未在全套新工具链下完成复跑。
- 旧 `src/` 与 `docs/DESIGN.md`、`docs/KOKORA_AUDIT.md`、`docs/kokora/*` 仍在仓库中：需明确标为历史实验/审计，不算内核成果。

### 下一步
1. ~~用 1.85.1 干净构建并跑冒烟回归~~ — 完成。
2. ~~运行启动耗时基线并记录环境/分位数~~ — 完成。
3. ~~更新 README 为 G0 统一叙事，提交 G0~~ — 完成（本提交）。
4. G1：先读清 `memory.rs/objects.rs/main.rs` 当前锁与页表/AS 实现，加入跨 hart TLB shootdown 和 SMP 压力/随机负向入口。

### G0 验收结果（实跑）
- 源码级干净构建：删除 `target/qemu` 后执行 `scripts/regression.sh smoke`，退出码 0，日志 `docs/evidence/g0/qemu-smoke.log`：
  - `OK: -smp 1 online=1 harts_used=1`
  - `OK: -smp 2 online=2 harts_used=2`
  - `OK: -smp 4 online=4 harts_used=4`
  - `QEMU_SMOKE_OK harts=[1 2 4]`
- 版本记录 `docs/evidence/g0/versions.txt`：rustc 1.85.1 (4eb161250 2025-03-15), LLVM 19.1.7, host x86_64-unknown-linux-gnu；LLD 18.1.3；GNU objcopy 2.42；QEMU 8.2.2；OpenSBI v1.3。
- 启动墙钟基线 `scripts/bench-boot.sh`（QEMU `virt -smp 1`，7 次，从 QEMU 启动到 SBI 关机，含 init 验收工作）：samples 483,494,481,492,473,490,539 ms；min 473 / median 490 / mean 493 / max 539 ms。落盘 `docs/evidence/perf/boot-baseline.md`。仅 QEMU 相对趋势。
- 历史宿主模型：`cargo test --offline --features std --lib` 6 passed，日志 `docs/evidence/g0/legacy-host-test.log`；明确为 E1 历史语义实验，不计入裸机内核能力。
- 统一入口 `scripts/regression.sh {smoke|stress|bench|all}`；G1 已提供 `kernel/test-stress.sh`。

### G1 续作入口
- 代码阅读顺序：`kernel/memory.rs`（AS 根页表、映射/解除保护、帧回收、AS 回收）→ `kernel/objects.rs`（`STATE` 锁、能力/对象状态、END/PORT/NOTIFY、系统调用分发）→ `kernel/main.rs`（每 hart trap、IPI、调度、TLB 刷新路径）。
- 首要缺口：跨 hart TLB shootdown；需要可阻塞全 hart 的请求/确认协议与内存序，确保危险回收/覆写前完成刷新。


## 2026-12-19 — G1 增量（未关闭门）

### 已完成
- `kernel/main.rs`：加入代际式同步 TLB shootdown（`TLB_GENERATION`、每 hart `TLB_ACK`、IPI 与确认屏障）；等待 `KERNEL_LOCK` 时服务刷新请求，避免 S-mode 等待 hart 死锁。详见 ADR 0003。
- `kernel/objects.rs`：`sys_map/sys_unmap/sys_protect` 全部接入同步刷新；最终释放地址空间前刷新全部在线 hart；移除旧 `ERR_BUSY` 规避；`AddressSpace.owner` 改为多任务 `attached` 计数，支持共享根页表及最后引用销毁。
- `kernel/users/init.rs`：加入 5000 组固定种子非法句柄/错误指针/溢出长度矩阵；加入能力表耗尽触发 `ERR_NOMEM` 后帧分配回滚及槽位/页复用验证。
- `kernel/test-stress.sh` + `kernel/test-qemu.sh`：四 hart 重复压力及新增通过的契约行断言；统一 `scripts/regression.sh stress` 已走新脚本。

### 实跑证据（E2，QEMU virt）
- `bash scripts/regression.sh smoke`：`OK -smp 1/2/4`，`QEMU_SMOKE_OK harts=[1 2 4]`；日志 `docs/evidence/g1/qemu-smoke.log`。
- `AISTA_STRESS_RUNS=8 bash scripts/regression.sh stress`：8 次 `-smp 4` 全部 `OK` 且 `AISTA_STRESS_OK runs=8 harts=4`；日志 `docs/evidence/g1/qemu-stress.log`。每次运行 4 hart 上现有映射/解除/降权/销毁路径会执行同步 shootdown，并跑 600 轮内存/任务生命周期回收、阻塞/运行任务杀死、通知与非法调用矩阵。

### 仍未完成 / 风险
- G1 尚无定向故障注入/确定性调度来强制“其他 hart 已缓存陈旧 TLB、随后复用页/降权/共享写”的窗口；当前通过 IPC 进程级别压力和整机回归佐证，不能宣称所有并发线性化已证明。
- 尚无全 syscall 的逐项失败原子性审计与阻塞撤销竞态矩阵；无 G3 用户供给页/策略接口；G2–G7 未开始。
- 共享 AS 支持只有机制与旧回归，尚无专门多任务共享/写时降权/迁移测试。

### 下一步
1. 为 shootdown 增加可观察的定向用户态 remap/权限降级负向测试与确定性调度钩子（G1 关闭条件）。
2. 审计 IPC 路径并为 G2 设计一次性 Reply、能力传递与大消息共享描述。
3. 延续持久追踪表，仅本地提交，不推送。


## 2026-12-19 — G2 增量：通知掩码、轮询与多等待者（G2 未关闭）

### 已完成
- ABI 新增 `SYS_NOTIFY_WAIT_MASK=29`（a2=mask，a3=0 阻塞/1 非阻塞）与 `SYS_NOTIFY_POLL=30`（a2=mask，a3 必须为0）。
- `Notification` 仍为单 word 位集；每个 `BlockedNotify` 任务保存独立 `wait_mask`。一次 signal 在 `KERNEL_LOCK` 内按等待队列顺序寻找 `word & wait_mask != 0` 的等待者，只向该等待者交付并清除交集位，再继续唤醒其他匹配者；不相交位保持 pending、不匹配的等待者留在队列。
- 无效 mask=0、flags>1、POLL 非零保留参数返回 `ERR_INVAL`；无匹配位时阻塞入队或 POLL 返回 `ERR_AGAIN`。
- 新用户 payload `kernel/users/notify_mask.rs`：两个已阻塞等待者分别请求 `0x3` 与 `0xc`，单次 signal `0xf` 必须各得交集并退出0。init 另验证部分消费、剩余位、POLL、保留位拒绝与多等待者。

### 证据（E2）
- `bash scripts/regression.sh smoke` 通过 `-smp 1/2/4`，`QEMU_SMOKE_OK harts=[1 2 4]`；日志 `docs/evidence/g2/qemu-smoke-notify-mask.log`。新增退出计数为 `exited=609`。
- 未写/未验证：通知位宽超过当前 64 位 word 的 ABI 扩展、并发 signal/wait 高频压力、信号时 copy_to_user 失败唤醒其他等待者的专门用例。

### 仍未完成
- G2 其余：call/reply/reply_recv 或等价一次性 Reply、阻塞/非阻塞 send/recv 完整族、随消息能力传递及全有或全无回滚、大消息共享策略、单一来源 ABI 生成。
- G1 目标测试与契约审计、G3–G7 均未关闭。下一步继续 G2 的调用/回复与能力传递，或先为通知新增路径补压力。

## 2026-12-19 — G2 增量：同步 CALL、一次性 REPLY、取消/死亡唤醒

- 新增 `SYS_CALL(31)`、`SYS_RECV_REPLY(32)`、`SYS_REPLY(33)`；独立 `KIND_REPLY` 对象（32 槽），
  持有消息与接收方能力两种引用。Reply 不可 derive/grant，只能由 `RECV_REPLY` 内核原子安装到
  调用方指定的空槽，服务器不能伪造或转交。
- 调用方在请求入队或直接交付期间保持 `BlockedReply`；接收方用 `REPLY` 后变 Ready，a0=0。
  服务器死亡/调用方被 kill 时 `finish_task` 取消挂起回复；服务器再次 REPLY 得到 `ERR_NOENT`
  并消耗陈旧能力。重复/伪造能力返回 `ERR_BADF`，无副作用。
- 普通 `RECV` 不会静默弹出带 Reply 的 CALL 消息（返回 `ERR_INVAL`）；端点满时 CALL 返回
  `ERR_AGAIN`，不分配 Reply、不入队、不阻塞。
- 新用户服务 `kernel/users/replier.rs` 与阻塞客户端 `kernel/users/caller.rs`。验证：完整 payload
  变换、队列内 CALL、多次同核/跨核往返入口、forged/replayed reply、服务不回复退出唤醒调用方、
  调用方阻塞时被杀后服务 REPLY 得到 `ERR_NOENT`。
- 证据：`docs/evidence/g2/qemu-smoke-call-reply.log`（`QEMU_SMOKE_OK harts=[1 2 4]`）。
- 仍未完成 G2：消息随带能力（全有或全无）、以及将 reply/recv 合并作为单次 syscall 的通用入口；
  当前多轮往返由不同调用顺序覆盖，尚未加协议层客户端压力。不得标 G2 done。

## 2026-12-19 — G2 完成能力随消息与多轮往返

- `SYS_CAP_SEND(34)` / `SYS_RECV_CAPS(35)`：消息最多随带 2 个能力，传输期间由队列消息持对象引用。
  仅可移动发送者合法持有且为叶节点的非 AUTHORITY、非 REPLY 能力，接收权限等于发送权限；
  移动后发送者槽立即失效，非叶节点暂不允许以防止撤销派生关系悬挂。
- 接收端先验证端点权限、消息与槽数组指针、`slot_count == 消息能力数`、槽范围/唯一性/空闲，
  再复制消息；全部通过后一次安装。失败保留队列、消息、能力及所有引用计数。普通 RECV 不消费
  带能力/带 Reply 的消息。非阻塞队列满时 SEND_CAPS 返回 ERR_AGAIN 且不移动任何能力。
- 端点销毁释放尚未接收消息持有的能力/Reply 引用；被取消的阻塞普通发送也释放其待发消息资源。
- 用户态 `cap_receiver.rs` 验证通知能力实际可用、移动语义、双能力时占用/重复/数量不符/越界/坏指针
  的全失败，以及成功安装；QEMU `-smp 2/4` 实证发送者 hart0、接收者 hart1 的跨 hart 传送。
- `replier.rs` 同一服务同一端点连续处理三次 CALL/REPLY，调用方每次验证变换后的 payload；
  重放、伪造、服务死亡、调用方取消仍覆盖。
- 证据：`docs/evidence/g2/qemu-smoke-call-reply.log`（`QEMU_SMOKE_OK harts=[1 2 4]`）。
- G2 收口说明：`reply_recv` 由独立 `REPLY` + `RECV_REPLY` 两原语组合实现，不额外保留看似原子
  但会扩大内核状态的合并系统调用；无阻塞能力的发送明确不提供阻塞变体。ABI 仍标为 draft v0.2，
  尚未生成独立用户头文件。

## 2026-12-19 — G2 槽位契约修正；G3 增量：共享帧零拷贝与降权

- 审计槽位测试时发现 `SYS_CAP_GRANT(..., dest_slot, ...)` 只检查目标槽为空，却调用“取最低空闲槽”
  的分配器；当较低槽恰好空闲时返回值与 ABI 承诺不符。新增 `cap_alloc_at_locked`，明确在调用者/
  接收者指定槽安装并返回该槽；GRANT 与 CAP_SEND/RECV_CAPS 均使用它。能力传送用户测试改为显式
  接收非最低空闲槽 3、5、2，验证接收后从这些确切句柄使用通知，不再由偶然的槽编号掩盖问题。
- G3 增量（不宣称 G3 完成）：新 `kernel/users/shared_frame.rs` 在内核静态 ARENA 帧上验证真正的
  用户态共享映射数据面。同一物理帧在两个用户虚拟别名 VA_A/VA_B 可直接读写，写入一个别名由硬件
  从另一别名读出，无内核消息复制。`PROTECT` 将 VA_B 降为只读后，VA_A 写入、VA_B 直接观察更新
  （验证未误把整帧降权）；`UNMAP VA_A` 后 stale VA 的 PROTECT 返回 `ERR_NOENT`，重新 MAP 后数据
  仍在，证明 VA_B 映射钉住帧且未提前释放；最后解除两个映射。服务退出后 init 的原始帧能力仍可写，
  任务清理再释放该能力。该测试在 -smp4 上实际运行在 hart1（init 在 hart0），所有 UNMAP/PROTECT
  仍经过 G1 同步 shootdown。
- 证据：`docs/evidence/g3/qemu-smoke-shared-frame.log`，`QEMU_SMOKE_OK harts=[1 2 4]`，
  当前串口完成计数 `exited=615 faulted=2 killed=3 bad=1`。
- G3 仍未完成：帧与页表/对象仍需静态 ARENA，尚无用户捐赠页/内核对象存储与完整会计；共享仍仅
  单地址空间两别名+能力授予，尚无独立地址空间共享、MMIO 能力、缺页固定/钉住接口；大消息没有
  共享缓冲描述符数据面。下一步从把 CAP_RECEIVER 的双能力接收槽断言和用户供给帧接口开始。

## 2026-12-19 — G1 增量：活动任务上的定向陈旧 TLB 负例

- 新增 `kernel/users/tlb_toucher.rs`：用户入口在 `VA_SHARED=0x50000000` 上持续写或读，开始前用通知
  位 1 报到；参数 0 为写循环、1 为读循环。它不是内核替代检查：若映射未及时失效，硬件让任务继续
  写已降权页或继续读已解除页，内核将收不到预期保护/页故障。
- `init::test_targeted_stale_tlb` 建立独立地址空间与帧，将帧映射进该空间并交给 toucher：
  1. 写 toucher 运行后，init 对**另一个正在运行的任务**的 VA 执行 PROTECT→READ_ONLY；必须收到该
     任务的 S-mode protection fault（wait kind=1），不能只检查调用是否返回。之后清理故障任务。
  2. 新帧/新任务映射 RW，读 toucher 运行后 UNMAP 该 VA；必须收到 load page fault（kind=1）。
  3. 两种负例分别验证降权后的陈旧写与解除后的陈旧读；任务由调度器在真实时间片切换中运行。
- QEMU `-smp 1/2/4` 全部通过（`QEMU_SMOKE_OK harts=[1 2 4]`，日志见
  `docs/evidence/g1/qemu-smoke-targeted-stale-tlb.log`）。`-smp 2` 时写/读 toucher 分别在 hart0/
  hart1；`-smp 4` 时分别在 hart0/hart3，其中读+UNMAP 是实际跨 hart 定向刷新。故意故障数从
  `faulted=2` 增至 `faulted=4`，其余结束计数不变，预期行和前缀均由测试脚本严格匹配。
- 这是 G1 并发证据增量，**不表示全部负向/审计完成**：还需要 AS 销毁/活动任务迁移、撤销与共享写
  的定向负例，可重复的故障注入/确定性调度窗口，以及全 syscall 契约审计与随机压力。

## 2026-12-19 — G3 增量：独立地址空间共享同一物理帧的双向数据面

- 新增用户任务 `kernel/users/frame_sharer.rs`。`init` 创建独立地址空间的两个任务；每任务仅得到
  自己的 AS 句柄（槽 1，RIGHT_MAP）、共享帧句柄（槽 2，读/写）和私有通知句柄（槽 3）。
  两任务各自 `SYS_MAP` 同一物理帧到各自 VA `0x5000_0000`，没有共享页表，也不经消息复制数据。
- 任务 0 在映射中发布 `MAGIC1`；任务 1 在自己的页表中观察到后写入 `MAGIC2` 并退出 0；任务 0
  必须读到自己页表中的 `MAGIC2` 后才发确认位 2 并继续运行，随后由 init 杀死并验证 KILLED。
  init 同时等待两个任务的观察/确认位，避免只有单向“写成功”而没有读到对方物理写入的假阳性。
- QEMU `-smp 1/2/4` 全部通过。`-smp2` 时 observer/writer 分别在 hart0/hart1，`-smp4` 时分别在
  hart1/hart0（实际跨 hart 双向数据发布）；日志 `docs/evidence/g3/qemu-smoke-shared-frame-independent-as.log`，
  `QEMU_SMOKE_OK harts=[1 2 4]`，计数 `exited=616 faulted=4 killed=4 bad=1`。
- 仍不宣称 G3 完成：该增量由 init 明确把内核当前帧分配器提供的帧授予两个独立 AS；尚未实现
  面向普通用户地址空间的可撤销 MMIO 能力、用户捐赠/内存服务器管理页帧、资源会计替换静态 Arena，
  或共享缓冲的大消息数据面。G1 的 CONTRACT 审计也尚未全覆盖。

## 2026-12-19 — G1 契约审计修复：拒绝 TASK_WAIT 环

- 审计阻塞唤醒路径发现 `SYS_TASK_WAIT` 未检查等待图。两个互相持有 TCTL 的任务可分别进入
  `BlockedWait`，形成永久双向等待；这不是暂时的调度延迟，任何超时/杀死都无法唤醒它们。
- `sys_task_wait` 现在在改变调用者状态或写入用户状态指针之前沿目标任务的 `BlockedWait.tcb`
  链检查；若目标直接或间接已等待调用者，立即返回 `ERR_BUSY`，保持调用者 Running 且不产生
  半提交等待状态。链遍历有 `MAX_TASKS` 上界，已有合法链不受影响。
- 新用户负例 `kernel/users/wait_cycler.rs`：A、B 各有对方 TCTL，同时 WAIT 对方。首先等待者
  阻塞；第二个被 `ERR_BUSY` 拒绝并以 77 退出；第一个由正常任务退出路径唤醒并读到 77，随后以
  77 退出。init 验证两者都确实完成正常 status 交付，不靠 QEMU 超时或杀死解除。若没有修复，
  两个任务将永久阻塞并触发内核死锁检测。
- QEMU `-smp 1/2/4` 全部通过，`QEMU_SMOKE_OK harts=[1 2 4]`，证据
  `docs/evidence/g1/qemu-smoke-task-wait-cycle.log`。新增两个非零退出故计数为
  `exited=618 faulted=4 killed=4 bad=3`（`bad` 是测试故意非零退出，不是测试失败）。
- 这是单个失败原子性契约缺陷的修复与退出唤醒验证；全 syscall 审计、故障注入、重复随机压力及
  其他 G0–G7 门槛仍未完成。

## 2026-12-19 — G3 增量：用户→内核帧捐赠复用；G1/IPC 负例去除固定 yield 竞态

- 新 syscall 36 `SYS_FRAME_DONATE`。帧能力新增显式 `RIGHT_DONATE=1<<17`（与读/写/执行保护位
  独立）；`sys_frame_donate` 要求合法 KIND_FRAME 且持此权限。`memory::bank_frame` 只在
  `PAGE_REFS==1`（没有派生能力、没有页表映射）时成功，失败返回 ERR_BUSY 且原句柄仍可用。
- 成功捐赠时原来由能力持有的唯一引用直接转为内核 `FRAME_BANK` 的引用，不执行减引用；句柄清除
  并递增槽 stamp，因此旧句柄立即 ERR_BADF。引用仍被映射/别名持有则绝不允许进入 bank，避免
  回收后再分配导致同一物理页出现两个不相关所有者。
- `alloc_frame_page` 优先消费 bank 中帧，清除 banked 标志、递增物理页 generation 并清零整页
  后才交给新能力；只有 bank 空时才分配原始 ARENA。内核内仍以静态 ARENA 作为后备，故 G3 的
  “页帧由用户管理”只完成了捐赠/重用增量，不宣称完全替换。
- 用户测试 `test_frame_donation_and_reuse`：写帧→派生 DONATE 别名→原句柄捐赠应 ERR_BUSY→
  原句柄仍可写→删除别名→捐赠成功→旧句柄 FRAME_WRITE 应 ERR_BADF→32 轮新所有者写帧并再次
  捐赠。编译期/运行期确认 bank 帧只以 refs=1 进入，frame_ref_dec 拒绝误减 bank 引用。
- 回归暴露出取消测试的调度假设错误：`init` 在启动 caller/server 后只 yield 100 次便杀 caller；
  在 -smp4 某次运行中 caller 尚未入队 CALL，被杀后 server 在 gate 后永远等 Recv。改为确定性
  握手：server 先 RECV_REPLY 获得调用（证明调用已排队/调用者阻塞），再通知 init 位 1；init
  收到后才杀 caller，然后 signal 位 2；server 再 REPLY 必须返回 ERR_NOENT。gate 授权相应改为
  RIGHT_WAIT|RIGHT_NOTIFY，去掉了该窗口的 sleep/yield 猜测。
- 修复后连续两轮完整 smoke 均通过 -smp1/2/4，`QEMU_SMOKE_OK harts=[1 2 4]`；证据
  `docs/evidence/g3/qemu-smoke-frame-donation.log`。计数仍 `exited=618 faulted=4 killed=4 bad=3`。

## 2026-12-19 — G1 验证：最新内核八轮四 hart 压力复跑

- 在 d9e4bf5（WAIT 环修复、确定性 CALL 取消握手、帧捐赠复用、多 AS 共享等全部合入）之后，执行
  `source scripts/aista-env.sh && bash scripts/regression.sh stress`。该入口调用已有
  `kernel/test-stress.sh`，默认 8 轮独立 QEMU 启动，每轮 `-smp 4`，每轮重新构建并运行完整串口
  契约（600 轮抢占/回收窗口、同步 shootdown、阻塞杀死、5000 随机非法 syscall、全部新增负例）。
- 结果：8/8 轮均 `OK: -smp 4 online=4 harts_used=4`、`QEMU_SMOKE_OK harts=[4]`，最终
  `AISTA_STRESS_OK runs=8 harts=4`，退出码 0，无 panic/死锁/期望缺失。证据已以本次日志替换旧版
  `docs/evidence/g1/qemu-stress.log`。
- 这是对现有并发修复与新增功能的压力回归证据；仍不替代针对性 AS 销毁/撤销/共享写负例、确定性
  故障注入或全 syscall 逐项审计，因此 G1 相关任务仍保持未完成。

## 2026-12-19 — G3 负例：PTE 持有引用时拒绝帧捐赠

- 扩展用户 `test_frame_donation_and_reuse`：删除能力别名后创建空地址空间并把唯一帧句柄映射到 `VA_DATA3`；此时仅一个能力句柄，但 PTE 也持有帧引用。`SYS_FRAME_DONATE` 必须返回 `ERR_BUSY`，捐赠失败后原句柄仍可 `SYS_FRAME_WRITE`；随后成功解映射、释放空 AS、再捐赠成功且旧句柄失效，之后仍执行 32 轮回收复用。
- 该负例覆盖“能力别名不是唯一引用”的盲点，验证映射生命周期与捐赠转移在失败时原子回滚。
- `bash scripts/regression.sh smoke`：QEMU `-smp 1/2/4` 全通过，`QEMU_SMOKE_OK harts=[1 2 4]`；计数 `exited=618 faulted=4 killed=4 bad=3`。证据 `docs/evidence/g3/qemu-smoke-frame-donation-pin.log`。

## 2026-12-19 — G1 修复：UNMAP 必须先完成 shootdown 再释放帧引用

- 审计 `kernel/objects.rs::sys_unmap` 发现真实回收顺序缺陷：旧实现先从页表取回物理页并 `frame_ref_dec`，随后才调用 `tlb_shootdown_locked`。`frame_ref_dec` 在最后一个引用归零时立即把帧标为可分配；锁释放后其他 hart 可分配、清零并重新交付该帧，而目标 hart 仍可能缓存旧用户映射，造成陈旧写/读窗口。
- 修复：先执行同步 `tlb_shootdown_locked(hart)`（包含本地刷新、IPI 与全部在线目标 ACK），之后再释放该 PTE 的帧引用。持锁期间帧保持已分配状态，因此等待 ACK 不会被复用者提前覆盖；失败/提前返回的路径不改引用。AS 最终销毁路径已采用“先 shootdown 再 destroy”的同类顺序。
- 同步回归 `bash scripts/regression.sh smoke`：-smp 1/2/4 全过，`QEMU_SMOKE_OK harts=[1 2 4]`，计数 exited=618 faulted=4 killed=4 bad=3，证据 `docs/evidence/g1/qemu-smoke-unmap-reclaim-order.log`。
- 压力回归 `bash scripts/regression.sh stress`：8/8 轮独立 -smp4 全过，`AISTA_STRESS_OK runs=8 harts=4`，证据 `docs/evidence/g1/qemu-stress-unmap-reclaim-order.log`。
- 现有测试只能证明修复后全契约/压力通过；该顺序竞态没有被旧测试确定性触发，仍需专门的注入/调度证据，G1 不因此标为全部完成。

## 2026-12-19 — G1 syscall 契约：拒绝权限掩码高位截断

- 审计 `sys_derive` / `sys_cap_grant` 发现二者把 `usize requested` 直接截断为 `u32`。若调用者传入 `(1 << 32) | RIGHT_ALLOC_TASK`，高位被静默丢弃，畸形请求反而被当作低 32 位的合法子集成功创建能力。这违反保留/越界参数应拒绝且不得产生副作用的契约。
- 修复：两个入口在检查权限前先要求 `requested <= u32::MAX`，否则返回 `ERR_INVAL`，不分配槽、不改写目标槽。合法 32 位请求路径不变。
- 扩展 `test_invalid_syscall_matrix`：对有效 AUTH 能力派生带高位掩码必须 `ERR_INVAL`；对有效帧能力向 `usize::MAX` 写 8 字节必须 `ERR_FAULT` 且不改变资源；清理后继续全契约。`kernel/test-qemu.sh` 对应期望更新。
- `bash scripts/regression.sh smoke`：-smp 1/2/4 全通过，`QEMU_SMOKE_OK harts=[1 2 4]`，计数 exited=618 faulted=4 killed=4 bad=3。证据 `docs/evidence/g1/qemu-smoke-rights-truncation.log`。
- 本轮只覆盖 derive 的有效句柄高位用例及帧写入坏指针；grant 的修复由相同检查直接保护，尚未单列跨任务测试，整体 G1 仍未全部完成。

## 2026-12-19 — G1 补齐 CAP_GRANT 高位权限与失败不占槽的跨任务测试

- 在 `test_invalid_syscall_matrix` 中用合法 AUTH 源和新建但未启动的子任务测试 `SYS_CAP_GRANT`：`requested=(1<<32)|RIGHT_ALLOC_TASK` 必须 `ERR_INVAL`，不得写入目标 slot 0 或转移能力。
- 随后以合法 `RIGHT_ALLOC_TASK` 重试到同一 slot 0 必须成功返回 0，证明失败请求既未占槽也未破坏目标；启动子任务并等待其按约定以 42 退出，最后清理。该子任务按规定非零退出使完成计数增加 `exited+1 bad+1`。
- 相应更新 `kernel/test-qemu.sh` 两处串口期望与 README 当前计数为 `exited=619 faulted=4 killed=4 bad=4`；历史日志保留当时数值。
- `bash scripts/regression.sh smoke`：QEMU -smp 1/2/4 全通过，`QEMU_SMOKE_OK harts=[1 2 4]`。证据 `docs/evidence/g1/qemu-smoke-grant-rights-truncation.log`。
- 至此 derive 与 grant 的高位截断修复均有有效源句柄负例；整体 G1 仍缺其他审计/注入与完整压力，G3 后续及 G4–G7 仍未完成。

## 2026-12-19 — 当前 HEAD 全入口复跑（smoke + stress + bench）

- 在 `4d01c9d` 上执行 `bash scripts/regression.sh all`，退出码 0。
- smoke：QEMU `-smp 1/2/4` 全部通过，`QEMU_SMOKE_OK harts=[1 2 4]`，计数 `exited=619 faulted=4 killed=4 bad=4`。
- stress：8/8 轮独立 `-smp 4` 通过，`AISTA_STRESS_OK runs=8 harts=4`。
- bench：QEMU `-smp 1` 主机墙钟（含构建后至 SBI 关机、含当前扩展的用户测试）7 次样本 `615 596 615 610 631 619 615` ms，min=596 median=615 mean=614 max=631；脚本刷新了 `docs/evidence/perf/boot-baseline.md`。旧基线 473–539 ms 是较短测试集/旧提交的测量，不能直接当作纯内核性能回归；G6 仍需固定工作负载的隔离性能工程。
- 全量输出保存在 `docs/evidence/g1/qemu-regression-all.log`。该证据仍只覆盖当前已实现的机制/回归，不代表缺失的 G3 完整内存对象、G4 真实 U-mode 驱动、G5 服务/SDK、G6 优化与 G7 最终验收已完成。

## 2026-12-19 — G4 第一步：受保护 MMIO 能力与真实 U-mode UART 驱动

- 用户页表原先用 1 GiB S-only leaf 覆盖低端 MMIO，用户驱动无法获得任何设备页。现拆为绑定在用户 root 的 PLIC identity 页表项（priority/enable 0x0c000000，四个 S-mode context 0x0c200000），保留内核中断访问；RAM 仍为内核专属。`SYS_MMIO_CREATE` 以 `RIGHT_ALLOC_MMIO` 从 AUTH 派生带有物理基址/页数的 `KIND_MMIO` 对象（16 槽、世代与引用计数、失败回滚），只接受对齐且完全落在 0x10000000–0x40000000 的设备窗口。`SYS_MMIO_MAP` 独立检查 AS 的 `RIGHT_MAP` 与 MMIO 授权，禁止只读能力请求只写/读写；多页冲突时撤销已安装前缀并同步 shootdown。设备 PTE 用软件位标记，不进入帧引用计数或物理页回收；`unmap`/销毁地址空间不会把 MMIO 当 RAM 释放。
- 新增 `kernel/users/uart_driver.rs`：真正运行在 U-mode 的 16550 轮询发送驱动，映射页 VA 0x30000000，经 volatile LSR/THR 输出 `aista: user-mmio-uart-ok` 后以 0 退出。这里的设备页由能力授权映射，驱动不直接接触裸物理地址或内核对象。
- U-mode `init` 验收覆盖非对齐/RAM 基址拒绝、只读派生能力写映射拒绝、只读映射成功、已占虚拟页拒绝且不破坏原映射，再把读写权限映射进驱动 AS、装载启动并回收任务。真实串口 marker 由 QEMU 输出确认；smoke -smp 1/2/4 全过，`QEMU_SMOKE_OK harts=[1 2 4]`，计数 `exited=620 faulted=4 killed=4 bad=4`。证据 `docs/evidence/g4/qemu-mmio-uart-smoke.log`。另对含该新增用户驱动的同一构建复跑 8 轮四核压力，全部通过：`AISTA_STRESS_OK runs=8 harts=4`，证据 `docs/evidence/g4/qemu-mmio-uart-stress.log`。
- 本增量**不表示 G4 完成**：尚无 PLIC 到 U-mode 的中断路径/通知 ACK 交付、无完整驱动生命周期/死亡撤销映射与重启、无块/网络设备 DMA；G1 剩余审计与注入、G3 完整内存对象与零拷贝数据面、G5–G7 亦未完成。下一步应将设备 MMIO 映射与驱动服务/死机恢复联调，并补齐失败注入验证。

## 2026-12-19 — G4 增量：真实 PLIC 中断推进 U-mode UART、修复重复投递与阈值

- 新增 `kernel/users/uart_irq_driver.rs` 真实中断驱动：消息首字节启动 16550，随后每个字节由内核通知等待唤醒后写入；最后关闭设备 IER，再 ACK 释放 PLIC 源。启动方式与约束见 `docs/adr/0004-user-mode-uart-irq.md`。它是 U-mode 测试驱动，内核不包含 UART 事务/驱动策略。
- 真实验收暴露并修复两个 PLIC 错误：`handle_external_irq_locked` 将完成写到了 `claim_addr + 4`（实际是上下文偏移 8），导致 gateway 永远保持 claimed，只有第一次中断有效；现写回 claim 地址偏移 4。OpenSBI 遗留 S-mode context threshold=7，而委托源优先级为 1，导致 pending/enable 均置位仍不触发；现 `plic_set_enable_all` 启用源时把在线 hart 的 S context threshold 设为 0。两者均不是通过 host 模型推断，而是 QEMU pending/enable/threshold 与逐字节输出观测定位。
- `test_interrupt_driven_user_uart`：创建 UART IRQ10 通知并授予驱动 slot 0，映射读写 MMIO，验证中断推动真实输出 `aista: user-irq-uart-ok`；随后启动仅阻塞等待通知的驱动，YIELD 后杀死，等待 `status_killed`，清理 TCB/AS 并删除唯一 IRQ 能力，确认能重新绑定 IRQ10；重启的新驱动重新获得 MMIO 与通知能力并输出 `aista: user-irq-uart-restarted`。测试同时证明阻塞等待撤销、能力引用释放/解绑、源复用与重启。
- `bash scripts/regression.sh smoke`：QEMU -smp 1/2/4 全通过，`QEMU_SMOKE_OK harts=[1 2 4]`，计数 `exited=622 faulted=4 killed=5 bad=4`；新增一个预期被杀死驱动。证据 `docs/evidence/g4/qemu-plic-irq-uart-smoke.log`。同一代码 `regression.sh stress` 8/8 轮四核通过，`AISTA_STRESS_OK runs=8 harts=4`，证据 `docs/evidence/g4/qemu-plic-irq-uart-stress.log`。
- 仍未完成完整 G4：未实现真实外部输入/U-mode 中断入口、共享中断绑定、DMA/块设备及服务级故障重启；也尚无 G1 剩余故障注入/G3 完整数据面/G5–G7。当前满足的是“真实设备由 U-mode 驱动、由委托中断推进、阻塞死亡清理且可重启”的关键机制增量，不宣称阶段全部通过。

## 2026-12-19 — G5 增量：no_std SDK、真实 KV 资源服务/普通客户端与能力恢复

- 新增 `kernel/users/aista_sdk.rs`：封装 Cap、端点、Sender/Receiver、Notification、一次性 Reply 和同步 RPC；`sdk::kv` 提供固定 8 项、容量满/更新/删除/未找到/关闭语义的 `KvStore` 与类型化 `KvClient`。客户端镜像不手写系统调用或寄存器参数，也不依赖 libstd/libc/分配器。示例和构建步骤见 `docs/SDK_GUIDE.md`。
- 新增真实用户态 `kernel/users/kv_service.rs` 与 `kernel/users/kv_client.rs`，由用户态 `init` 装载并只授予完成工作所需的方向性能力。正常镜像完成 ping、缺键查询、写入/覆盖、满容量拒绝新键但允许更新已有键、删除与再次查询不存在、以及正常关闭；服务返回真实响应，非内核硬编码结果。
- 确定性服务死亡测试：旧服务移除在途 GET 后通过通知告知 init，然后阻塞不回复；init 杀死并回收它，客户端的在途调用实际收到 `Error::NoEntry`（不是被误判为缺失键）。客户端关闭旧发送能力；init 回收旧实例后才创建新端点与服务，把降权 send 叶子能力经控制端点交给同一存活客户端。客户端验证新实例为空，执行读写并关闭新实例，退出 0。旧回复无法写入、旧服务状态不泄漏到新实例，内核不管理服务名或恢复策略。
- `bash scripts/regression.sh smoke`：QEMU `-smp 1/2/4` 全部通过，`QEMU_SMOKE_OK harts=[1 2 4]`；串口证实正常与恢复两个高层客户端 marker，完成计数 `exited=626 faulted=4 killed=6 bad=4`。证据 `docs/evidence/g5/qemu-sdk-kv-service-smoke.log`。
- 这是 G5 的服务/SDK/实例失效与恢复增量。仍缺持久驱动服务及服务间协作、服务发现/名称解析接口、同一客户端的更多故障类型、共享内存接入高层 SDK、完整指南/示例版本化及 G5 全部门槛；G6/G7 和 G1/G3/G4 的其他未完成项仍在。

## 2026-12-19 — G4 增量：真正等待未来外部输入、空闲 PLIC 服务与 16550 RX

- 发现并修正关键空闲语义：`system_quiescent_locked` 原先把等待未来设备中断的唯一驱动与 init 一起当成死锁立即关机。THRE 发送测试的中断恰好在等待前已挂起，未暴露该问题。新增 `objects::external_wake_possible_locked`：仅当绑定 PLIC source 的通知确有等待者时，空闲 hart 持续服务自己的 PLIC context；没有可唤醒外部来源时仍报告 `AISTA_DEADLOCK`，不无限挂起错误测试。当前是 S-mode 轮询 claim 的安全过渡，不宣称已实现 SIE+WFI 空闲或 S-mode 中断入口，见 `docs/adr/0005-external-uart-rx.md`。
- 新增 `kernel/users/uart_rx_driver.rs`：真实 U-mode 16550 接收驱动，仅获设备 MMIO 与 IRQ10 通知能力。初始化 RX FIFO/IER，报告 ready 后阻塞等待通知；唤醒后从 RBR 读取数据、经 THR 回显、禁用最终 IER 并 ACK，校验完整 13 字节 `uart-rx:ping\n` 才成功退出。内核不读 UART 数据，宿主也不通过系统调用注入数据。
- 新增 `kernel/test-uart-rx.py`、`kernel/test-uart-rx.sh`：QEMU serial socket 控制器在观察到 ready 后向真实 UART 写入数据，持续读取完整串口直至检查回显、DONE 与干净退出。RX suite 编译门控在 `AISTA_UART_RX_SUITE=1`，普通 smoke/stress 计数不变，避免无输入后端误等。
- 证据 `docs/evidence/g4/qemu-external-uart-rx.log`：`UART_RX_OK smp=1/2/4`、`UART_RX_SUITE_OK harts=[1 2 4]`；`docs/evidence/g4/qemu-post-rx-smoke.log`：普通 smoke 三配置通过 `QEMU_SMOKE_OK harts=[1 2 4]`，无回归。
- 明确未完成：持久 U-mode 驱动服务、共享中断/DMA/块设备、真正 WFI 空闲与 S-mode 中断唤醒、其余 G4/G5 服务栈/G3/G1/G6/G7 仍未完成。

## 2026-12-19 — G5 增量：独立审计服务与 KV 的服务间同步 RPC

- 新增 `kernel/users/audit_service.rs`：独立 U-mode 固定状态审计服务，只收能力化消息，校验协议/nonce/保留参数并记录已到达 KV 请求，提供计数、ping 和优雅关闭；不知道 KV 表或内核对象布局。
- SDK 新增 `audit::{AuditLog, AuditClient}`。KV 服务把 handle 2 的只发送能力封装为 `AuditClient`，处理每次 KV 请求时先同步调用审计服务；只有审计成功才调用 `KvStore::handle` 修改本地状态并回复。审计服务死亡或调用失败时 KV 任务退出，等待中的调用由回复能力撤销得到确定错误，不先提交一个状态变更。
- `test_sdk_kv_service_and_recovery` 分别启动普通链和旧/新 KV 恢复链，均由初始化任务分发独立审计端点。普通客户端与恢复后的客户端都通过高层 API 查询审计计数非零，再关闭审计服务。普通链增加 1 个审计任务，恢复链增加 1 个，二者正常退出，故 smoke 预期从 `exited=626` 更新为 628；其余负例计数不变。
- 验证：`bash scripts/regression.sh smoke` rc=0，`-smp 1/2/4` 均通过，普通串口 `AISTA_DONE exited=628 faulted=4 killed=6 bad=4`，证据 `docs/evidence/g5/qemu-three-service-smoke.log`；`bash scripts/regression.sh stress` rc=0，`-smp 4` 完整回归重复 8 次通过 `AISTA_STRESS_OK runs=8 harts=4`，证据 `docs/evidence/g5/qemu-three-service-stress.log`。

## 2026-12-19 — G3/G5 增量：高层零拷贝共享帧 SDK 与服务原地校验

- `kernel/users/aista_sdk.rs` 新增 `sdk::mem::{AddressSpace, Frame}` 与 `Cap::send_to` / `Frame::send_to`：封装分配、降权派生、映射/权限/解除映射、能力随消息转移和归还页帧；不暴露 PPN。跨地址空间映射变更继续走内核 shootdown。
- 新增真实 U-mode `kernel/users/blob_service.rs`、`kernel/users/blob_client.rs`。init 只给客户端 `ALLOC_FRAME` 授权子集、自身 AS 能力、端点发送能力；给服务接收能力与自身 AS 能力。客户端分配并映射帧、写 64 字节模式、发送派生读写帧帧能力并同步调用服务；服务在自己的 AS 映射同一物理页、原地校验、写入 ACK 标记、unmap、关闭派生句柄后回复。客户端只从回复取得校验和，从自己的既有映射读取 ACK/校验数据，随后解除映射并把无别名、无 PTE 的原始帧 donate 回页池。无内核数据拷贝，服务不持有客户端 AS 能力、双方均未获得物理地址。
- 验证：`bash scripts/regression.sh smoke` rc=0，QEMU `-smp 1/2/4` 全部通过 `QEMU_SMOKE_OK harts=[1 2 4]`，串口含 `aista: blob-sdk-zero-copy-ok`，普通完成计数 `exited=630 faulted=4 killed=6 bad=4`（新增服务/客户端两任务）。证据 `docs/evidence/g5/qemu-shared-memory-sdk-smoke.log`。 `bash scripts/regression.sh stress` rc=0，`-smp 4` 完整回归重复 8 次通过 `AISTA_STRESS_OK runs=8 harts=4`，证据 `docs/evidence/g5/qemu-shared-memory-sdk-stress.log`。
- 这是高层 SDK 与真实二地址空间共享的增量：尚未实现变长/大消息自描述零拷贝协议、服务发现、内核对象存储全面改为用户供给、持久驱动服务与服务版本化；G3/G5 其余及 G1/G4/G6/G7 未完成项仍开放。

## 2026-12-19 — G6 增量：只读时基 syscall 与可复现 U-mode 系统调用/RPC 基线

- ABI 增加 `SYS_RDTIME=39`（无参数、无副作用，S-mode 读取同一单调虚拟时基并返回 64 位 ticks），不向 U-mode 开放 `time` CSR；SDK 增加 `time_ticks()` 与 `hart_id()`。这是增量 ABI 扩展，未移除或改变既有调用。
- 新增 `kernel/users/bench_ipc.rs`：普通 U-mode 客户端与独立 echo 服务只经 SDK 进行测量。4096 次 `SYS_HARTID` 测空陷入/分发/返回；4096 次 signal+wait 测**立即消费**的通知对（不宣称阻塞唤醒）；4096 次无就绪对端 yield 测无竞争让出路径；256 次同步 call/reply 记录每次虚拟 ticks、服务回复 hart、客户端调用前 hart，栈上保存后排序得到 min/median/p95/max/total/吞吐。客户端与服务不手写 ecall，时间采样本身的开销包含在计时区间内。
- 基准以 `AISTA_BENCH_SUITE=1` 单独编译/运行时启用，不改变普通 smoke/stress 的任务计数。新增 `scripts/bench-ipc.sh` 与 `scripts/regression.sh bench-ipc`：每个 hart 数重复运行 QEMU，要求回归全部通过且出现 `bench-ipc-done`，失败非零退出，输出 QEMU/时基/样本口径与每次原始行。首次运行发现 loader 不映射纯 `.bss` PT_LOAD（客户端写全局采样数组触发 store page fault），基准把 2 KiB 采样环放在用户栈上，不改内核内存布局；这是测量负载的约束记录，不是内核修复。
- 基线（`docs/evidence/perf/ipc-baseline.md`，3 次 × `-smp 1/2/4`，QEMU 8.2.2，虚拟时基按 10 MHz 换算）：`-smp1/2` 空 syscall 约 702–815 ns/op，`-smp4` 约 1325–1396 ns/op；立即 signal+wait 对 `-smp1/2` 约 4154–4622 ns/op、`-smp4` 约 5762–6229 ns/op。call/reply 的中位数范围：`-smp1` 418–422 ticks、`-smp2` 430–432、`-smp4` 453–456；p95 分别为 528–654、572–620、665–1194；max 分别 1915–3974、1271–7771、2916–7423；对应约 2.17–2.24、2.03–2.20、1.59–2.02 万 calls/s。9 次运行共 2304 次调用中只有 6 次由不同 hart 服务，因此这些数据**不是**纯跨核 IPC 或扩展性结论，随机调度也不足以测量跨核尾延迟。
- 数据线索：其它 hart 在空闲循环中持续抢全局 `KERNEL_LOCK` 时，即使空 syscall 也变慢约 1.8×，说明全局锁竞争已是可观察瓶颈候选；尚未做锁剖析或任何 G6 优化，不能据此宣称已定位唯一瓶颈或已改善并发。下一步需要可重复的并发 workload/亲和性控制或显式测量跨核切换，再做前后对照；目标硬件与 E3 仍缺失。G1/G3/G4/G5/G7 其余项仍开放。

## 2026-12-19 — G6 负结果：空闲 hart 退让实验未合并

- 从基线 `a0452d6` 出发，尝试让无 Ready 任务的 hart 不再轮询 `KERNEL_LOCK`，以检验“4 核空 syscall 变慢来自空闲核锁竞争”的假设。三个实现变体（广播 IPI+本地轮询、无 IPI 原子清全部位、无 IPI 只清一个位）均以相同脚本各跑 `-smp 1/2/4` 各 3 次。
- 结果并不一致：广播 IPI 让 4 核 RPC 中位 453–456 → 517–645 ticks、吞吐 15869–20173 → 5733–10565 calls/s，明确退化；无 IPI 清全部位使 4 核空 syscall 中位 1396 → 1146 ns，但 2 核立即通知 4484–4622 → 5080–5143 ns 变慢且 4 核样本离散；只清一个位则通知/RPC 中位普遍高于基线。首次 WFI 变体因 SIE clear 下无法可靠唤醒而超时，改为本地轮询才通过 smoke，但并未成为可接受优化。
- 决定：不合并调度改动、不修改基线语义；保留 `BENCH_REPORT` 可配置输出入口。将假设、各变体数值、限制与拒绝理由记录于 `docs/evidence/perf/idle-wait-experiment.md`。本轮没有可宣称的性能优化成果；G6 仍需并发负载/跨核放置控制、锁剖析和经前后对照验证的改进，E3 硬件仍缺。

## 2026-12-19 — G1 定向陈旧映射增量：独立地址空间共享同一帧时只对写者降权

- `kernel/users/init.rs` 的 `test_targeted_stale_tlb` 新增 Case 3：两个独立 AS 将同一物理帧以 RW 映射到相同 VA；两个真实 U-mode 任务分别作为写者和读者，通过通知门确认已开始访问，随后只把写者 AS 的 PTE 降为 R。测试要求写者下一次 store 触发 fault kind=1、cause=15（not-present 类保护页故障，由硬件页表权限决定），读者保持运行并可被正常杀死（status_killed），不能被写者的降权误伤或回收。
- 该负例覆盖共享帧/多 AS 下写者单边降权与 TLB 刷新，验证没有遗留可写别名、也没有把整个物理帧错误回收；配合原有 Case 1 活动写者 PROTECT 降权、Case 2 活动读者 UNMAP 负例。未新增内核原语，只扩展验收与串口预期（新增 1 次 fault 与 1 次 killed，普通 smoke 计数 630/5/7/4）。
- 验证：`scripts/regression.sh smoke` 全部通过，`-smp 1/2/4` 日志均出现新 marker，`QEMU_SMOKE_OK harts=[1 2 4]`；`scripts/regression.sh stress` 以 `-smp 4` 完整通过 8/8 次，`AISTA_STRESS_OK runs=8 harts=4`。证据：`docs/evidence/g1/qemu-smoke-targeted-shared-alias.log`、`docs/evidence/g1/qemu-stress-targeted-shared-alias.log`。
- 仍未完成 G1 目标子项：AS 销毁/撤销在活动或跨核迁移场景的定向覆盖、确定性故障注入、更多并发负例；本轮只补强共享别名降权 fault 的覆盖，不宣称 G1 完成。

## 2026-12-19 — G1 定向生命周期增量：活动地址空间引用与委派能力撤销

- `kernel/users/init.rs` 的 `test_targeted_stale_tlb` 新增 Case 4：活动 U-mode 读者持续读取期间，init 主动删除自己持有的 AS cap，只保留任务的 TCB 引用；此时 `SYS_FRAME_WRITE` 仍成功，随后杀死任务必须得到 `status_killed`，证明 AS 没有因调用者句柄消失而提前销毁。任务退出释放最后一个 AS 引用后，旧 AS 的 PTE 引用归还，但 init 的 frame cap 仍持有物理帧；把该帧映射进全新 AS、解除映射并回收成功，验证销毁顺序与帧引用单调归还。
- 新增 Case 5：把 frame 的只读委派能力授给正在读同一映射的 U-mode 读者，随后由 init 对根 frame cap 执行 `SYS_REVOKE`。测试确认撤销后帧仍可写（根 cap 与 PTE 钉住帧）、读者的现存映射不受影响，任务仍可被正常杀死（不是 fault）；证明撤销委派 cap 不会错误拆除已建立并独立持有引用的映射。
- 仅扩展真实 QEMU 验收，没有新增/放宽内核行为；更新串口 marker 与正常负例计数为 `exited=630 faulted=5 killed=9 bad=4`（Case 3 增 1 fault，Case 3/4/5 各增 1 killed），同步 README。
- 验证：`scripts/regression.sh smoke` rc=0，`-smp 1/2/4` 全过 `QEMU_SMOKE_OK harts=[1 2 4]`；`scripts/regression.sh stress` rc=0，`-smp 4` 8/8 `AISTA_STRESS_OK runs=8 harts=4`。证据：`docs/evidence/g1/qemu-smoke-active-as-revoke.log`、`docs/evidence/g1/qemu-stress-active-as-revoke.log`。
- G1 边界仍保持 pending：尚未构造任务迁移与确定性故障注入的定向用例，也未据此宣称整个并发交付完成。

## 2026-12-19 — G7 文档审计（一）：清除 README 中已被实现推翻的限制

- 对照当前代码、最终 smoke 计数与实施日志重写 README 的范围声明：明确 G0 完成但 v1.0 验收未完成；删除“无零拷贝共享/无 SDK/无真实 U-mode 驱动/RPC/共享帧”等已被 G2–G6 增量推翻的旧句子，改列仍然真实存在的边界（单锁、静态对象/内核栈、限定内联 IPC、驱动纵向切片、无 E3/ABI 冻结、G1 仍有任务迁移与系统化故障注入缺口）。
- 将普通结束计数从旧基线 607/2/2/1 更正为当前实跑 630/5/9/4；标明 REQUIREMENTS 的旧行仍是初始快照，不能单独当作最新能力声明。本次仅文档修订，无内核改动；验证采用刚提交 1575834 的 smoke（1/2/4）与 stress（四核 8/8）实跑结果。

## 2026-12-19 — G1 定向故障注入：RECV_REPLY 用户复制失败可重试且不吞调用

- 新增编译期隔离的 `aista_fault_suite`：`SYS_TEST_FAULT=40`、一次性计数器及 `sys_recv_reply` 在复制到用户前的失败钩子仅在 `--cfg aista_fault_suite` 时编入；普通核心里该编号仍返回 `ERR_NOSYS`，生产路径不包含钩子。`kernel/build-standalone.sh` 仅在 `AISTA_FAULT_SUITE=1` 时为测试内核和 init 打开 cfg。
- 新增 `kernel/test-fault.sh`（默认独立产物目录 `target/qemu-fault`，不覆盖普通构建）：使用真实 U-mode `replier` 的 arg=4 分支，先武装一次注入，首次 `SYS_RECV_REPLY` 必须返回 `ERR_FAULT`；随后同一端点、槽与缓冲重试，必须看到原请求，成功安装 Reply 并只回复一次，原阻塞 `SYS_CALL` 校验应答内容并返回。该路径验证 kernel 在注入失败点之前没有出队、没有安装半成品 Reply、没有丢唤醒，失败后可完整重试。
- 验证：`bash kernel/test-fault.sh` rc=0，三个配置均输出专门 marker，`FAULT_SUITE_OK harts=[1 2 4]`，结束计数 `exited=631 faulted=5 killed=9 bad=4`（额外正常退出的 replier）。证据 `docs/evidence/g1/qemu-injected-recv-copy-fault.log`。普通 `bash scripts/regression.sh smoke` 在改动后重新通过 `-smp 1/2/4`，`QEMU_SMOKE_OK harts=[1 2 4]`，证据 `docs/evidence/g1/qemu-smoke-after-fault-suite.log`。
- 范围：这是一个确定的、可重试路径故障注入，不是全 syscall 每阶段的系统化故障注入；G1 尚未覆盖的任务迁移定向用例与更大范围并发验证仍待完成，不宣称 G1 关闭。

## 2026-12-19 — G7 文档审计（二）：R-01…R-29 中期复核

- 重写 `docs/REQUIREMENTS.md`：删除已严重过期且互相矛盾的“无 SDK/无真实驱动/无共享/未开始 G3–G6”初始快照表，改为基于当前提交 `9c95052` 的保守逐项追踪；保留历史链接说明并明确旧快照仅存在于日志，不删除历史。
- 状态没有虚升：没有任何 R 项标为完整最终“满足”；R-16 调度策略分离与 R-25 有依据且已合入的性能优化仍为未实现；R-03/04/06/07/08/14/18/27/28/29 等保留具体缺口。G0 完成；G1/G2 未关闭（G2 核心能力已 E2 实跑）；G3–G6 部分完成；G7 明确未通过。
- 补齐可复现入口 smoke、stress、bench-ipc、UART RX、opt-in fault suite，并区分 E0/E1/E2/E3；本次仅文档，无新代码运行声称。README 链接改为指向已更新追踪表，并删除重复的历史快照免责声明。

## 2026-12-19 — G7 文档审计（三）：设计与 ABI 对照源码更新

- 整篇替换 `docs/MICROKERNEL.md` 的早期 0.3 描述：旧文仍称无共享内存/Reply/能力传递/通知掩码/MMIO/RDTIME、仅 28 个调用且 AS 独占；这些已与当前实现不符。新文对应当前主线 `kernel/`，列静态资源上限、用户帧供给与内核 BSS 的边界、Sv39 帧/AS 引用与代际 shootdown、能力来源戳/撤销/8 类对象与等待状态、1–40 调用号和权限语义、调度/PLIC/UART/服务/SDK，以及未完成的强制迁移/系统化故障注入/性能与 E3/G7 最终验收。
- 对照 `kernel/abi.rs` 核对全部调用号和 RIGHT 位，对照 `kernel/objects.rs` 核对新接口参数及 `TaskState` 实际枚举，删去误列的状态名。明确 `kernel/abi.rs` 是机器可读权威；文档为 2026-12-19 中期摘要，不是逐错误矩阵或 ABI 冻结承诺。没有修改代码或新增测试结果，保留此前实跑证据引用。

## 2026-12-19 — G1 定向任务迁移观测（opt-in）

- 当前调度器无亲和性或显式迁移 syscall；新增 `kernel/users/migrator.rs` 协作式探针：循环 `SYS_HARTID` 与 `SYS_YIELD`，退出状态为实际执行过的物理 hart 位图。仅 `AISTA_MIGRATE_SUITE=1` 时 init 调用 `test_cooperative_task_migration`：启动四个各 yield 20,000 次的独立任务，汇总退出位图，要求覆盖四个物理 hart 且至少两个任务跨 hart。
- `kernel/test-migrate.sh` 默认 `-smp 4` 构建到独立 `target/qemu-migrate`，断言目标 init 语句、all checks passed、AISTA_DONE。普通 smoke 计数未变：`exited=630 faulted=5 killed=9 bad=4`。首版要求每个任务都跨 hart 的断言真实失败（位图为 12、12、2、11），因此没有美化；最终断言只发布可重复观测的聚合性质：同一条件下连续 5 次通过，`MIGRATE_SUITE_OK harts=[4 4 4 4 4]`。证据串口 `docs/evidence/g1/qemu-cooperative-migration-smp4.log`（末次运行，位图为 7、13、2、5），普通回归 `docs/evidence/g1/qemu-smoke-after-migrate-suite.log`（1/2/4 通过）。
- 这是自然调度下实际发生迁入的 E2 观测，不是强制迁移功能、优先级/负载策略或“迁移与危险回收并发”的定向证明；G1 仍不关闭。

## 2026-12-19 — G7 中途独立干净检出全量回归（1155801）

- 将本地已提交仓库克隆到全新 `/tmp/aista-clean-r28`（HEAD `11558010b99c808a013e148c4aec1d6350937999`，不复制工作树产物），在该目录执行 `bash scripts/regression.sh all`，退出码 0。
- 观察：smoke `-smp 1/2/4` 均 `QEMU_SMOKE_OK harts=[1 2 4]`，三配置结束计数均 `630/5/9/4`（含故意负例）；stress 四核 8/8 `AISTA_STRESS_OK runs=8 harts=4`；boot benchmark 记录 7 个墙钟样本 698/688/681/688/692/679/681 ms（含完整 init 工作，仅宿主墙钟趋势），基准脚本改写的是临时克隆内生成文件，未回写基线报告。
- 证据 `docs/evidence/g7/clean-clone-regression-1155801.md` 与压缩原始日志 `clean-clone-regression-1155801.log.gz`。这是中途提交的独立复跑证据，不把 G7 标为通过：UART RX/fault/migrate 不在 `all` 内，且 E3/性能优化/更广并发与最终签收仍缺。

## 2026-12-19 — G7 中途独立干净检出：故障/UART RX/迁移/IPC 基准（0b987da）

- 从本地已提交仓库重新克隆到 `/tmp/aista-clean-r29`，HEAD `0b987da`，不复制工作树或产物；逐项执行 `kernel/test-fault.sh`、`kernel/test-uart-rx.sh`、`kernel/test-migrate.sh`、`scripts/bench-ipc.sh`，退出码全为 0。
- 实测：故障注入 `FAULT_SUITE_OK harts=[1 2 4]`；真实串口 RX `UART_RX_SUITE_OK harts=[1 2 4]`（三配置 payload=`uart-rx:ping\n`，delegated_irq=10）；协作式迁移 `MIGRATE_SUITE_OK harts=[4]`；IPC 基准 `BENCH_IPC_OK harts=[1 2 4] runs=3`（一次干净克隆实跑的基线；不是性能改进）。原始 stdout gz 与摘要已提交到 `docs/evidence/g7/clean-clone-{fault,uart,migrate,ipc}-0b987da.log.gz` / `clean-clone-independent-suites-0b987da.md`。
- 这些套件不在 `regression.sh all` 内，本次是中途验证补齐，不将 G1/G6/G7 标为通过；仍缺 E3、全路径失败/随机并发与有数据支撑且合入的优化。

## 2026-12-19 — 阶段性验收审计报告（不签收）

- 新增 `docs/RELEASE_AUDIT.md`：以 `b506e8a` 为基线，汇总架构与交付边界、已实现机制、干净克隆实跑证据、G1/G3/G5/G6/G7 尚未满足的硬缺口与复现入口；结论明确“机制纵向切片通过、完整 v1.0 未签收”。没有把文档提交当作新测试运行。
- 核对本地 git 状态干净、共 40 个本地提交、主线内核/U-mode 共约 7893 行；未推送远端，未改 KokoraCore。

## 2026-12-19 — G1 伪随机系统调用风暴发现并修复 YIELD 返回契约

- 新增 opt-in `kernel/users/chaos.rs` 与 `kernel/test-random.sh`（`AISTA_RANDOM_SUITE=1`，独立 `target/qemu-random`）：四个无能力任务各进行 4096 次 LCG 伪随机操作，随机选择 YIELD、只读 HARTID/RDTIME、100..599 未定义调用号（随机参数必须 `ERR_NOSYS`）、随机无效通知/映射/删除句柄（必须负错误、不得阻塞）。这是确定性伪随机系统调用/参数风暴的一个受限方向，不是全合法状态机 fuzz。
- 初次实跑真实失败：四个任务均以 11 退出，即 `SYS_YIELD` 返回非 0。源码审计发现 `sys_yield` 将状态置 Ready 并返回 0，但 `trap_handler` 只对 Running 任务写回结果；YIELD 没有阻塞唤醒路径，因此恢复后寄存器 a0 仍是调用前参数。修复 `kernel/main.rs` trap 返回路径：对同步 syscall 后仍为 Ready 的任务同样写 `frame.regs[10]=result`，并清除该 hart 当前任务；不改变阻塞/唤醒路径。
- 修复后 `QEMU_SMP_LIST='1 2 4' bash kernel/test-random.sh` rc=0，`RANDOM_SUITE_OK harts=[1 2 4]`；普通 `scripts/regression.sh smoke` rc=0，`QEMU_SMOKE_OK harts=[1 2 4]`，计数保持 `630/5/9/4`。证据 `docs/evidence/g1/qemu-random-syscall-storm-smp4.log` 与 `qemu-smoke-after-yield-return-fix.log`。G1 仍未关闭：随机风暴没有随机化合法能力/IPC/映射变更，也没有长期属性/ABA 模型验证。

- 修复后另从全新克隆 `/tmp/aista-clean-r31`（HEAD 7c101b5）执行 `bash scripts/regression.sh all`，退出码 0：smoke 1/2/4 `QEMU_SMOKE_OK` 且计数不变；stress 8/8 四核通过；boot 基准 `min=667 median=676 mean=676 max=690` ms（含 init、宿主墙钟）。证据 `docs/evidence/g7/clean-clone-regression-7c101b5.md` 与 `.log.gz`。

### 合法能力槽复用探测与 R-11 缺口确认

- 扩展 opt-in 随机套件：`kernel/users/cap_churn.rs` 两个任务各仅获 `RIGHT_ALLOC_IPC` authority，执行 1024 次 `SYS_ENDPOINT` → 错误类型 `SYS_NOTIFY_SIGNAL` 拒绝 → `SYS_CAP_DELETE` → 旧数值 `SYS_NOTIFY_SIGNAL/CAP_DELETE` 拒绝 → 再次创建。初版错误地断言新手柄数值必须不同于旧值而真实失败，且曾错误假设句柄不能为 0；核对 `cap_alloc_locked` 尾部 `slot as isize`、`cap_alloc_at_locked` 对显式目的槽的支持及 `Cap` 字段后确认：**句柄只是槽索引，槽复用后旧数值句柄与新手柄相同**。因此不能宣称该测试验证了对外 ABA 世代防护。
- 最终测试只验证合法的创建/删除/错误类型/已删除拒绝/复用循环可推进；两任务×1024 轮，`QEMU_SMP_LIST='1 2 4' bash kernel/test-random.sh` rc=0，`RANDOM_SUITE_OK harts=[1 2 4]`，四核计数 `exited=636 faulted=5 killed=9 bad=4`。证据更新到 `docs/evidence/g1/qemu-random-syscall-storm-smp4.log`（同时含 pseudorandom storm 与 churn 两个 marker）。
- 结论：R-10/R-11 不能继续称完整“已实现/待强化”；已把 R-11 改为“部分/存在契约缺口”，R-10 改为部分，设计文档说明内部世代 vs 外部槽号的区别。完整修复需要将代次编码进受控句柄或显式 token、改所有 syscall/内核验收/旧调用方并加入旧代次拒绝用例；本轮没有做此 ABI 级重构，是最终交付前明确的开放项。

### Round 33：最新基线完整复跑与发布审计同步

- 在 `28c0192` 上执行 `bash scripts/regression.sh all`，退出码 0；普通 smoke 覆盖 `-smp 1/2/4`，stress 8/8 轮均 `OK: -smp 4 online=4 harts_used=4`。同次 boot 基准：7 样本 676,679,679,694,670,678,708 ms；min670 median679 mean683 max708（含 init 的 QEMU 进程墙钟，不是硬件结论）。保存 `docs/evidence/g7/regression-28c0192.md`、原始 `.log.gz`，并更新 `docs/evidence/perf/boot-baseline.md`（由回归脚本自动写入）。
- `docs/RELEASE_AUDIT.md` 基线从旧 `b506e8a` 更新到 `28c0192`；补充本次工作树回归证据、YIELD 修复证据引用、R-11 外部句柄缺口以及故障注入/随机测试的准确边界。结论仍为“机制纵向切片/发布候选，不是完整 v1.0”，不签收 G1/G3–G7。

### Round 34：随机与合法槽复用套件重复稳定性

- 在 `28c0192`（无内核改动）连续三次执行默认 `bash kernel/test-random.sh`（`QEMU_SMP_LIST="4 4"`），三次均 rc=0，输出 `OK: deterministic-random -smp 4` 与 `RANDOM_SUITE_OK harts=[4 4]`；每次均包含伪随机参数风暴和两任务各 1024 轮合法 cap 创建/删除复用。
- [第三次日志](evidence/g1/random-repeat-28c0192-run3.log.gz)已保存。重复通过是有限有界测试的稳定性证据，不替代 R-11 代次句柄的契约修复，也不证明无所有竞态/ABA。未修改代码，不推送。

### Round 35：稳定世代句柄修复契约提议（未实现）

- 新增 `docs/adr/0020-generation-tagged-handles.md`，明确 64 位受控句柄需绑定槽标签与对象 generation、系统调用集中解码、删除递增标签、接收迁移生成新标签、grant 返回通道与旧值不得自动升级；列出同槽删除复用/跨任务传递/SMP 并发旧句柄等必需负例。R-11 行链接该提议。
- 本提交只做设计，不改 ABI、不提升 R-10/R-11 状态。实现仍需全量 syscall/SDK/init/验收迁移与实际 QEMU 通过。

### Round 36：世代标签句柄核心实现（QEMU 实跑）

- 用户明确调整验收范围：v1.0 仅要求 QEMU 内完整实现，裸机归入 2.0，并授权推送。本轮真正实现 ADR-0020 的核心而非只写提案：`kernel/abi.rs` 加 `SYS_CAP_RESOLVE=41`；`objects.rs` 的 `encode_handle/decode_handle` 将 per-task slot stamp 编到 bits16..47，低8位槽、bits8..15保留为0；所有创建返回标签，`CAP_DELETE/DERIVE/REVOKE/CAP_GRANT` 源、`REPLY`、`FRAME_DONATE` 使用解码槽，阻塞 RECV_REPLY 返回标签。删除/移动/消耗后 bump stamp 让旧标签失效。
- 任务索引复用会从 `CAP_STAMPS[slot]` 清空该新 TCB 行，避免旧任务 stamps 使新任务的首次安装裸槽失效。兼容策略：裸槽号仅 stamp==1 时接受；槽复用后必须持有新标签或由本任务显式 `SYS_CAP_RESOLVE(slot)` 获取新标签，旧标签不能被解析复活。实际调试依次修正：任务 stamp 未重置导致 waiter 裸0拒绝、阻塞 RECV_REPLY 直投把编码误当槽、`sys_reply` 消费仍传 tag 导致重放没失效、`FRAME_DONATE` 仍以 tag 索引、RESOLVE 错把裸槽当句柄解码。
- `cap_churn.rs` 增强：每轮旧标签与新创建标签不同；旧带标签信号/删除在复用后都 BADF；旧裸槽也 BADF；RESOLVE 返回新标签，删除新标签成功后重放 BADF。`QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` rc=0：`RANDOM_SUITE_OK harts=[1 2 4]`；`bash scripts/regression.sh all` rc=0：smoke -smp1/2/4、stress8/8、boot 7样本。证据保存 `docs/evidence/g1/qemu-random-tagged-handles-smp4.log`。旧 `qemu-random-syscall-storm-smp4.log` 保留为修复前缺口证据。
- 状态更新：ADR-0020 标为核心已实现；R-10/R-11 更新为核心已实现（QEMU），保留明确限制——旧首次安装裸槽兼容和 `SYS_CAP_SEND`/SDK 的 u16 原始槽数组尚未迁移为带标签传递。不能宣称全部兼容接口已完成。

### Round 37：带标签能力传递迁移与实跑（a694e1f 后）

- `kernel/abi.rs` 新增 `SYS_CAP_SEND_TAGGED=42`（u64 小端标签句柄数组）。`objects.rs` 提取 `finish_send_caps` 作为校验/移动/入队唯一原子尾段：tagged 路径先 `decode_handle` 每个源（原子检查全部句柄后再移动），legacy `SYS_CAP_SEND` 对 u16 源也限定 `stamp==1`，避免复用后旧裸槽移动新能力。保留旧签名供旧 ABI 首次安装兼容。
- SDK `Cap::send_to` 改发 u64 标签并使用 42；`Receiver::receive_cap` 在 `SYS_RECV_CAPS` 成功后调用 `SYS_CAP_RESOLVE(destination)`，不再 `Cap::from_raw(slot)` 伪造世代。完整初始化测试的合法能力传递改走 tagged 接口；SDK blob/KV 服务实跑覆盖迁移后的 send_to/receive_cap。
- `cap_churn.rs` 增加转移矩阵：每任务槽位耗尽复用后，旧标签和旧 u16 均 BADF 且当前能力保持可解析；第二代的 payload 经 tagged 发送成功并消耗源槽；在复用目的槽接收后重新安装为新标签，旧源标签与新标签不同且重放旧标签 BADF，重装句柄可删除。错误退出码33..47定位各断言。
- 验证：`QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` rc0 `RANDOM_SUITE_OK harts=[1 2 4]`；`bash scripts/regression.sh all` rc0（smoke -smp1/2/4、stress8/8、boot 7样本）。证据 `docs/evidence/g1/qemu-random-tagged-transfer-smp4.log`。ADR-0020/R-10/R-11/MICROKERNEL/README同步。

### Round 38：只读观察系统调用旁路全局锁并做同基准前后对照

- 先以 `BENCH_RUNS=3 bash scripts/bench-ipc.sh` 测改动前基线并保留 `docs/evidence/perf/ipc-before-fastpath.md`。`SYS_HARTID`/`SYS_RDTIME` 只读取调用 hart 或单调时间 CSR，不修改共享内核对象；`trap_handler` 对这两个 U-mode ecall 直接完成并推进 `sepc`，不取得全局对象锁。其余系统调用、定时/IPI 抢占和杀死观察路径未变。
- 改动后复测 `docs/evidence/perf/ipc-after-fastpath.md`：空心调用中位 1 hart 774→412 ns/op、2 hart 823→360、4 hart 1395→402（各 3 次，QEMU 虚拟时基，只对本次对照成立）。4 hart 的只读调用不再比单核更慢，但通知、RPC 等共享路径仍经全局锁，未做或未宣称全面可扩展性/硬件验证。
- `QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` rc=0；`bash scripts/regression.sh all` rc=0（smoke 1/2/4、stress 8/8、boot 7 样本）。总结 `docs/evidence/perf/ipc-fastpath.md`；R-25 记录为 QEMU 专项已验证并保留剩余瓶颈。

### Round 39：发布审计同步至 7b5b8cc，明确 QEMU 已完成边界与未签收缺口

- 以最新 `main` `7b5b8cc` 刷新 `docs/RELEASE_AUDIT.md` 和需求门禁表：撤销过时的“未推送、R-10/R-11 无代次、无性能收益优化”表述；记录 64 位标签句柄、`SYS_CAP_SEND_TAGGED=42`、SDK 迁移和只读快路径的实际状态。
- 当前证据：`bash scripts/regression.sh all` rc=0（smoke 1/2/4、stress 8/8、boot 7 样本）；`QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` rc=0，原始输出保存于 `docs/evidence/g7/random-7b5b8cc.out`，回归日志保存于 `docs/evidence/g7/regression-7b5b8cc.log.gz`。此前独立干净克隆的专项/回归证据保持历史基线标注，不伪装成本次结果。
- 结论不升级为完整 v1.0：G3 仍是用户页帧供给而非全部内核对象可替换分配；G6 只读调用优化不证明共享 IPC 可扩展；R-16 调度策略接口未实现，G1 强制迁移/全路径故障注入与 ABI 状态机/漂移契约仍未收口。真实硬件 E3 归 2.0，不阻塞本范围但也不得声称已验证。

### Round 40：ABI 调用表与实现的最终一致性核对

- 逐项对照 `kernel/abi.rs` 与 `kernel/objects.rs::sys_dispatch`，补齐 `docs/MICROKERNEL.md` §4 缺失的 41 `CAP_RESOLVE`、42 `CAP_SEND_TAGGED`；修正旧表把能力返回称为裸槽号的过时描述，明确 64 位标签句柄、`CAP_GRANT`/`RECV_REPLY`/`RECV_CAPS` 的目的裸槽与返回当前标签、legacy `CAP_SEND` 仅首次安装、`TEST_FAULT` 参数，以及 `UNMAP` 同步危险回收/可失败和 `FRAME_DONATE` 条件。
- 本次为文档/契约核对，不改变内核代码；未将其写成新的 QEMU 运行或完整错误矩阵。R-27 仍为部分（逐错误×逐调用状态矩阵、ABI 漂移机器检查缺失）。

### 扩展 Round 40：可切换调度策略机制（RoundRobin / FixedPriority）

- 用户要求继续一次性完成 v1.0；先以用户明确指令恢复持续目标并扩大目标轮数。实现最小 R-16 策略分离：`kernel/abi.rs` 新增 `SYS_SCHED_POLICY=43` 与 `SYS_TASK_PRIORITY=44`；Task 增 `priority: u8`（EMPTY_TASK 清零，init=7）。`kernel/main.rs` 将就绪选取拆为独立 `SCHEDULER_POLICY`：默认 RoundRobin 保持原选择；FixedPriority 每 hart 选择最大权重、平手沿用轮转游标。优先级不授予权限，新模式不是跨 hart 全局屏障。
- `objects.rs` 的 43 要求携带 `RIGHT_ALLOC_TASK` 的 authority、mode 仅 0/1；44 要求目标 TCB 当前带标签能力及 TCTL，priority 仅 0..=7，Dead/无效拒绝。新增 `kernel/users/sched_worker.rs` 探针/guard；init 新验收设 low=0、三个 guard=4、high=5，在固定优先级下等待高任务通知后，低任务仍未运行（POLL=AGAIN）；低任务随后完成并返回通知，最终恢复 RoundRobin。首次 -smp2 失败是空闲 hart 同时公平运行低权重任务，证明测试需占位而非可忽略的真实 SMP 现象；加入三 guard 后 -smp1/2/4 全部 `init: all checks passed`、`QEMU_SMOKE_OK harts=[1 2 4]`。
- 新增三个正常退出 guard 使普通验收计数由 exited=630 变为 exited=635（faulted=5/killed=9/bad=4 均为预期负例），更新 `kernel/test-qemu.sh`、README、REQUIREMENTS 当前数值；未改历史日志。R-16 更新为 QEMU 最小机制已实现，保留内核接口而非用户态可下载策略、无实时/公平性证明的限制。

### 扩展 Round 41：ABI 调用表机器漂移检查

- 新增 `scripts/check-abi.py`：解析 `kernel/abi.rs` 的 `SYS_*` 编号、`docs/MICROKERNEL.md` §4 调用表以及 `kernel/objects.rs`/`main.rs` 的 `SYS_* =>` 分派（含 `SYS_TEST_FAULT if ... =>` 条件臂）；核对两边符号/编号完全一致、无重复编号且每个常量确有分派入口。首次实跑发现正则未识别带 `if` 的测试专用臂，修正后通过。集成 `scripts/regression.sh` 所有模式在构建前运行，ABI 漂移将非零退出阻止后续验收。
- 实际输出 `ABI_CHECK_OK syscalls=43 numbers=1..44 dispatch=43 errors=not-checked`；`bash scripts/regression.sh smoke` rc=0，`-smp 1/2/4` 全过，保存 `docs/evidence/g7/abi-drift-check.log`。R-28 更新为“部分（调用表机器检查）”，R-27/审计明确该检查不覆盖错误值、结构偏移或参数×错误语义矩阵，完整 v1.0 仍未签收。

### 扩展 Round 42：对象生命周期与线性化边界表（R-14 部分收口）

- 基于 `kernel/objects.rs` 实际 `TaskState`（Unused/Created/Ready/Running/BlockedSend/Recv/Notify/Wait/Reply/Dead）、`Reply` 标志、`finish_task_locked`、对象创建/移动/撤销入口，在 `docs/MICROKERNEL.md` §3.1 补 Task、Capability/槽、Endpoint/Reply、Notification、AS、Frame/MMIO 的状态/所有权、合法转移、线性化和回收可观察失效表。明确除两个只读快路径外状态在全局锁提交，持能力引用不等于永久对象使用权；TLB 抢在危险回收前同步。
- REQUIREMENTS R-14 改为“部分（状态表已补）”；RELEASE_AUDIT §3 增证据、§4 承认无时序图/弱内存/形式化或模型检查。未改内核代码/ABI，本次为审计文档增量，不宣称 G1 或 v1.0 已完成。

### 扩展 Round 43：错误码数值入机器漂移检查

- `docs/MICROKERNEL.md` §4.1 增 9 个负错误返回值表并声明它不描述各调用的错误集合/优先级；`scripts/check-abi.py` 解析 `kernel/abi.rs` 的 `ERR_*: isize` 与文档表，要求两边符号与数值完全相等。实跑 `ABI_CHECK_OK syscalls=43 numbers=1..44 dispatch=43 errors=9`。R-28/审计/README 更新覆盖边界：参数错误组合与失败状态仍非自动核对项。

### 扩展 Round 53：固定池只读占用快照

- ABI 新增 `SYS_ACCOUNTING=45`：所有参数必须零，否则 INVAL；持全局锁读取 TASKS/ENDPOINTS/NOTIFICATIONS/ADDRESS_SPACES/ARENA/PAGE_IS_FRAME 占用，小端字节打包 tasks,endpoints,notifications,spaces,frames,arena,0,0。SDK 增 `accounting_snapshot()`。`kernel/users/init.rs::test_accounting_observation` 校验字段上界/实际下界、无效保留参数及重复读取相等；首次断言误要求至少一页当前用户帧，实际初始化早期 arena25 页但活跃用户帧0，修正为允许0并保留 frames<=arena。`-smp1/2/4` smoke通过，`ABI_CHECK_OK syscalls=44 numbers=1..45 dispatch=44 errors=9`。
- 记录为 R-06 可观察性增量，不是统一分配器：对象表/内核栈/消息槽仍静态，未覆盖全部内存或提供配额。更新 ABI 文档/计数与 REQUIREMENTS/RELEASE_AUDIT。

### 扩展 Round 54：占用快照合入后的全套复验

- 在 `2af1ab9` 上实跑 `bash kernel/test-random.sh` rc=0（`RANDOM_SUITE_OK harts=[4 4]`）与 `bash scripts/regression.sh all` rc=0（smoke 含 ABI 检查、8 轮四核 stress、启动基准）。保存 `docs/evidence/g7/random-2af1ab9.out`、`docs/evidence/g7/regression-2af1ab9.log.gz`。仅测试证据与日志更新，不改变剩余门槛或签收状态。

### 继续轮次：独立 RPC 对的并行可扩展性基线

- 用户追问后恢复实际开发，直接读取任务书 G3–G7。先补 G6 第1步缺失的独立工作并行测量：新增仅基准构建使用的 `kernel/users/bench_parallel.rs`。每对为独立端点上的 U-mode 客户端与服务端，128 次同步 call/reply；分别用 1 对与 4 对（2/8 个任务）运行，每个客户端等待自己的 go 位，init 用 WAIT_MASK 累积 ready 位后释放共享起跑门，记录起跑至所有客户端/服务端退出的 QEMU 虚拟 ticks 与聚合 calls/sec。没有绑定 hart，明确输出每个客户端观测到的 caller/reply hart 位图，结果不能解释为纯硬件并行效率。
- `aista_sdk.rs` 增 `Notification::wait_mask`，直接封装 `SYS_NOTIFY_WAIT_MASK`，只消费指定掩码；保留旧 `wait` 语义，不更改 ABI。新增高吞吐基准输出在基准构建门控。`scripts/bench-ipc.sh` 报告加入并行行及协议说明，原有默认报告路径未被覆盖，本次结果写 `docs/evidence/perf/ipc-parallel-baseline.md`。
- 三次运行聚合吞吐（calls/sec；1对/4对）：`-smp1` 18194/18636、17700/19556、17202/18050（中位 17700/18636，约1.05×）；`-smp2` 17822/21283、16371/21171、17927/21135（中位 17822/21171，约1.19×）；`-smp4` 16786/18528、14922/16066、17362/20185（中位 16786/18528，约1.10×）。四对工作量是单对4×，但聚合吞吐近平台，未出现接近线性扩展；观测 caller/reply 位图在多核运行中覆盖 3 或15（所有 hart），说明任务真实跨核迁移。此结果支持“共享 IPC/RPC 路径存在全局串行化/迁移成本”的定位假设，但不把它单独当因果证明；尚未实现其后的细粒度锁优化，G6 不签收。
- 验证：临时报告 `BENCH_RUNS=3 BENCH_HARTS="1 2 4" BENCH_REPORT=/tmp/... bash scripts/bench-ipc.sh` rc=0；随后发现并修复普通构建调用仅基准函数未加 cfg 的编译错误，最终 `bash scripts/regression.sh smoke` rc=0、`ABI_CHECK_OK syscalls=44 numbers=1..45 dispatch=44 errors=9`、`QEMU_SMOKE_OK harts=[1 2 4]`。


## 2026-12-29 — v1.0.0 完整内核开发与全量签收（`feat/complete-v1-kernel`）

本轮基于 `main` (`dda23fb`) 在固定 Rust 1.85.1 (`riscv64gc-unknown-none-elf`) 与 xPack QEMU 9.2.4 环境下，一次性补齐全部 G1–G7 缺口并完成全量实跑验证：

1. **架构 HAL 拆分、对象模块化与代码审计修复（`e6048cc`，R-03/R-04）**：
   - 新增 `kernel/arch/{mod.rs,riscv64/{mod,mmu,plic,sbi,trap}.rs}` 与 `kernel/sync.rs`（自旋时服务 TLB shootdown 的 `TicketLock`、64B 对齐 `PerHartRwLock`），将单体 `kernel/objects.rs` 拆分为 `kernel/objects/{mod,capability,ipc,notify,space,task,untyped,syscall}.rs`。
   - 修复审计发现的 8 项真实缺陷：页表分配回滚清零父 PTE、空 L0/L1 页表摘除并在 shootdown 后由 `finish_reclaimed_pts` 归还、`copy_from_user`/`copy_to_user`/`copy_from_user_to_pa` 逐页校验、严格 W^X、AS 销毁前检查并切回内核 `satp`、MMIO PTE 不减帧引用、禁止删除 task 0 根 authority、`RECV_REPLY`/`CALL` 精确槽位安装与死锁检测纳入 `BlockedReply`。
2. **细粒度锁拆分、并发 IPC/通知快路径、同核直交 Handoff 与 WFI 空闲（`6444397`，G6 / ADR-0021）**：
   - 全局单锁升级为 `KERNEL_RW: PerHartRwLock` + 每对象独立 `TicketLock`（`EP_LOCKS`/`NOTIFY_LOCKS`/`REPLY_LOCKS`）+ 原子 `REPLY_USED_MASK` + `SCHED_LOCK` + `HART_READY_MASK` + `WFI_IDLE_MASK`；高频 IPC/通知/YIELD/LOG/抢占全部走读锁并发快路径，`CALL` 支持同核直接 handoff，空闲核进入低竞争 `wfi` 休眠。
   - 同机同 QEMU 9.2.4 实测（`ipc-before-v1-scalability.txt` → `ipc-after-v1-scalability.md`）：`-smp 4` `call_reply` 中位延迟 1,116→245 ticks（4.56×），4 对并行吞吐 8,867→46,529 calls/s（峰值 51,858，5.25×）。
3. **Untyped 物理内存重类型、全量记账、U-mode 内存服务与 32 KiB 零拷贝共享环（`acb727d`，G3 / ADR-0022）**：
   - 冻结 `ABI_VERSION = 0x0001_0000`，新增 `SYS_UNTYPED_CREATE=46`、`SYS_UNTYPED_RETYPE=47`（支持 Frame/AS/Untyped 与 slab 承载的 Endpoint/Notification 及其撤销回收）及 `SYS_ACCOUNTING_INFO=48`（128B `AccountingInfo`）。
   - SDK 新增 `sdk::untyped`、`sdk::ring`（无锁 SPSC 1 控制页 + 4 数据页 + 通知门铃）与 `accounting_info()`；新增 `mem_service.rs` 配额服务与 `ring_service.rs`/`ring_client.rs` 跨独立 AS 32 KiB 零拷贝流式传输校验。
4. **Hart 亲和性、强制 IPI 迁移、6 点确定性故障注入与 4 核合法变更 SMP Fuzzer（`d5c777d`，G1）**：
   - 新增 `SYS_TASK_AFFINITY=49`，目标运行在被禁核时立即发送 IPI 强制迁移；在 `test-migrate.sh` 中实跑 4 核强制 hart 1→2→3 迁移并发 `PROTECT`/`UNMAP` 同步 TLB shootdown。
   - 扩展 `aista_fault_suite` 至 6 个确定性故障注入点（`RECV_REPLY`/`RECV_CAPS`/`REPLY`/`NOTIFY_WAIT_MASK`/`MAP` PT OOM/`CALL`）并校验零内存泄漏；新增 `fuzz_worker.rs`（4 核×256 轮合法+非法混合对象/映射/撤销/IPC 并发变更，结束后 `AccountingInfo` 精确归零）。
5. **受控 DMA、纯 U-mode VirtIO-BLK 块设备驱动、纯 U-mode ELF64 加载器、服务注册表与持久 UART 服务（`7522a4a`，G4/G5 / ADR-0023）**：
   - 新增受 `RIGHT_DMA` 门控的 `SYS_FRAME_DMA_ADDR=50`；新增纯 U-mode `virtio_blk_driver.rs` + `kernel/test-virtio.sh`，在 S-mode 零 VirtIO 代码前提下完成真实 512B 块设备 DMA 写读校验与委托 PLIC 中断确认（`-smp 1/2/4`）。
   - 新增纯 U-mode `elf_loader.rs` + `kernel/user-elf.ld` + `elf_demo.rs`（含 4 KiB `.bss`）、`registry_service.rs`、持久 `uart_service.rs` 与无特权 `service_client.rs`。
6. **G7 发布收口、零告警清理与最终全量实跑验证**：
   - 新增 [ABI_MATRIX.md](ABI_MATRIX.md)、[UNSAFE_AUDIT.md](UNSAFE_AUDIT.md)、ADR-0021..0023；升级 `scripts/check-abi.py` 机器校验 49 调用/9 错误/22 权限/`ABI_VERSION`/`ACCOUNTING_INFO_SIZE == 128`；同步 `MICROKERNEL.md`（含 Mermaid 状态机图）、`SDK_GUIDE.md`、`REQUIREMENTS.md`、`RELEASE_AUDIT.md`、`README.md`。
   - 全部套件在最终代码树上顺序复跑 **全部退出码 0、0 编译告警**（详见 `docs/evidence/g7/v1-final-verification.md`）：
     - `scripts/check-abi.py`：`ABI_CHECK_OK version=0x0001_0000 syscalls=49 numbers=1..50 dispatch=49 errors=9 rights=22`
     - `scripts/regression.sh all`：`QEMU_SMOKE_OK harts=[1 2 4]`（`exited=643 faulted=5 killed=9 bad=4`）、`AISTA_STRESS_OK runs=8 harts=4`、boot 中位 `1559 ms`
     - `kernel/test-fault.sh` (`1 2 4`)：`FAULT_SUITE_OK harts=[1 2 4]`
     - `kernel/test-migrate.sh` (`4 4`)：`MIGRATE_SUITE_OK harts=[4 4]`
     - `kernel/test-random.sh` (`1 2 4`)：`RANDOM_SUITE_OK harts=[1 2 4]`
     - `kernel/test-uart-rx.sh` (`1 2 4`)：`UART_RX_SUITE_OK harts=[1 2 4]`
     - `kernel/test-virtio.sh` (`1 2 4`)：`VIRTIO_SUITE_OK harts=[1 2 4]`
     - `scripts/bench-ipc.sh` (`1 2 4`, 3 runs, `docs/evidence/perf/ipc-v1-final.md`)：`BENCH_IPC_OK harts=[1 2 4] runs=3`；4 核 4 对并行吞吐中位 37,403 calls/s（峰值 41,476，较单锁基线 8,867 提升 4.22×，`1→2→4` 核单调正向扩展 24.4k→28.8k→37.4k）
     - `cargo test --offline --features std --lib`：`6 passed; 0 failed`（E1 历史模型）
   - 结论：QEMU v1.0.0 G0–G7 全部签收；真实物理开发板 E3 与机械化形式证明留待 v2.0。
