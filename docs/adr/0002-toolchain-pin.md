# ADR-0002：固定 rustc 1.85.1 与 vendored bare-metal sysroot

- 状态：已接受（G0，2026-12-19）
- 背景：宿主默认 `/opt/aista-rust/bin/rustc` 为 1.100.1，仅带 x86_64 std，不能链接仓库 `vendor/rust-std-1.85.1` 的 `riscv64gc-unknown-none-elf` core；且临时 `/tmp` 工具链不可持续。
- 选择：将 1.85.1 x86_64 工具链安装到 `/opt/aista-rust-1.85.1-x86/tool`，`scripts/aista-env.sh` 按环境变量 → `/opt` → `/tmp` → PATH 依次发现 `rustc`，版本为 1.85.1 时自动使用仓库 vendored target sysroot。内核/用户镜像不引入 libstd/crates.io。
- 拒绝替代：用 1.100.1 编译 1.85.1 core（metadata 不兼容）；需要 nightly 新语言特性的实现（无必要）。
- 证据：`scripts/regression.sh smoke` 的版本记录与通过日志。
- 复审条件：未来需要升级编译器时，一并重建并校验 riscv64 core，更新本 ADR。

