# KokoraCore 系统调用接口契约 — RISC-V 64 部分

**文档编号**: ABI_RV64
**版本**: v1.0-final
**状态**: 正式冻结
**冻结日期**: 2026-09-28
**适用架构**: RISC-V 64（RV64GC）

---

## 0. 文档结构说明

本文件定义 KokoraCore 在 **RISC-V 64** 架构上的系统调用寄存器绑定。

**系统调用编号、语义、对象模型、错误码**等架构无关内容，见 `ABI_COMMON.md`。本文件不重复定义。

**移植参考**：新增 ARM64 或 x86_64 架构时，可参照本文件结构编写 `ABI_ARM64.md` 或 `ABI_X86_64.md`。主要差异点：
- 系统调用号寄存器（RISC-V 是 `a7`，ARM64 是 `x8`，x86_64 是 `rax`）
- 陷入指令（RISC-V 是 `ecall`，ARM64 是 `svc #0`，x86_64 是 `syscall`）
- 参数寄存器映射

---

## 1. 寄存器约定

### 1.1 通用规则

| 寄存器 | 角色 |
|---|---|
| `a7` | 系统调用号（输入） |
| `a0` | 主 Capability 或 `msg_info` |
| `a1` | 第二参数（**具体含义见 ABI_COMMON 2.3 总表**） |
| `a2–a5` | 消息寄存器 `msg_regs[0..3]` 或方法参数 |
| `a0`（输出） | 返回值 / `msg_info` |

**核心规则**：

- **有 cap 的 syscall**：`a0 = cap`。`a1` 的含义因 syscall 而异：
  - `sys_call` / `sys_send` / `sys_nbsend`：`a1 = msg_info`
  - `sys_recv` / `sys_nbrecv`：`a1 = 保留`
  - `sys_signal`：`a1 = bit_index`
  - `sys_wait`：`a1 = mask`
  - `sys_invoke`：`a1 = method_id`
- **无 cap 的 syscall**：`a0 = msg_info`，`a1 = 保留` 或 `recv_cap`。
- **消息寄存器始终位于 `a2–a5`**（4 个）。其余 58 个通过 IPC Buffer 传递。

### 1.2 陷入指令与特权级

| 项目 | 值 |
|---|---|
| 陷入指令 | `ecall` |
| 源特权级 | U 态（User Mode） |
| 目标特权级 | S 态（Supervisor Mode） |
| 返回指令 | `sret` |
| 异常向量表寄存器 | `stvec` |
| 系统调用号寄存器 | `a7` |

**流程**：
```
U 态代码:
  设置 a7 = 系统调用号
  设置 a0-a5 = 参数
  ecall
  → CPU 切换到 S 态，跳转到 stvec 指向的地址
S 态内核:
  保存上下文
  读取 a7 分发系统调用
  处理完毕后设置 a0 = 返回值
  sret
  → CPU 切换回 U 态
```

### 1.3 内存序

RISC-V 采用**弱内存序模型**（RVWMO）。共享内存通信时必须使用 `fence` 指令：

| 场景 | 指令 |
|---|---|
| 生产者写完数据后 | `fence w, w` 或 `fence rw, rw` |
| 消费者读数据前 | `fence r, r` 或 `fence rw, rw` |
| 通用全屏障 | `fence rw, rw` |

---

## 2. 系统调用寄存器布局详表

> 系统调用语义、错误码见 `ABI_COMMON.md` 第 4 节。
> 本节仅定义寄存器绑定。

### 2.1 `sys_call`（编号 `0x0001`）

```
输入:
  a0 = dest_cap (CPtr)
  a1 = msg_info (MessageInfo)
  a2 = msg_regs[0]
  a3 = msg_regs[1]
  a4 = msg_regs[2]
  a5 = msg_regs[3]

输出:
  a0 = reply_msg_info (MessageInfo)
  a1 = replier_badge (u64)
  a2 = reply_regs[0]
  a3 = reply_regs[1]
  a4 = reply_regs[2]
  a5 = reply_regs[3]
```

### 2.2 `sys_send`（编号 `0x0002`）

```
输入:
  a0 = dest_cap (CPtr)
  a1 = msg_info (MessageInfo)
  a2 = msg_regs[0]
  a3 = msg_regs[1]
  a4 = msg_regs[2]
  a5 = msg_regs[3]

输出:
  a0 = 0
```

### 2.3 `sys_recv`（编号 `0x0003`）

```
输入:
  a0 = src_cap (CPtr)
  a1 = 保留（必须为 0）
  a2–a5 = 保留（必须为 0）

输出:
  a0 = msg_info (MessageInfo)
  a1 = actual_extra_caps (u64)
  a2 = msg_regs[0]
  a3 = msg_regs[1]
  a4 = msg_regs[2]
  a5 = msg_regs[3]
```

### 2.4 `sys_reply`（编号 `0x0004`）

```
输入:
  a0 = msg_info (MessageInfo)
  a1 = 保留（必须为 0）
  a2 = msg_regs[0]
  a3 = msg_regs[1]
  a4 = msg_regs[2]
  a5 = msg_regs[3]

输出:
  a0 = 0
```

### 2.5 `sys_nbsend`（编号 `0x0005`）

```
输入:
  a0 = dest_cap (CPtr)
  a1 = msg_info (MessageInfo)
  a2 = msg_regs[0]
  a3 = msg_regs[1]
  a4 = msg_regs[2]
  a5 = msg_regs[3]

输出:
  a0 = 0
```

### 2.6 `sys_nbrecv`（编号 `0x0006`）

```
输入:
  a0 = src_cap (CPtr)
  a1 = 保留（必须为 0）
  a2–a5 = 保留（必须为 0）

输出:
  a0 = msg_info (MessageInfo)
  a1 = actual_extra_caps (u64)
  a2 = msg_regs[0]
  a3 = msg_regs[1]
  a4 = msg_regs[2]
  a5 = msg_regs[3]
```

### 2.7 `sys_replyrecv`（编号 `0x0007`）

```
输入:
  a0 = reply_msg_info (MessageInfo)
  a1 = recv_cap (CPtr)
  a2 = reply_regs[0]
  a3 = reply_regs[1]
  a4 = reply_regs[2]
  a5 = reply_regs[3]

输出:
  a0 = new_msg_info (MessageInfo)
  a1 = actual_extra_caps (u64)
  a2 = new_regs[0]
  a3 = new_regs[1]
  a4 = new_regs[2]
  a5 = new_regs[3]
```

### 2.8 `sys_yield`（编号 `0x0008`）

```
输入: 无
输出:
  a0 = 0
```

### 2.9 `sys_signal`（编号 `0x0009`）

```
输入:
  a0 = notif_cap (CPtr)
  a1 = bit_index (u64)
  a2–a5 = 保留（必须为 0）

输出:
  a0 = 0
```

### 2.10 `sys_wait`（编号 `0x000A`）

```
输入:
  a0 = notif_cap (CPtr)
  a1 = mask (u64)
  a2–a5 = 保留（必须为 0）

输出:
  a0 = bit_mask (u64)
  a1 = 0 (保留)
```

### 2.11 `sys_invoke`（编号 `0x000B`）

```
输入:
  a0 = cap (CPtr)
  a1 = method_id (u64)
  a2 = arg0 (u64)
  a3 = arg1 (u64)
  a4 = arg2 (u64)
  a5 = arg3 (u64)
  (arg4..argN 通过 IPC Buffer 的 invoke_args[0..])

输出:
  a0 = result (u64)
  a1 = extra_result (u64)
```

---

## 附录 A：RISC-V 64 系统调用寄存器速查表

| syscall | a0 (in) | a1 (in) | a2–a5 (in) | a0 (out) | a1 (out) | a2–a5 (out) |
|---|---|---|---|---|---|---|
| `sys_call` | dest_cap | msg_info | msg_regs[0..3] | reply_info | replier_badge | reply_regs[0..3] |
| `sys_send` | dest_cap | msg_info | msg_regs[0..3] | 0 | — | — |
| `sys_recv` | src_cap | 保留 | 保留 | msg_info | actual_extra_caps | msg_regs[0..3] |
| `sys_reply` | msg_info | 保留 | msg_regs[0..3] | 0 | — | — |
| `sys_nbsend` | dest_cap | msg_info | msg_regs[0..3] | 0 | — | — |
| `sys_nbrecv` | src_cap | 保留 | 保留 | msg_info | actual_extra_caps | msg_regs[0..3] |
| `sys_replyrecv` | reply_info | recv_cap | reply_regs[0..3] | new_info | actual_extra_caps | new_regs[0..3] |
| `sys_yield` | — | — | — | 0 | — | — |
| `sys_signal` | notif_cap | bit_index | 保留 | 0 | — | — |
| `sys_wait` | notif_cap | mask | 保留 | bit_mask | — | — |
| `sys_invoke` | cap | method_id | args[0..3] | result | extra_result | — |

---

## 附录 C：RISC-V 特定的 IPC Buffer 约束

IPC Buffer 的大小为 4 KB，对齐为 4 KB。这与 RISC-V Sv39 页大小一致。

**Sv39 页表**：
- 页大小：4 KB
- 虚拟地址宽度：39 位
- 三级页表
- 支持 2MB 大页（通过中间级映射）

**内核虚拟地址空间布局**（待定，实现时确定）：
```
0x0000_0000_0000_0000 - 0x0000_003F_FFFF_FFFF  — 用户空间
0xFFFF_FFC0_0000_0000 - 0xFFFF_FFFF_FFFF_FFFF  — 内核空间
```
