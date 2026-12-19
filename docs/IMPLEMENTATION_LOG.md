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
- 统一入口 `scripts/regression.sh {smoke|stress|bench|all}`；G1 起 `stress` 将由 `kernel/test-stress.sh` 提供真实 SMP/随机/耗尽压力，当前为基线重复回归过渡。

### G1 续作入口
- 代码阅读顺序：`kernel/memory.rs`（AS 根页表、映射/解除保护、帧回收、AS 回收）→ `kernel/objects.rs`（`STATE` 锁、能力/对象状态、END/PORT/NOTIFY、系统调用分发）→ `kernel/main.rs`（每 hart trap、IPI、调度、TLB 刷新路径）。
- 首要缺口：跨 hart TLB shootdown；需要可阻塞全 hart 的请求/确认协议与内存序，确保危险回收/覆写前完成刷新。
