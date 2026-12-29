# ADR-0022：用户供给 Untyped 内存对象、统一全池记账与多帧零拷贝共享环

- 状态：已接受并实跑验证（v1.0.0，2026-12-29）
- 适用：G3（R-06、R-07、R-09）

## 背景

此前内核虽支持 `SYS_FRAME_DONATE` 页帧回收复用与单页共享示例，但缺乏用户态可细分/可重类型的内存供给对象，且 `SYS_ACCOUNTING` 的 6 字节打包格式在页数超过 255 时存在溢出风险，也未覆盖页表页、Untyped 预留页、回复/MMIO 池与静态内核栈/对象池字节占用。

## 决定

1. **新增 `KIND_UNTYPED`（`SYS_UNTYPED_CREATE=46`、`SYS_UNTYPED_RETYPE=47`）**：
   - 从物理页池划拨 `1..=64` 连续物理页并绑定 `RIGHT_RETYPE | RIGHT_DONATE`。
   - 支持原子重类型为 `OBJ_FRAME`（直接晋升 1 物理页）、`OBJ_UNTYPED`（派生树子区域分割）、`OBJ_AS`（直接消耗 2 页作 Sv39 root+L1）、`OBJ_ENDPOINT`（每 4 KiB slab 页支撑 4 端点）与 `OBJ_NOTIFICATION`（每 4 KiB slab 页支撑 8 通知）。
   - slab 页采用 `slab_ref_inc`/`slab_ref_dec` 独立引用计数：当 Untyped 释放开放 slab 且该 slab 支撑的全部对象均销毁后，物理页自动归还页池；Untyped 自身销毁时回收全部未重类型余页。
2. **新增完整结构化记账 `SYS_ACCOUNTING_INFO=48`**：返回 128 字节 `AccountingInfo`（`abi_version`、全部 8 类对象池计数、`arena_pages_used/total`、`user_frames_used`、`pt_pages_used`、`banked_frames`、`untyped_pages_reserved` 及 `kernel_static_bytes`）。旧 `SYS_ACCOUNTING=45` 保留兼容并对字节字段做安全钳位。
3. **用户态零拷贝多帧共享环 `sdk::ring`**：完全在用户态基于 1 控制页 + 4 数据页（16 KiB 环形缓冲）与通知门铃构建无锁 `Acquire`/`Release` SPSC 数据平面，支撑跨地址空间多 KiB 批量零拷贝传输。

## 证据与边界

- U-mode `mem_service` 仅持 `Untyped(8)`（零 bootstrap authority），实现每客户端配额策略与 Frame/Endpoint 重类型交付，结束前后 `AccountingInfo` 全部 16 字段零泄漏。
- U-mode `ring_client`/`ring_service` 经 4 帧共享环零拷贝传输 32 KiB 并校验和通过、零泄漏。
- 固定对象描述符数组大小仍由编译期上限界定（作为静态 BSS 计入 `kernel_static_bytes`），通过 Untyped 页级 slab 预算实现可耗尽、可回收的用户供给策略。
