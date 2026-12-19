# aistaCore 最小用户态 SDK 与服务示例

当前 SDK 是 `kernel/users/aista_sdk.rs`：一个由用户镜像 `#[path = "aista_sdk.rs"] mod sdk;` 引入的 `no_std` 模块，不是单独的稳定 crate ABI，也不提供 `alloc`/`std`。它不改变内核 ABI v2，所有能力检查、页表操作、IPC、一次性 Reply 和通知仍由内核执行。

## 已提供的高层接口

- `Cap`：线性所有权；`derive` 降权，`close` 删除。不能用整数句柄冒充新能力。
- `create_endpoint` / `create_notification`：用 bootstrap authority 创建对象。
- `Sender::send`、`Receiver::receive_cap`：FIFO 消息与一次能力附加传输。
- `Client::call` / `Server::receive` / `Reply::send`：同步调用、一次性回复；服务端必须把每次调用当作一个独立事务。
- `Notification::signal` / `wait`：掩码通知等待。
- `sdk::kv::KvClient` / `sdk::kv::KvStore`：最小资源服务及其类型化客户端。`put/get/delete/ping/shutdown` 是普通开发者使用的接口；请求编号不泄露到应用层。

## 运行现有示例

在仓库根目录执行：

```bash
source scripts/aista-env.sh
bash scripts/regression.sh smoke
```

其中 `kernel/users/kv_service.rs` 是资源服务，`kernel/users/kv_client.rs` 是普通客户端。`init` 只负责策略：分配/装载镜像、派生发送/接收能力、把能力授给各任务，然后启动。客户端进程不手写任何 `ecall` 或原始消息寄存器；它只调用 `KvClient` 的 `ping/put/get/delete/shutdown`。

同一套最小服务栈还包含独立审计服务 `kernel/users/audit_service.rs`。初始化任务创建第三个端点，给审计服务接收能力、给 KV 服务槽 2 和客户端槽 3 只发送能力。KV 服务处理每个请求时先通过 `AuditClient::record` 同步调用审计服务，成功后才修改 KV 表并回复原调用者；审计服务保持自己的计数，不知道 KV 的内部状态。客户端在关闭 KV 后用 `AuditClient::count` 检查确实发生过记录，再调用 `shutdown` 并关闭句柄。KV 被杀死并替换时审计服务仍然存活；新 KV 实例必须重新获得审计能力才能工作。这验证了“客户端 → KV 服务 → 审计服务”的三层同步 IPC，而不只是一个服务自说自话。

可观察输出包括：

```text
aista: kv-sdk-client-ok
kv_client: in-flight result=no-entry
aista: kv-sdk-client-recovered
init: U-mode KV service, typed SDK client, in-flight death and capability recovery passed
```

## 服务死亡与恢复

1. 旧服务从端点移走一个调用后通过通知告知 `init`，随后故意阻塞且不回复。
2. `init` 杀死旧服务；内核移除其 Reply 能力并唤醒调用者，调用返回 `Error::NoEntry`，而不是被误报为键不存在。
3. 客户端消费并关闭旧服务句柄，丢弃旧对象引用。键值状态只属于旧实例。
4. `init` 在旧实例消失后创建新端点和新服务；通过客户端此前收到的控制端点，把新实例的只发送能力作为消息附件交给客户端。
5. 同一客户端进程校验新实例为空、继续读写、正常请求关闭，最后以 0 退出。

`SYS_CAP_SEND` 只能移动叶子能力，因此控制端点和新端点发送能力都必须从父能力降权派生。恢复协议的能力更换发生在用户态；内核不保存服务名、实例表或重启策略。

## 编写一个新服务的最小步骤

1. 在新文件中引入 `aista_sdk.rs`，导出 `service_main(arg)`；从约定的能力槽包装 `Receiver` 和 `Server`。
2. 用 `Server::receive()` 取得 `(Message, Reply)`，解析请求，检查长度/协议版本/域范围，再调用 `Reply::send()`。不要先回复再等待其他服务；跨服务组合应由上层状态机或独立任务编排。
   需要下游协作时，服务可以保留尚未使用的一次性 `Reply`，先完成下游同步调用并得到结果，再回复原始调用者。KV 到审计的路径就是这种组合；但 Reply 发送后即消耗，不能再用它查询下游或再次回复。
3. 普通客户端只接收 `Sender` 能力并构造 `Client`；把请求编码和重试放在自己的服务模块，不把裸句柄暴露给调用者。
4. 在 `kernel/build-standalone.sh` 的镜像列表加入程序；在 `kernel/users/init.rs` 中通过 `load_task`/`load_into`、`CAP_GRANT` 和 `TASK_START` 装载并授权。不要将 ELF 解析或业务逻辑移到内核。
5. 在 `kernel/test-qemu.sh` 加自动断言与预期退出计数。加载镜像必须是可执行的用户 ELF 原始映像，并导出 `service_main` 入口。

## 零拷贝共享内存（`sdk::mem`）

`AddressSpace` 包装带 `MAP|UNMAP|PROTECT` 的 AS 能力；`Frame` 包装物理页帧能力，不暴露 PPN。`Frame::allocate(&authority)` 需要授权中的 `ALLOC_FRAME`，`derive(rights)` 可降权或生成独立句柄，`map/protect/unmap` 将权限操作交给内核并同步完成 TLB shootdown。`Cap::send_to` / `Frame::send_to` 将单个叶子能力作为端点消息传递，成功时消耗调用方句柄，失败时原样返回句柄供重试或关闭；`Receiver::receive_cap` 在空队列时返回 `TryAgain`，可让出后重试。`Frame::donate` 仅在无别名且无活动映射时归还内核页帧池，否则返回 `Busy` 并把所有权退回调用者。

`kernel/users/blob_client.rs` 与 `blob_service.rs` 是完整例子：`init` 只给客户端帧分配权、自己的 AS 能力、端点发送能力；给服务接收能力、自己的 AS 能力。客户端分配并映射一页、写 64 字节模式、派生读写 frame 并发送给服务；服务收到后在**自己的地址空间**映射同一物理页，原地校验、写确认标记、解除映射并关闭派生句柄。客户端同步 call 返回后从原有映射直接读取服务写入的标记（回复只带校验和，不携带数据），随后解除自己的映射并把原始 frame 归还页帧池。两次跨地址空间写入均无内核数据拷贝；权限和撤销仍由 Frame/AS 能力决定。普通串口中的 `aista: blob-sdk-zero-copy-ok` 是此路径成功的标记。

## 明确边界

KV 存储是固定 8 项、单服务串行的内存策略示例，不含持久化、并发锁或大消息；大块数据当前通过 `sdk::mem` 的独立共享帧服务示例验证，尚未并入 KV 或自描述大消息协议。SDK 尚无文档生成、SemVer/稳定 ABI 保证、独立 crate、跨进程 `Box`/集合运行时。它是 G5 的可运行最小增量，不表示 G5 的驱动服务、服务发现、端到端共享资源和完整发布文档已经完成。
