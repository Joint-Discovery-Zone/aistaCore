# aistaCore 用户态 SDK 与服务开发指南（v1.0.0）

`kernel/users/aista_sdk.rs` 是面向普通 U-mode 应用与系统服务的 `no_std` SDK（通过 `#[path = "aista_sdk.rs"] mod sdk;` 引入，零 `std`/`alloc` 依赖），严格遵循内核冻结 ABI `ABI_VERSION = 0x0001_0000`（见 [ABI_MATRIX.md](ABI_MATRIX.md)）。普通应用和服务无需手写 `ecall`、寄存器号或裸物理地址，全部隔离、权限与回收仍由 S-mode 内核强制执行。

## 1. SDK 核心模块一览

| 模块 / 类型 | 对应机制与用途 |
|---|---|
| `Cap` | 线性所有权能力句柄（64 位带世代标签）；`derive(rights)` 降权、`close()` 删除、`send_to()` / `send_caps2()` 经 `SYS_CAP_SEND_TAGGED` 原子移动能力，失败退回所有权。 |
| `Sender` / `Receiver` | 端点单向发送与接收；`receive_cap` / `receive_caps2` 接收后自动 `SYS_CAP_RESOLVE` 获取最新世代标签。 |
| `Client` / `Server` / `Reply` | 同步一次性 RPC；`Reply::send` 消耗一次性回复能力，服务死亡自动向调用方返回 `Error::NoEntry`。 |
| `Notification` | 64 位事件通知；`signal(bits)`、`wait(bits)` 与不消耗无关位的 `wait_mask(mask)`。 |
| `sdk::mem::{AddressSpace, Frame}` | 地址空间与物理帧封装（不暴露 PPN）：`allocate`、`derive`、`map`、`protect`、`unmap`、`donate`、`send_to`。 |
| `sdk::untyped::Untyped` | 用户供给 Untyped 内存区域：`create(auth, pages)`、`split(pages)`、`retype_frame`、`retype_endpoint`、`retype_notification`、`retype_address_space`、`revoke_children`。 |
| `sdk::ring::{RingControl, SlotMeta}` | 纯用户态无锁 SPSC 多帧零拷贝共享环（1 控制页 + 4×4 KiB 数据页 + `Notification` 门铃），使用 `Acquire`/`Release` 原子索引。 |
| `accounting_snapshot()` / `accounting_info()` | 读取紧凑 6 池快照或完整 128B `AccountingInfo`（对象池、页表页、用户帧、捐赠池、Untyped 预留页、静态内核字节数）。 |
| `set_task_affinity(&tcb, mask)` | 设置存活 TCB 物理核亲和性（`0`=任意在线核），必要时触发 IPI 立即迁移。 |
| `hart_id()` / `time_ticks()` / `yield_now()` | 无锁读当前物理 hart、单调虚拟时钟 ticks 及主动让出调度。 |
| `sdk::kv` / `sdk::audit` | 类型化 KV 存储客户端/服务端与独立审计服务协议示例。 |

## 2. 内置系统服务与参考实现

所有示例与系统服务均运行在 U-mode，可通过一键回归验证：

```bash
source scripts/aista-env.sh
bash scripts/regression.sh smoke
QEMU_SMP_LIST="1 2 4" bash kernel/test-virtio.sh
```

### 2.1 三层协作服务与故障恢复（KV → Audit）
- 文件：`kernel/users/kv_service.rs`、`kernel/users/audit_service.rs`、`kernel/users/kv_client.rs`。
- KV 服务在执行每次 `put/get/delete/ping/shutdown` 前先同步调用独立 `audit_service`，审计成功后才更新状态并回复原调用者。
- 当旧 KV 实例在途被杀时，客户端收到确定的 `Error::NoEntry`，关闭旧句柄后从控制端点接收新实例的降权 `Sender` 能力继续工作，而独立审计服务无需重启。

### 2.2 Untyped 内存配额服务（`mem_service.rs`）
- `init` 向 `mem_service` 授予 `KIND_UNTYPED` 能力；服务按客户端配额执行 `Untyped::retype_frame()` 并经 `SYS_CAP_SEND_TAGGED` 发放页帧，超出配额拒绝，撤销后完整归还物理页与记账计数。

### 2.3 跨地址空间零拷贝共享内存与 32 KiB 共享环
- **单帧零拷贝**（`blob_service.rs` / `blob_client.rs`）：客户端经 `sdk::mem::Frame` 分配并派生读写帧传给服务，双方在独立 AS 原地读写并校验，无内核数据拷贝，结束后 `Frame::donate` 归还复用池。
- **多帧大块零拷贝流**（`ring_service.rs` / `ring_client.rs`）：基于 `sdk::ring::RingControl` 映射 1 控制页 + 4 数据页（16 KiB 环形窗口），配合 `Notification` 门铃（`DOORBELL_DATA` / `DOORBELL_SPACE`）在两个独立 AS 间无锁流式传输 32 KiB 数据并全字节校验。

### 2.4 服务注册表与持久 UART RPC 服务
- **Service Registry**（`registry_service.rs`）：维护用户态名称→端点发送能力表，支持服务注册、新实例替换旧注册项以及按名称查询并返回派生 `RIGHT_SEND` 能力。
- **持久 UART 服务**（`uart_service.rs`）与**无特权客户端**（`service_client.rs`）：`uart_service` 持 16550 MMIO + PLIC IRQ10 能力并向注册表注册；普通 `service_client` 仅持注册表只发送能力，查询获得 UART 服务发送句柄后即可输出串口消息，全程不接触 MMIO 或物理地址。

### 2.5 纯 U-mode ELF64 加载器与 VirtIO-BLK DMA 驱动
- **ELF64 加载器**（`elf_loader.rs` + `kernel/user-elf.ld` + `elf_demo.rs`）：在 U-mode 校验 ELF64 魔数、解析 `PT_LOAD` 程序头、按段权限强制 W^X 映射 `.text`/`.rodata`/`.data` 并清零 `.bss` 后启动任务。
- **VirtIO-BLK DMA 块设备驱动**（`virtio_blk_driver.rs`）：完全运行在 U-mode，使用 MMIO 能力探测 VirtIO-MMIO v2 设备、经 `SYS_FRAME_DMA_ADDR` 获取 Virtqueue 与数据帧 DMA 物理地址，完成真实 512B 扇区写入、读回校验与 PLIC 中断确认。

## 3. 编写一个新服务的最小步骤

1. 在 `kernel/users/<your_service>.rs` 中引入 `#[path = "aista_sdk.rs"] mod sdk;` 并导出 `#[no_mangle] pub extern "C" fn service_main(arg: usize) -> !`。
2. 从约定初始能力槽包装 `Receiver` / `Server` / `Notification` / `Untyped` / `AddressSpace`；或通过 `registry_service` 注册自身只发句柄供客户端按名发现。
3. 在服务循环中调用 `Server::receive()` 取得 `(Message, Reply)`，校验协议魔数/版本/字段边界；如需调用下游服务，保留一次性 `Reply` 待下游返回后再 `Reply::send()`（不可先回复再改状态）。
4. 客户端仅接收降权后的 `Sender` 并封装为类型化客户端结构体，不在业务代码中出现裸句柄或 `ecall`。
5. 在 `kernel/build-standalone.sh` 的镜像列表中添加构建项，并在 `kernel/users/init.rs` 中（或经 `elf_loader.rs`）装载、授权并启动；在回归脚本中添加对应断言。

## 4. 契约与边界说明

- **ABI 稳定基线**：所有 49 个 syscall、9 个错误码、22 个权限位与 128B `AccountingInfo` 在 `ABI_VERSION = 0x0001_0000` 冻结并由 `scripts/check-abi.py` 自动化防漂移校验。
- **有意保持的轻量化边界**：SDK 刻意保持 `no_std` 零堆分配（不依赖 `alloc`/`std` 或独立 Cargo crate 分发）；内联同步消息上限 32B/2 能力，大于 32B 的流式数据统一使用 `sdk::mem` 与 `sdk::ring` 零拷贝共享帧通道。
