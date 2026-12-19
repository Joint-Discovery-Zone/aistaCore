# `scripts/regression.sh all` — `28c0192`

- 日期：2026-12-19；在既有工作树根目录执行 `bash scripts/regression.sh all`，退出码 0。
- 固定 rustc 1.85.1 / QEMU 8.2.2，`-smp 1/2/4` 普通 smoke 全过；四核 8/8 轮 stress 返回 `OK: -smp 4 online=4 harts_used=4`。
- 同次 boot 基准：`git=28c019230a234d113aceee1ac0564638bf1191ac`，7 样本 676, 679, 679, 694, 670, 678, 708 ms；min=670 median=679 mean=683 max=708 ms（含完整 init 的宿主墙钟，不是内核内部分解或硬件数据）。
- [原始日志](regression-28c0192.log.gz)；更新后的 boot 数值见 [boot-baseline.md](../perf/boot-baseline.md)。
- 本入口不包含随机风暴、cap churn、故障注入、迁移、UART RX 专项；这些各有独立脚本，详见发布审计的未关闭项。
