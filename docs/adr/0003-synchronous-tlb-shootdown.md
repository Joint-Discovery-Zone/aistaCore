# ADR 0003: 同步代际 TLB shootdown 与共享地址空间附加计数

- 状态：接受，2026-12-19
- 适用：G1；G3 共享映射继续使用同一入口

## 决定

1. `TLB_GENERATION` 单调递增；持 `KERNEL_LOCK` 的请求 hart 先本地 `sfence.vma`，写自己的 `TLB_ACK`，向全部在线其他 hart 发软件 IPI，并等待每个 `TLB_ACK >= generation` 后才返回。
2. 远程 hart 在 S-mode 陷阱入口及自旋等待内核锁期间都调用 `service_tlb_pending`，执行本地 `sfence.vma` 后以 Release 写 ACK。因此即使该 hart 正在 S-mode 且中断关闭，也不会丢失确认请求。
3. `SYS_MAP/SYS_UNMAP/SYS_PROTECT` 及地址空间最终销毁均调用同一同步屏障；删除旧“其他 hart 正在使用则永久 BUSY”拒绝。
4. `AddressSpace.owner` 改为 `attached` TCB 计数，允许多个任务共享同一根页表；最后 TCB 与能力引用释放后才销毁。

## 代价与边界

- 粗粒度全局屏障，简单、可审计，但 map/unmap 会等待所有在线 hart，延迟随 hart 数增长；后续 G6 可评估按 AS/VA 范围优化的收益，不能弱化完成屏障。
- 当前 QEMU 1/2/4 hart 回归与 8 次四 hart 压力验证了协议不死锁且现有生命周期/隔离回归保持通过；尚未编写可控的“目标 hart 持有陈旧映射”定向负向探针，也尚无 G3 资源归还策略或 G4 用户态驱动。因此 G1 仍未关闭、G2–G7 未开始。
