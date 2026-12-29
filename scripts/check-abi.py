#!/usr/bin/env python3
"""Fail when syscall numbers, error codes, rights, docs, or dispatch handlers drift apart.

Machine-checks the single source of truth (`kernel/abi.rs`) against:
  - `docs/MICROKERNEL.md` (§4 syscall table & §4.1 error table)
  - `docs/ABI_MATRIX.md` (full v1.0.0 syscall, error, rights & AccountingInfo contract)
  - `kernel/objects/*.rs` + `kernel/main.rs` (kernel syscall dispatch arms)
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
abi_src = (ROOT / "kernel/abi.rs").read_text(encoding="utf-8")
doc_src = (ROOT / "docs/MICROKERNEL.md").read_text(encoding="utf-8")
matrix_path = ROOT / "docs/ABI_MATRIX.md"
matrix_src = matrix_path.read_text(encoding="utf-8") if matrix_path.is_file() else ""

dispatch_parts = [(ROOT / "kernel/main.rs").read_text(encoding="utf-8")]
objects_dir = ROOT / "kernel/objects"
if objects_dir.is_dir():
    for path in sorted(objects_dir.glob("*.rs")):
        dispatch_parts.append(path.read_text(encoding="utf-8"))
elif (ROOT / "kernel/objects.rs").is_file():
    dispatch_parts.append((ROOT / "kernel/objects.rs").read_text(encoding="utf-8"))
dispatch_src = "\n".join(dispatch_parts)


def fail(message: str) -> None:
    print(f"ABI_CHECK_FAIL: {message}", file=sys.stderr)
    sys.exit(1)


# 1. Parse SYS_* constants from kernel/abi.rs
abi = {}
for name, number in re.findall(r"pub const (SYS_[A-Z0-9_]+)\s*:\s*usize\s*=\s*(\d+)\s*;", abi_src):
    label = name.removeprefix("SYS_")
    num = int(number)
    if num in abi.values():
        fail(f"ABI duplicate number {num}: {label}")
    abi[label] = num

if not abi:
    fail("kernel/abi.rs 中没有解析到 SYS_* 常量")


def parse_syscall_table(text: str, source_name: str) -> dict[str, int]:
    found = {}
    for line in text.splitlines():
        match = re.match(r"^\|\s*(\d+)\s*\|\s*([A-Z][A-Z0-9_]*)\s*\|", line)
        if not match:
            continue
        number, label = int(match.group(1)), match.group(2)
        if label in found:
            fail(f"{source_name} 重复符号 {label}")
        if number in found.values():
            fail(f"{source_name} 重复编号 {number}: {label}")
        found[label] = number
    return found


# 2. Verify docs/MICROKERNEL.md §4 syscall table
try:
    section = doc_src.split("## 4. 系统调用 ABI", 1)[1].split("## 5.", 1)[0]
except IndexError:
    fail("docs/MICROKERNEL.md 缺少 §4 系统调用 ABI")

documented = parse_syscall_table(section, "MICROKERNEL.md §4")
if abi != documented:
    only_abi = sorted(set(abi) - set(documented))
    only_doc = sorted(set(documented) - set(abi))
    changed = sorted(k for k in set(abi) & set(documented) if abi[k] != documented[k])
    fail(
        f"abi.rs 与 MICROKERNEL.md §4 不一致: 仅源码={only_abi}, 仅文档={only_doc}, 编号不同={[(k, abi[k], documented[k]) for k in changed]}"
    )

# 3. Verify kernel dispatch covers every SYS_*
implemented = set(re.findall(r"\bSYS_([A-Z0-9_]+)\b[^\n]*?=>", dispatch_src))
missing = sorted(set(abi) - implemented)
if missing:
    fail(f"sys_dispatch 未分派: {missing}")

# 4. Verify ERR_* constants against MICROKERNEL.md §4.1
errors_abi = {
    name: int(value)
    for name, value in re.findall(r"pub const (ERR_[A-Z0-9_]+)\s*:\s*isize\s*=\s*(-?\d+)\s*;", abi_src)
}
errors_doc = {
    name: int(value)
    for name, value in re.findall(r"^\|\s*(ERR_[A-Z0-9_]+)\s*\|\s*(-?\d+)\s*\|", section, re.M)
}
if not errors_abi or errors_abi != errors_doc:
    fail(f"错误码与 MICROKERNEL.md §4.1 不一致: abi={errors_abi}, doc={errors_doc}")

# 5. Verify RIGHTS, ABI_VERSION, AccountingInfo size, and full matrix in docs/ABI_MATRIX.md
rights_abi = {
    name: int(bit)
    for name, bit in re.findall(r"pub const (RIGHT_[A-Z0-9_]+)\s*:\s*usize\s*=\s*1\s*<<\s*(\d+)\s*;", abi_src)
}
if not matrix_src:
    fail("缺少 docs/ABI_MATRIX.md")

matrix_syscalls = parse_syscall_table(matrix_src, "ABI_MATRIX.md")
if abi != matrix_syscalls:
    only_abi = sorted(set(abi) - set(matrix_syscalls))
    only_mat = sorted(set(matrix_syscalls) - set(abi))
    fail(f"abi.rs 与 ABI_MATRIX.md 系统调用不一致: 仅源码={only_abi}, 仅矩阵={only_mat}")

errors_mat = {
    name: int(value)
    for name, value in re.findall(r"^\|\s*(ERR_[A-Z0-9_]+)\s*\|\s*(-?\d+)\s*\|", matrix_src, re.M)
}
if errors_abi != errors_mat:
    fail(f"错误码与 ABI_MATRIX.md 不一致: abi={errors_abi}, matrix={errors_mat}")

rights_mat = {
    name: int(bit)
    for name, bit in re.findall(r"^\|\s*(RIGHT_[A-Z0-9_]+)\s*\|\s*`1\s*<<\s*(\d+)`\s*\|", matrix_src, re.M)
}
if rights_abi != rights_mat:
    fail(f"权限位与 ABI_MATRIX.md 不一致: abi={rights_abi}, matrix={rights_mat}")

abi_ver_match = re.search(r"pub const ABI_VERSION\s*:\s*usize\s*=\s*(0x[0-9a-fA-F_]+)\s*;", abi_src)
if not abi_ver_match or abi_ver_match.group(1) not in matrix_src:
    fail("ABI_VERSION 未与 ABI_MATRIX.md 同步")
if "assert!(ACCOUNTING_INFO_SIZE == 128)" not in abi_src or "ACCOUNTING_INFO_SIZE = 128" not in matrix_src:
    fail("ACCOUNTING_INFO_SIZE 布局断言未同步")

print(
    f"ABI_CHECK_OK version={abi_ver_match.group(1)} syscalls={len(abi)} numbers={min(abi.values())}..{max(abi.values())} "
    f"dispatch={len(implemented)} errors={len(errors_abi)} rights={len(rights_abi)}"
)
