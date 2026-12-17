# KokoraCore 系统调用接口契约 — 架构无关部分

**文档编号**: ABI_COMMON
**版本**: v1.0-final
**状态**: 正式冻结
**冻结日期**: 2026-09-28

---

## 0. 文档结构说明

本文件定义 KokoraCore 微内核的**架构无关**接口契约。所有内容在 RISC-V 64、ARM64、x86_64 等所有支持架构上完全一致。

**架构相关部分**见对应架构的 ABI 文档：

| 架构 | 文档 | 状态 |
|---|---|---|
| RISC-V 64 | `ABI_RV64.md` | 已完成 |
| ARM64 | `ABI_ARM64.md` | 未来 |
| x86_64 | `ABI_X86_64.md` | 未来 |

**移植指南**：新增架构时，只需编写该架构的寄存器绑定文档。本文件的内容**不需要任何修改**。

---

## 1. 设计原则

- **最小性**：内核只提供机制，不提供策略。
- **能力授权**：除 `sys_yield`、`sys_reply`、`sys_replyrecv` 外，所有系统调用必须携带 Capability 参数。
- **不为你不用付费**：未创建的对象不消耗内存，未调用的系统调用不产生开销。
- **可验证性**：接口设计简洁到足以进行形式化推理。
- **稳定性**：系统调用编号和参数布局一旦冻结，不再修改。
- **架构无关**：系统调用编号、语义、对象模型在所有架构上完全一致。

---

## 2. 系统调用总表（架构无关）

| 编号 | 名称 | 携带 Cap？ | `a1` 语义 |
|---|---|---|---|
| `0x0001` | `sys_call` | 是 | `msg_info` |
| `0x0002` | `sys_send` | 是 | `msg_info` |
| `0x0003` | `sys_recv` | 是 | 保留 |
| `0x0004` | `sys_reply` | **否** | 保留 |
| `0x0005` | `sys_nbsend` | 是 | `msg_info` |
| `0x0006` | `sys_nbrecv` | 是 | 保留 |
| `0x0007` | `sys_replyrecv` | **否** | `recv_cap` |
| `0x0008` | `sys_yield` | **否** | — |
| `0x0009` | `sys_signal` | 是 | `bit_index` |
| `0x000A` | `sys_wait` | 是 | `mask` |
| `0x000B` | `sys_invoke` | 是 | `method_id` |

**编号冻结**：`0x0001`–`0x000B` 永久保留。未来系统调用从 `0x000C` 起递增。

**寄存器绑定**见对应架构文档。

---

## 3. 消息格式

### 3.1 MessageInfo 布局

```
MessageInfo (u64):
  bits [0:5]    — length（0–62）
  bits [6:11]   — extra_caps（0–62）
  bits [12:63]  — label（用户态自由使用）
```

| 字段 | 位宽 | 范围 | 说明 |
|---|---|---|---|
| `length` | 6 位 | 0–62 | 消息寄存器个数 |
| `extra_caps` | 6 位 | 0–62 | 随消息传递的能力个数 |
| `label` | 52 位 | 任意 | 用户态自定义标签 |

### 3.2 消息寄存器分配

| 位置 | 寄存器 | 数量 |
|---|---|---|
| 寄存器内 | 4 个 | 见架构文档 |
| IPC Buffer 内 | `msg_regs[4..61]` | 58 个 |
| **总计** | | **62 个** |

**短消息规则**：
- `length ≤ 4` 时，消息全部在寄存器中传递，不触碰 IPC Buffer。
- `length > 4` 时，前 4 个在寄存器中，其余在 IPC Buffer 的 `msg_regs[4..length]` 中。

### 3.3 能力传递协议

**发送方**：
1. 在 `MessageInfo` 中设置 `extra_caps = N`。
2. 在 IPC Buffer 的 `send_caps[0..N]` 中填入 N 个 CPtr。
3. 每个被传递的 Capability 必须具有 `GRANT` 权限。

**接收方**：
1. 在调用 `sys_recv` 之前，在 IPC Buffer 中设置 `recv_cnode` 和 `recv_slot_base`。
2. 内核将 N 个能力依次安装到 `recv_cnode` 的槽位 `recv_slot_base .. recv_slot_base + N - 1`。
3. 内核返回 `actual_extra_caps`。

**约束**：
- `recv_cnode` 必须合法且具有 `WRITE` 权限。
- `recv_slot_base + N` 不得超过 `recv_cnode` 的大小。否则返回 `-EINVAL`。
- 目标槽位如果已有能力，内核返回 `-EBUSY`。

---

## 4. 系统调用语义详表

> **本章程为架构无关。**
> 每个系统调用的寄存器绑定见对应架构的 ABI 文档。

### 4.1 `sys_call`

**功能**：向 Endpoint 发送消息并等待回复（同步 RPC）。

**输入**：
- `dest_cap`：目标 Endpoint 的 CPtr
- `msg_info`：消息元信息
- `msg_regs[0..3]`：消息寄存器

**输出**：
- `reply_msg_info`
- `replier_badge`：服务端身份 badge
- `reply_regs[0..3]`

**`replier_badge` 语义**：服务端在 mint 自己的 Endpoint 能力时设置 badge。客户端收到的回复中携带此 badge。如果服务端未 mint，此值为 0。

**错误**：`-EPERM`、`-EINVAL`、`-EFAULT`

### 4.2 `sys_send`

**功能**：向 Endpoint 发送消息，阻塞直到被接收。

**输入**：`dest_cap`、`msg_info`、`msg_regs[0..3]`

**输出**：`0`

**错误**：`-EPERM`、`-EINVAL`、`-EFAULT`

### 4.3 `sys_recv`

**功能**：阻塞等待从 Endpoint 接收消息。

**输入**：`src_cap`

**输出**：
- `msg_info`
- `actual_extra_caps`：实际接收到的能力数量
- `msg_regs[0..3]`

**说明**：sender badge 通过 IPC Buffer 的 `sender_badge` 字段返回。

**错误**：`-EPERM`、`-ENOMEM`、`-EBUSY`、`-EINVAL`

### 4.4 `sys_reply`

**功能**：回复上一次 `sys_recv` 收到的消息。

**输入**：`msg_info`、`msg_regs[0..3]`

**输出**：`0`

**说明**：使用内核保存的一次性回复能力，不需要显式 Capability。

**错误**：`-EINVAL`

### 4.5 `sys_nbsend`

**功能**：非阻塞发送。

**输入**：`dest_cap`、`msg_info`、`msg_regs[0..3]`

**输出**：`0`

**错误**：`-EAGAIN`、`-EPERM`

### 4.6 `sys_nbrecv`

**功能**：非阻塞接收。

**输入**：`src_cap`

**输出**：
- `msg_info`
- `actual_extra_caps`
- `msg_regs[0..3]`

**错误**：`-EAGAIN`、`-EPERM`、`-ENOMEM`、`-EBUSY`、`-EINVAL`

### 4.7 `sys_replyrecv`

**功能**：回复上一次消息，然后立即等待新消息（服务器循环标准调用）。

**输入**：`reply_msg_info`、`recv_cap`、`reply_regs[0..3]`

**输出**：
- `new_msg_info`
- `actual_extra_caps`
- `new_regs[0..3]`

**说明**：sender badge 通过 IPC Buffer 的 `sender_badge` 字段返回。

**错误**：`-EINVAL`、`-EPERM`、`-ENOMEM`、`-EBUSY`

### 4.8 `sys_yield`

**功能**：主动让出当前时间片。

**输入**：无

**输出**：`0`

**说明**：唯一完全不需要 Capability 的系统调用。

### 4.9 `sys_signal`

**功能**：向 Notification 对象发送信号。

**输入**：`notif_cap`、`bit_index`

**输出**：`0`

**错误**：`-EPERM`、`-EINVAL`

### 4.10 `sys_wait`

**功能**：等待 Notification 信号。

**输入**：`notif_cap`、`mask`

**输出**：`bit_mask`

**错误**：`-EPERM`、`-ETIMEDOUT`、`-EINTR`

### 4.11 `sys_invoke`

**功能**：调用内核对象的方法（能力调用）。

**输入**：`cap`、`method_id`、`args[0..3]`、可选扩展参数

**输出**：`result`、`extra_result`

**错误**：`-EPERM`、`-ENOSYS`、`-EINVAL`

---

## 5. 内核对象类型

| 对象类型 | 对外 | 创建方式 | 用途 |
|---|---|---|---|
| **Untyped** | 是 | 启动时分配 | 未类型化物理内存 |
| **TCB** | 是 | `retype` | 线程控制块 |
| **Endpoint** | 是 | `retype` | 同步 IPC 端点 |
| **Notification** | 是 | `retype` | 异步通知对象 |
| **Frame** | 是 | `retype` | 物理页帧 |
| **VSpace** | 是 | `retype` | 虚拟地址空间 |
| **CNode** | 是 | `retype` | 能力存储节点 |
| **IRQ Handler** | 是 | **内核启动时创建** | 中断处理能力 |

**对外对象共 8 种**。PageTable 为内部对象，用户态不直接管理。

### 5.1 对象创建流程（retype）

```
sys_invoke(
    untyped_cap,
    UNTYPED_RETYPE,
    a2=type, a3=size_bits, a4=dest_cnode, a5=dest_slot,
    invoke_args[0]=num_objects, invoke_args[1..]=类型特定参数
)
```

返回值：`a0 = 实际创建的对象数量`。

**注意**：`type` 不能是 `IRQ Handler`。传入 `IRQ Handler` 类型返回 `-EINVAL`。

### 5.2 各对象类型的 retype 参数

| 对象类型 | `invoke_args[1..]` 参数 |
|---|---|
| **TCB** | 无 |
| **Endpoint** | 无 |
| **Notification** | 无 |
| **Frame** | 无（`size_bits` 决定大小） |
| **VSpace** | 无 |
| **CNode** | `invoke_args[1] = size_bits`（范围：4–20） |
| **IRQ Handler** | **不允许 retype** |

### 5.3 IRQ Handler 获取流程

```
1. 内核启动时，为每个平台 IRQ 号创建一个 IRQ Handler 对象
   - 对象存储在内核静态内存中，不消耗 Untyped
   - 初始任务持有所有 IRQ Handler 的能力
2. 其他任务通过 CNODE_COPY 或 CNODE_MINT 从初始任务获取 IRQ Handler 能力
3. 获得能力后，任务可以:
   - sys_invoke(irq_cap, IRQ_SET_NOTIFICATION, notif_cap, bit_index)
   - sys_invoke(irq_cap, IRQ_CLEAR_NOTIFICATION, notif_cap, bit_index)
   - sys_invoke(irq_cap, IRQ_ACK)
   - sys_invoke(irq_cap, IRQ_MASK)
   - sys_invoke(irq_cap, IRQ_UNMASK)
```

**IRQ 号唯一性**：每个 IRQ 号在系统中只有一个 IRQ Handler 对象。

**IRQ Handler 内存来源**：内核静态分配。即使所有能力被删除，对象仍然存在。

### 5.4 Untyped 内存模型

**每个内核对象记录 `origin_untyped`**：指向创建它的 Untyped Capability。

```rust
struct KernelObject {
    origin_untyped: Option<Capability>,
}
```

**Untyped 内部结构**：
```rust
struct Untyped {
    total_size: usize,
    free_blocks: Vec<(offset, size)>,
    parent: Option<*mut Untyped>,
}
```

**自动回收流程**：
1. 对象 finalise 时，内核读取 `origin_untyped`。
2. 将对象的物理内存块标记为空闲。
3. 空闲块插入 `origin_untyped` 的 `free_blocks`。
4. 相邻空闲块自动合并。

**派生 Untyped 生命周期**：允许嵌套。删除父 Untyped 时，子 Untyped 及其下所有对象递归 finalise。

### 5.5 VSpace 与 PageTable 的关系

- **VSpace**：虚拟地址空间的根对象。
- **PageTable**：中间级页表，内部对象。
- **Frame**：叶子节点。

映射流程：
```
sys_invoke(vspace_cap, VSPACE_MAP, frame_cap, vaddr, perms)
内核自动创建中间级 PageTable
```

---

## 6. Capability 模型

### 6.1 Capability 描述符与内核结构体

**用户态看到的**：CPtr（64 位）。

```
CPtr (u64):
  bits [0:47]   — 槽位索引
  bits [48:63]  — CNode 深度
```

**内核内部的 Capability 描述符**（192 位）：

```
CapabilityDescriptor (192-bit):
  bits [0:63]    — 对象 ID
  bits [64:95]   — 权限位（32 位）
  bits [96:111]  — 对象类型标签（16 位）
  bits [112:127] — 保留（16 位）
  bits [128:191] — badge（64 位）
```

**内核内部的 Capability 结构体**：

```rust
struct Capability {
    descriptor: CapabilityDescriptor,
    parent: Option<*mut Capability>,
    children: Vec<*mut Capability>,
}
```

### 6.2 权限位定义

```
bit 0  — READ       (0x00000001)
bit 1  — WRITE      (0x00000002)
bit 2  — EXECUTE    (0x00000004)
bit 3  — SEND       (0x00000008)
bit 4  — RECV       (0x00000010)
bit 5  — SIGNAL     (0x00000020)
bit 6  — WAIT       (0x00000040)
bit 7  — MAP        (0x00000080)
bit 8  — GRANT      (0x00000100)
bit 9  — COPY       (0x00000200)
bit 10 — RETYPE     (0x00000400)
bit 11 — REVOKE     (0x00000800)
bits 12-31 — 保留
```

### 6.3 派生树模型

| 操作 | 对派生树的影响 |
|---|---|
| `CNODE_COPY` | 新建子节点，`parent` 指向源 |
| `CNODE_MINT` | 新建子节点，`parent` 指向源 |
| `CNODE_MOVE` | 移动节点，父子关系不变 |
| `CNODE_DELETE` | 删除节点及其后代 |
| `CNODE_REVOKE` | 删除指定节点的所有后代，保留节点本身 |

### 6.4 Badge 机制

Badge 是一个 **64 位值**（描述符的 `bits[128:191]`），通过 `mint` 绑定。

**用途**：
- **Endpoint**：标识发送者或服务端身份
- **Notification**：不用于位选择

### 6.5 能力操作

| 操作 | method_id | 说明 |
|---|---|---|
| `Copy` | `0x0007_0001` | 复制 |
| `Mint` | `0x0007_0002` | 复制并设置新 badge/权限 |
| `Move` | `0x0007_0003` | 移动 |
| `Revoke` | `0x0007_0004` | 撤销所有后代 |
| `Delete` | `0x0007_0005` | 删除能力及其后代 |

---

## 7. IPC Buffer 布局

### 7.1 基本属性

| 属性 | 值 |
|---|---|
| 大小 | 4 KB |
| 对齐 | 4 KB 页对齐 |
| 地址 | TCB 中配置的虚拟地址 |

### 7.2 内存布局

```
偏移        大小        字段
0x000       8           msg_info
0x008       8           sender_badge
0x010       8           recv_cnode
0x018       8           recv_slot_base
0x020       8 * 58      msg_regs[58]
0x1F0       8 * 62      send_caps[62]
0x3E0       8 * 8       invoke_args[8]
0x420       0xBE0       保留（填充至 4KB）
```

**总大小**：4 KB（0x1000）。

### 7.3 各区用途

| 区域 | 用途 |
|---|---|
| `msg_info` | 接收消息时，内核写入消息元信息 |
| `sender_badge` | 接收消息时，内核写入发送者 badge |
| `recv_cnode` | 接收方在调用前填入目标 CNode CPtr |
| `recv_slot_base` | 接收方在调用前填入起始槽位 |
| `msg_regs[0..57]` | 对应消息寄存器 4–61 |
| `send_caps[0..61]` | 发送时填入要传的 CPtr |
| `invoke_args[0..7]` | `sys_invoke` 的扩展参数和返回值 |

### 7.4 TCB 绑定 IPC Buffer

```
sys_invoke(tcb_cap, TCB_SET_IPC_BUFFER, ipc_buffer_vaddr)
```

---

## 8. 对象方法 ID 与参数布局

### 8.1 方法 ID 布局

```
method_id (u64):
  bits [0:15]   — 方法编号
  bits [16:31]  — 对象类型编号
  bits [32:63]  — 保留（必须为 0）
```

**编码公式**：`method_id = (object_type << 16) | method_number`

### 8.2 对象类型编号

| 类型 | 编号 |
|---|---|
| Untyped | `0x0001` |
| TCB | `0x0002` |
| Endpoint | `0x0003` |
| Notification | `0x0004` |
| Frame | `0x0005` |
| VSpace | `0x0006` |
| CNode | `0x0007` |
| IRQ Handler | `0x0008` |

### 8.3 Untyped 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `RETYPE` | `0x0001_0001` | `a2=type`, `a3=size_bits`, `a4=dest_cnode`, `a5=dest_slot`, `invoke_args[0]=num_objects`, `invoke_args[1..]=类型特定参数` |

### 8.4 TCB 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `CONFIGURE` | `0x0002_0001` | `a2=cnode_cap`, `a3=vspace_cap`, `a4=ipc_buffer_vaddr`, `a5=entry_pc`, `invoke_args[0]=stack_sp` |
| `SET_SPACE` | `0x0002_0002` | `a2=vspace_cap` |
| `SET_IPC_BUFFER` | `0x0002_0003` | `a2=vaddr` |
| `SET_PRIORITY` | `0x0002_0004` | `a2=priority` (0–255) |
| `START` | `0x0002_0005` | 无 |
| `SUSPEND` | `0x0002_0006` | 无 |
| `RESUME` | `0x0002_0007` | 无 |
| `STOP` | `0x0002_0008` | 无 |
| `SET_AFFINITY` | `0x0002_0009` | `a2=core_mask` (u64，位掩码) |

### 8.5 Endpoint 方法

| 方法 | method_id |
|---|---|
| `SEND` | `0x0003_0001` |
| `RECV` | `0x0003_0002` |
| `CALL` | `0x0003_0003` |
| `REPLY` | `0x0003_0004` |

### 8.6 Notification 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `SIGNAL` | `0x0004_0001` | `a2=bit_index` |
| `WAIT` | `0x0004_0002` | `a2=mask` |
| `POLL` | `0x0004_0003` | `a2=mask`（非阻塞） |

### 8.7 Frame 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `UNMAP` | `0x0005_0002` | `a2=vspace_cap`, `a3=vaddr` |
| `GET_PADDR` | `0x0005_0003` | 无，返回 `a0=物理地址` |

### 8.8 VSpace 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `MAP` | `0x0006_0001` | `a2=frame_cap`, `a3=vaddr`, `a4=perms` |
| `UNMAP` | `0x0006_0002` | `a2=vaddr` |
| `INVOKE` | `0x0006_0003` | TLB 刷新 |

### 8.9 CNode 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `COPY` | `0x0007_0001` | `a2=src_slot`, `a3=dest_slot` |
| `MINT` | `0x0007_0002` | `a2=src_slot`, `a3=dest_slot`, `a4=badge`, `a5=rights` |
| `MOVE` | `0x0007_0003` | `a2=src_slot`, `a3=dest_slot` |
| `REVOKE` | `0x0007_0004` | `a2=slot` |
| `DELETE` | `0x0007_0005` | `a2=slot` |
| `ROTATE` | `0x0007_0006` | `a2=dest_slot`, `a3=src_slot` |

### 8.10 IRQ Handler 方法

| 方法 | method_id | 参数 |
|---|---|---|
| `SET_NOTIFICATION` | `0x0008_0001` | `a2=notif_cap`, `a3=bit_index` |
| `CLEAR_NOTIFICATION` | `0x0008_0002` | `a2=notif_cap`, `a3=bit_index` |
| `ACK` | `0x0008_0003` | 无 |
| `MASK` | `0x0008_0004` | 无 |
| `UNMASK` | `0x0008_0005` | 无 |

---

## 9. Notification 机制

### 9.1 内部结构

```rust
struct Notification {
    notif_word: u64,
    irq_bindings: Vec<(irq_handler_id, bit_index)>,
}
```

### 9.2 用户态信号规则（signal）

调用 `sys_signal(notif_cap, bit_index)`：
- 验证 `bit_index ∈ [0, 63]`。
- 执行：`notif_word |= (1 << bit_index)`。
- 内核不检查该位是否已被占用。

### 9.3 内核 IRQ 信号规则

当 IRQ Handler 通过 `SET_NOTIFICATION(notif_cap, bit_index)` 绑定：
- 内核检查 `(irq_handler_id, notif_cap, bit_index)` 是否已存在。如果存在，返回 `-EBUSY`。
- 否则将 `(irq_handler_id, bit_index)` 添加到 Notification 的 `irq_bindings`。
- 硬件中断触发时，内核遍历 `irq_bindings`，对每个绑定的 Notification 执行 `notif_word |= (1 << bit_index)`。

**清理规则**：
- `CLEAR_NOTIFICATION`：从 `irq_bindings` 中移除指定绑定。
- Notification 被删除时：其 `irq_bindings` 随之销毁。
- IRQ Handler 不会因能力删除而销毁。

### 9.4 等待规则（wait）

调用 `sys_wait(notif_cap, mask)`：

1. 如果 `mask == 0`：等待任意位。
2. 如果 `mask != 0`：等待 `notif_word & mask != 0`。
3. 唤醒后：
   - `returned_mask = notif_word & (mask == 0 ? ~0u64 : mask)`。
   - 返回 `a0 = returned_mask`。
   - 清除：`notif_word &= ~returned_mask`。

### 9.5 轮询规则（poll）

与 wait 相同，不阻塞。条件不满足时返回 `-EAGAIN`。

---

## 10. 线程与调度

### 10.1 TCB 生命周期

```
创建（retype Untyped → TCB）
    ↓
配置（TCB_CONFIGURE）
    ↓
就绪（TCB_START）
    ↓
运行 ←→ 挂起（TCB_SUSPEND / TCB_RESUME）
    ↓
终止（TCB_STOP）
    ↓
删除（CNODE_DELETE，引用计数归零后 finalise）
```

### 10.2 调度策略

- 基于优先级的抢占式轮转调度。
- 优先级范围：0–255（255 最高）。
- 同优先级按时间片轮转，时间片 10ms。
- 高优先级线程就绪时立即抢占。

### 10.3 多核调度

- 每个 CPU 核心维护独立运行队列。
- 线程通过 `TCB_SET_AFFINITY` 绑定核心。`core_mask` 是位掩码。
- 核间通过 IPI 触发重新调度。

---

## 11. 共享内存与零拷贝

### 11.1 Frame 映射流程

```
1. A 通过 retype 创建 Frame
2. sys_invoke(vspace_cap, VSPACE_MAP, frame_cap, vaddr, perms)
3. A 通过 IPC 将 Frame Capability 发送给 B
4. B 在 IPC Buffer 中设置 recv_cnode 和 recv_slot_base
5. B 调用 sys_recv，内核将 Frame 安装到指定槽位
6. B 调用 sys_invoke(vspace_cap, VSPACE_MAP, frame_cap, vaddr_b, perms)
```

### 11.2 零拷贝数据平面

```
生产者:
  1. 写入共享环形队列
  2. fence
  3. sys_signal(notif_cap, bit_index)

消费者:
  1. sys_wait(notif_cap, mask)
  2. 从共享环形队列读取
  3. 处理数据
```

---

## 12. 对象销毁与内存回收

### 12.1 引用计数与派生树

- `CNODE_COPY` / `CNODE_MINT`：引用计数 +1，新建派生树子节点。
- `CNODE_DELETE`：删除派生树节点及其后代，每个被删除节点的对象引用计数 -1。
- `CNODE_REVOKE`：删除指定节点的所有后代，每个被删除节点的对象引用计数 -1。

### 12.2 Finalise 语义

当对象引用计数归零时，内核自动执行 **finalise**：

1. 释放对象占用的内核数据结构。
2. 对象占用的物理内存自动归还给 `origin_untyped`。
3. 如果对象引用了其他对象，减少那些对象的引用计数。
4. 如果对象是 Untyped，其所有子对象递归 finalise。

### 12.3 Untyped 自动回收

**关键规则**：对象 finalise 时，内存自动归还给 `origin_untyped`。

**碎片处理**：首次适应（First-Fit）算法。

**嵌套 Untyped**：允许从 Untyped 创建 Untyped。删除父 Untyped 时，子 Untyped 及其下所有对象递归 finalise。

**主动回收**：用户态可以通过 `CNODE_REVOKE` 主动回收。

---

## 13. 权限检查映射（完整）

| 系统调用 / 方法 | 源对象权限 | 目标 CNode 权限 |
|---|---|---|
| `sys_call` | Endpoint: `SEND` | — |
| `sys_send` | Endpoint: `SEND` | — |
| `sys_recv` | Endpoint: `RECV` | recv_cnode: `WRITE` |
| `sys_reply` | 无需 | — |
| `sys_nbsend` | Endpoint: `SEND` | — |
| `sys_nbrecv` | Endpoint: `RECV` | recv_cnode: `WRITE` |
| `sys_replyrecv` | `recv_cap`: `RECV` | recv_cnode: `WRITE` |
| `sys_signal` | Notification: `SIGNAL` | — |
| `sys_wait` | Notification: `WAIT` | — |
| `UNTYPED_RETYPE` | Untyped: `RETYPE` | dest_cnode: `WRITE` |
| `TCB_CONFIGURE` | TCB: `WRITE` | — |
| `TCB_SET_SPACE` | TCB: `WRITE` | — |
| `TCB_SET_IPC_BUFFER` | TCB: `WRITE` | — |
| `TCB_SET_PRIORITY` | TCB: `WRITE` | — |
| `TCB_START` | TCB: `WRITE` | — |
| `TCB_SUSPEND` | TCB: `WRITE` | — |
| `TCB_RESUME` | TCB: `WRITE` | — |
| `TCB_STOP` | TCB: `WRITE` | — |
| `TCB_SET_AFFINITY` | TCB: `WRITE` | — |
| `VSPACE_MAP` | VSpace: `MAP`；Frame: `MAP` | — |
| `VSPACE_UNMAP` | VSpace: `MAP` | — |
| `VSPACE_INVOKE` | VSpace: `MAP` | — |
| `Frame_UNMAP` | Frame: `MAP`；VSpace: `MAP` | — |
| `Frame_GET_PADDR` | Frame: `READ` | — |
| `Notification_POLL` | Notification: `WAIT` | — |
| `CNODE_COPY` | 源 CNode: `COPY` | dest_cnode: `WRITE` |
| `CNODE_MINT` | 源 CNode: `COPY` | dest_cnode: `WRITE` |
| `CNODE_MOVE` | 源 CNode: `WRITE` | dest_cnode: `WRITE` |
| `CNODE_REVOKE` | CNode: `REVOKE` | — |
| `CNODE_DELETE` | CNode: `WRITE` | — |
| `CNODE_ROTATE` | CNode: `WRITE` | dest_cnode: `WRITE` |
| `IRQ_SET_NOTIFICATION` | IRQ: `WRITE`；Notification: `SIGNAL` | — |
| `IRQ_CLEAR_NOTIFICATION` | IRQ: `WRITE` | — |
| `IRQ_ACK` | IRQ: `WRITE` | — |
| `IRQ_MASK` | IRQ: `WRITE` | — |
| `IRQ_UNMASK` | IRQ: `WRITE` | — |
| 能力传递 | 被传递 cap: `GRANT` | — |

---

## 14. 错误码

| 错误码 | 值 | 含义 |
|---|---|---|
| `-EPERM` | -1 | 权限不足 |
| `-ENOENT` | -2 | 对象不存在 |
| `-EINTR` | -4 | 操作被中断 |
| `-EIO` | -5 | I/O 错误 |
| `-EAGAIN` | -11 | 资源暂时不可用 |
| `-ENOMEM` | -12 | 内存不足 |
| `-EFAULT` | -14 | 用户态地址无效 |
| `-EBUSY` | -16 | 对象正在使用中 |
| `-EINVAL` | -22 | 无效参数 |
| `-ERANGE` | -34 | 参数超出范围 |
| `-ENOSYS` | -38 | 系统调用/方法未实现 |
| `-ENOTSUP` | -95 | 操作不支持 |
| `-ETIMEDOUT` | -110 | 操作超时 |

---

## 15. 中断处理

### 15.1 IRQ Handler 对象

代表对某个中断线的控制能力。内核启动时创建，每个 IRQ 号一个对象，存储在内核静态内存中。

### 15.2 中断绑定流程

```
1. 初始任务持有所有 IRQ 的 IRQ Handler 能力
2. 驱动通过 CNODE_COPY / CNODE_MINT 从初始任务获取 IRQ Handler 能力
3. 创建 Notification 对象
4. sys_invoke(irq_cap, IRQ_SET_NOTIFICATION, notif_cap, bit_index)
   — 可多次调用，每次添加一个绑定
5. 硬件中断触发时，内核遍历所有绑定，对每个 Notification 置位对应的 bit_index
6. 驱动在 sys_wait(notif_cap, mask) 中醒来
7. 处理完后 sys_invoke(irq_cap, IRQ_ACK)
```

### 15.3 共享中断

**模式**：一个 IRQ Handler 支持多个绑定。每个绑定指定一个 Notification 和一个 bit_index。

**驱动区分中断来源**：内核不区分中断来源。驱动醒来后，需要读取硬件寄存器判断是否属于自己的中断。

**解绑**：`IRQ_CLEAR_NOTIFICATION(irq, notif_cap, bit_index)` 移除绑定。

---

## 16. 冻结策略

- **系统调用编号**：冻结。
- **系统调用参数布局**：冻结。
- **对外对象类型**：冻结为 8 种。
- **方法 ID**：允许新增，使用未占用编号空间。
- **IPC Buffer 布局**：冻结。
- **兼容性**：内核对未知方法 ID 返回 `-ENOSYS`。

**本文件为 v1.0-final，正式冻结。**

---

## 附录 B：对象方法 ID 速查表

| 对象类型 | 方法 | method_id |
|---|---|---|
| Untyped | RETYPE | `0x0001_0001` |
| TCB | CONFIGURE | `0x0002_0001` |
| TCB | SET_SPACE | `0x0002_0002` |
| TCB | SET_IPC_BUFFER | `0x0002_0003` |
| TCB | SET_PRIORITY | `0x0002_0004` |
| TCB | START | `0x0002_0005` |
| TCB | SUSPEND | `0x0002_0006` |
| TCB | RESUME | `0x0002_0007` |
| TCB | STOP | `0x0002_0008` |
| TCB | SET_AFFINITY | `0x0002_0009` |
| Endpoint | SEND | `0x0003_0001` |
| Endpoint | RECV | `0x0003_0002` |
| Endpoint | CALL | `0x0003_0003` |
| Endpoint | REPLY | `0x0003_0004` |
| Notification | SIGNAL | `0x0004_0001` |
| Notification | WAIT | `0x0004_0002` |
| Notification | POLL | `0x0004_0003` |
| Frame | UNMAP | `0x0005_0002` |
| Frame | GET_PADDR | `0x0005_0003` |
| VSpace | MAP | `0x0006_0001` |
| VSpace | UNMAP | `0x0006_0002` |
| VSpace | INVOKE | `0x0006_0003` |
| CNode | COPY | `0x0007_0001` |
| CNode | MINT | `0x0007_0002` |
| CNode | MOVE | `0x0007_0003` |
| CNode | REVOKE | `0x0007_0004` |
| CNode | DELETE | `0x0007_0005` |
| CNode | ROTATE | `0x0007_0006` |
| IRQ Handler | SET_NOTIFICATION | `0x0008_0001` |
| IRQ Handler | CLEAR_NOTIFICATION | `0x0008_0002` |
| IRQ Handler | ACK | `0x0008_0003` |
| IRQ Handler | MASK | `0x0008_0004` |
| IRQ Handler | UNMASK | `0x0008_0005` |
