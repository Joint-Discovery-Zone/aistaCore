# ADR-0001：在现有 aistaCore 裸机内核上增量演进

- 状态：已接受（G0，2026-12-19）
- 背景：任务书要求独立完成 aistaCore，不移植 KokoraCore；基线已有可启动的 RV64 `no_std` 微内核并带能力/端点/通知/帧测试。
- 选择：保留 `kernel/` 主线，以纵向切片方式升级机制与测试；`src/`、`docs/KOKORA_AUDIT.md`、`docs/kokora/*` 明确为历史/外部参考，不参与内核能力统计。
- 拒绝替代：全盘重写会丢失已通过的隔离与生命周期基线；把旧宿主模型并入内核会混淆证据等级（R-29）。
- 证据：基线复跑见 [REQUIREMENTS.md](../REQUIREMENTS.md) 与 `docs/evidence/g0/`。
- 复审条件：出现无法增量消化的架构冲突时，再以 ADR 决定替换而非删除回归。

