# ADR 0004: 用 16550 THRE 委托中断验证 U-mode 驱动

- 状态：已接受（受保护 MMIO 与基础中断生命周期增量）
- 日期：2026-12-19

## 背景

G4 要求真实外设由 U-mode 驱动访问，并由委托中断推进，而不是只测通知对象或用轮询冒充中断。QEMU virt 的 UART0 是内存映射 16550，位于设备窗口物理地址 `0x10000000`，PLIC 源号为 10。它不需要实现 PCI、DMA 或网络协议就能观察逐字节的真实设备输出，且发送空（THRE）中断可由驱动软件独立控制，适合把 MMIO 能力、IRQ 到通知的绑定、阻塞/唤醒、ACK 和失败清理串成确定性自动验收。

## 决定

1. 内核只提供设备 MMIO 页映射、PLIC 源认领/完成/屏蔽、通知对象与调度机制，不包含 16550 驱动策略。`uart_driver.rs` 是轮询对照；`uart_irq_driver.rs` 是中断推进的 U-mode 驱动。
2. 中断驱动先把消息首字节写入 THR 以启动发送器，再开启 IER 的 THRE 中断。之后每一字节均在内核通知阻塞被 PLIC 中断唤醒后写入；最后一个字节先关闭设备中断，再 ACK 释放 PLIC 源，避免退出后自我重触发。
3. 固定通知/能力引用由内核持有；驱动死亡时任务终结移除通知等待并释放其 cap 引用，最后一个持有者删除能力时关闭 PLIC 源。源释放后可重新 `IRQ_CREATE` 并绑定新驱动。
4. 对共享的 PLIC 源维持独占绑定（重复返回 BUSY）；通知位图、掩码等待和主动 ACK 继续沿用 G2 语义。

## 修复的两个真实错误

- `handle_external_irq_locked` 原先把 complete 写到 claim 地址 `+4` 再 `+4`，即上下文偏移 8；PLIC 的 claim/complete 是同一偏移 4（读认领、写完成）。结果只投递第一次中断，gateway 永久停留在已认领状态。现写回 claim 地址。
- OpenSBI 在此平台留给 S-mode 的 PLIC context threshold 为 7，而委托源优先级为 1，因此即使 pending/enable 正确也永远不会向 S 态发中断。启用委托源时现将各在线 hart 的 S context threshold 置 0。首次实现后证据确认了 pending=1024、enable=1024、threshold=0 且连续多轮中断被认领与完成。

## 验证与限制

smoke `-smp 1/2/4` 串口出现中断驱动真实 marker `aista: user-irq-uart-ok`，随后杀死的阻塞驱动被正确回收、源解绑并再次绑定，重启驱动输出 `aista: user-irq-uart-restarted`。8/8 轮四核压力通过。证据在 `docs/evidence/g4/qemu-plic-irq-uart-smoke.log` 与 `docs/evidence/g4/qemu-plic-irq-uart-stress.log`（复跑后归档）。

这仍不是完整 G4：尚无 U-mode 接收中断（例如由真实串口/键盘输入触发）、U-mode 直接中断向量、DMA、共享中断绑定、驱动故障/挂起看门狗与服务级恢复策略。
