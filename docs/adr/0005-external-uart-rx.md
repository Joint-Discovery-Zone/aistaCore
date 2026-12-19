# ADR 0005：外部串口输入的等待与 U-mode 唤醒

## 问题

G4 的中断发送测试只证明 THRE 能占用 PLIC source 10。发送中断在驱动调用等待前通常已经挂起，因此不能证明内核会让一个真正睡眠的驱动等待未来的外部事件。原调度器一旦看到没有 Ready/Running 任务就直接调用 `finish_locked`，把 IRQ 等待误判成永久死锁；同时 S-mode 空闲路径不接收中断。

## 决定

- `objects::external_wake_possible_locked` 只承认绑定 PLIC source 且等待队列非空的通知为可等待外部事件。没有这种等待者的静默状态仍按原语义结束并报告 `AISTA_DEADLOCK`。
- 没有 Ready/Running 任务但存在上述等待者时，空闲 hart 在持有大内核锁的调度循环中轮询自己的 PLIC context：claim、complete、禁用 source，并把通知位交给等待任务；任务随后被调度。设备驱动仍只等待能力化通知并在 U-mode 消费数据、ACK 后重新启用 source。这是真实 PLIC/16550 数据路径，不是以普通 IPC 或内核读串口代替设备输入；但当前空闲路径是 S-mode 轮询 claim，不是开启 SIE 的 `wfi` 向量入口。
- 普通回归不依赖宿主输入。只有 `kernel/build-standalone.sh` 带 `AISTA_UART_RX_SUITE=1` 编译 init 时才运行 RX 用例；控制器经独立 UART socket 在观察到 `uart-rx-ready` 后发送 `uart-rx:ping\n`，并检查设备回显、驱动成功标记及完整关机。

## 后果与限制

三个 hart 数均验证了宿主输入 → 16550 FIFO → PLIC source 10 → 内核 claim/通知 → U-mode 唤醒 → 设备读取、回显与 ACK。等待者被杀、通知撤销等仍走既有清理路径。该方案避免在尚未完成 S-mode 中断栈切换前打开 SIE，但空转 hart 会消耗 CPU；真正的 SIE+WFI 空闲、多个共享设备 IRQ、DMA/块设备及长期驱动服务仍未实现。
