# aistaCore

aistaCore 现在包含一个**可在 QEMU RISC-V 64 `virt` 上真实启动的 SMP Rust 微内核原型**。它在 S-mode 管理 Sv39 独立地址空间、任务、陷阱、能力端点 IPC 以及最多 4 个 hart 的启动与调度，在 U-mode 运行三个不链接 libstd/libc 的用户镜像：验收程序 `init`、回显服务 `echo` 和故障探针 `probe`。

> 这是一个多核（SMP，最多 4 个 hart）、协作式、固定资源上限的教学/原型内核，不是 Linux/POSIX 兼容内核，也未经过形式化验证。多核启动由 S-mode 内核通过 SBI HSM 完成：每个 hart 有独立陷阱栈，内核共享状态由一把粗粒度自旋锁保护，任务在 U-mode 执行时锁已释放，因此可以真正并行运行。没有定时器抢占、IPI 或细粒度对象锁。详细设计与限制见 [docs/MICROKERNEL.md](docs/MICROKERNEL.md)。

## 快速开始

依赖：`rustc` 及 `riscv64gc-unknown-none-elf` 目标库（`rustup target add riscv64gc-unknown-none-elf`）、`ld.lld`、`riscv64-linux-gnu-objcopy`、`qemu-system-riscv64`。不需要 Cargo 或 crates.io 依赖。

```sh
# 使用已安装 riscv64gc-unknown-none-elf 目标库的 rustc（该库随 rustup 目标安装）
# 编译内核、ABI 与三个用户镜像到 target/qemu/
kernel/build-standalone.sh

# 一键在 QEMU 上依次以 -smp 1、2、4 启动，并对串口输出做断言
kernel/test-qemu.sh

# 只验证指定核数（1..4）
QEMU_SMP_LIST="4" kernel/test-qemu.sh

# 可选：使用独立的 RV64 无标准库 rustc/sysroot
# RUSTC=/path/to/rustc AISTA_NONE_SYSROOT=/path/to/sysroot kernel/test-qemu.sh
# 本工作区交付实测命令（本地预置的 1.85.1 编译器，自动匹配本地 sysroot）：
# RUSTC=/tmp/aista-rust-1.85.1-x86/tool/bin/rustc kernel/test-qemu.sh
```

本工作区已用 rustc 1.85.1、QEMU 8.2.2 / OpenSBI 1.3 在 `-smp 1/2/4` 下实测通过；`AISTA_NONE_SYSROOT` 也可指向任意含 `lib/rustlib/riscv64gc-unknown-none-elf/lib` 的 sysroot。`kernel/test-qemu.sh` 退出码 0 且尾部出现 `QEMU_SMOKE_OK harts=[1 2 4]` 即表示验收通过。`-smp 4` 的串口核心内容如下：

```text
aistaCore: QEMU RV64 microkernel (SMP)
aista: harts online=4
init: user mode online
init: running on hart 0
init: capability rights enforced
init: invalid pointers rejected
aista: fault task=1 cause=13 stval=0x80200000 pc=0x4000004e hart=1
aista: fault task=2 cause=15 stval=0x40000000 pc=0x4000007e hart=2
echo: first reply sent on hart 1
init: echo reply 0 verified
init: echo reply 1 verified
init: echo reply 2 verified
init: echo replies verified
echo: shutdown received
init: all checks passed
aista: exit task=3 code=0
aista: exit task=0 code=0
AISTA_DONE exited=2 faulted=2 status=0 harts_used=4
```

不同运行中 hart 分配、日志先后顺序和 `harts_used`（可能是 3 或 4）可以变化；脚本断言在线 hart 数为请求的核数，并在 `-smp ≥ 2` 时要求至少 2 个 hart 真正执行过用户任务。

## 微内核已实现的内容

- **SMP 启动**：引导 hart 在 `_start` 清零 `.bss`、装载 `init`，再通过 SBI HSM `hart_start` 拉起其余 hart；每个 hart 有独立 16 KiB 陷阱栈、`sscratch` 和当前任务槽。`kmain` 等待所有成功启动的 hart 上线后释放统一启动屏障，各 hart 从全局就绪队列领取任务并进入 U-mode。不存在的 hart 会被 HSM 拒绝并跳过。
- **地址空间**：每任务独立 Sv39 根页表；S-mode 仅能看到 1 GiB RAM 恒等叶；用户代码映射 U/R/X、用户栈映射 U/R/W；内核对所有用户指针做显式页表遍历与权限检查，数据逐字节复制。
- **陷阱**：每个 hart 用自己的陷阱栈，入口由栈地址恢复 hart 索引，完整保存/恢复通用寄存器与 `sepc/sstatus/scause/stval`；`ecall` 是唯一 U→S 入口；用户态缺页只终止当前任务，其他任务继续；S-mode 异常视为内核缺陷。
- **调度与任务**：固定 4 个任务槽，非抢占全局轮转；`yield`、阻塞收发、退出和故障是调度点。单个 `KERNEL_LOCK` 原子自旋锁保护任务表、端点表、页帧池与每 hart 调度状态，进入 U-mode 前释放，所以用户任务可跨 hart 并行执行；没有 Ready/Running 任务时，最后一个持锁 hart 汇总 `AISTA_DEADLOCK` 或 `AISTA_DONE … harts_used=N` 并经 SBI 关机。
- **能力与 IPC**：8 个端点；每任务 8 格能力表；`RIGHT_SEND`/`RIGHT_RECV` 可降权派生、不可放大；32 字节复制消息；邮箱、阻塞发送者 FIFO 提升、阻塞接收唤醒；`SYS_NB_RECV` 非阻塞查询。
- **验收**：`init` 验证反向权限被拒、非法收发缓冲区被拒、三个端到端 echo 往返、两个探针分别触发加载/存储缺页且不拖垮服务，最后经 SBI 正常关机。

设计文档：[docs/MICROKERNEL.md](docs/MICROKERNEL.md)。代码在 [kernel/](kernel/)：`main.rs`（内核）、`abi.rs`（ABI）、`users/{init,echo,probe}.rs`（用户镜像）、`build-standalone.sh` 与 `test-qemu.sh`。系统调用 `SYS_HARTID`（号 10）返回调用任务当前所在物理 hart 号，供用户态观测多核调度。

## 目录

| 路径 | 内容 |
|---|---|
| `kernel/` | RV64 裸机微内核、ABI、用户镜像、链接脚本、构建与 QEMU 测试脚本 |
| `docs/MICROKERNEL.md` | 微内核设计与实现说明 |
| `src/`, `Cargo.toml`, `docs/DESIGN.md` | 原有的宿主内 Rust 消息端点状态机库及其文档；与 `kernel/` 独立，仍可作为库组件使用 |
| `docs/KOKORA_AUDIT.md`, `docs/kokora/` | 对 KokoraCore ABI 提案与现有源码的对照记录，作为历史参考保留 |

## 原有宿主端点库（0.1）

`src/` 中的库是有界的 Rust 消息端点状态机，可作为宿主内内核服务组件；它不包含 CPU 调度、分页或系统调用 ABI。其原有验证命令仍从仓库根目录运行：

```sh
cargo test --offline --features std --lib
cargo clippy --offline --all-targets --all-features -- -D warnings
cargo check --offline --no-default-features
```

该库的测试不等价于 `kernel/` 的裸机隔离测试；裸机验收以上文 `kernel/test-qemu.sh` 的 QEMU 串口断言为准。
