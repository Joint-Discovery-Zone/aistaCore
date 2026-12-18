# aistaCore

这是一个有界的 Rust 消息端点状态机，可作为宿主内内核服务的组件。它不是可启动的操作系统，也不包含 CPU 调度、分页、中断、ELF 加载、地址空间隔离或系统调用 ABI。当前不声明与 seL4 的兼容性。

## 模型

- `Task` 是由宿主管理的身份与能力表；`TaskId` 不是 CPU 上下文。`spawn` 只分配记录，不运行代码。
- 队列端点将 Reader（消费）与 Writer（生产）分开；接收者按 FIFO 共享消息。错误角色返回 `NoRight`，已删除的句柄返回 `Stale`。没有 blocking、RPC、能力复制或句柄转移 API。
- `Message` 存储字节与用户 tag。`take` 将正文移出，重复导出不返回原字节。发送被拒绝时正文与 tag 保留；发送成功后不保留副本。接收返回自己的 `Vec<u8>`，不绑定调用者拥有的缓冲区。
- 每个端点的代次在旧对象释放并复用索引后递增，使旧 Reader/Writer 失效；无关端点不受影响。Reader 别名会保持端点的队列容量，不会保持 Writer 权限。删除最后一个句柄后释放剩余队列并扣回消息计量。表槽不回收，但每任务最多消耗 Reader、Writer 两格槽容量；回收后的端点不释放表配额。
- `Limits` 限制任务、每任务句柄表、端点、单条消息字节和全局排队消息条数。`std` 导出 `System`、`Service`、`Reader` 和 `Writer`，表中操作由互斥锁串行化；`Service` 提供收发与退役操作。库没有跨进程隔离：宿主必须控制谁可取得 `System` 和消息内容。默认特性只导出模型类型，不包含端点运行时；启用 `--features std` 才包含宿主状态机。`no_std` 构建不需要宿主运行时。

## 验证范围

从仓库根目录运行：

```sh
cargo test --offline --features std --lib
cargo clippy --offline --all-targets --all-features -- -D warnings
cargo check --offline --no-default-features
```

测试覆盖读写权限、正文移动与转移、队列配额、拒绝不修改消息、端点释放和宿主接口。`no_std` 检查者为模型类型提供 allocator。这些检查不等价于内核隔离、并发竞争、中断上下文、内存分配失败或硬件安全性证明。还未实现陷入内核态的接口，也不提供可运行镜像。
