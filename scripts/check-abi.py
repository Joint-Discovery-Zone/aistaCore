#!/usr/bin/env python3
"""Fail when syscall numbers, docs, or dispatch handlers drift apart.

This checks names and numeric identities, not per-argument/per-error behaviour.
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
abi_src = (ROOT / "kernel/abi.rs").read_text(encoding="utf-8")
doc_src = (ROOT / "docs/MICROKERNEL.md").read_text(encoding="utf-8")
dispatch_parts = [(ROOT / "kernel/main.rs").read_text(encoding="utf-8")]
objects_dir = ROOT / "kernel/objects"
if objects_dir.is_dir():
    for path in sorted(objects_dir.glob("*.rs")):
        dispatch_parts.append(path.read_text(encoding="utf-8"))
elif (ROOT / "kernel/objects.rs").is_file():
    dispatch_parts.append((ROOT / "kernel/objects.rs").read_text(encoding="utf-8"))
dispatch_src = "\n".join(dispatch_parts)

abi = {}
for name, number in re.findall(r"pub const (SYS_[A-Z0-9_]+)\s*:\s*usize\s*=\s*(\d+)\s*;", abi_src):
    label = name.removeprefix("SYS_")
    if number in abi.values():
        sys.exit(f"ABI duplicate number {number}: {label}")
    abi[label] = int(number)


def fail(message):
    print(f"ABI_CHECK_FAIL: {message}", file=sys.stderr)
    sys.exit(1)


if not abi:
    fail("kernel/abi.rs 中没有解析到 SYS_* 常量")
try:
    section = doc_src.split("## 4. 系统调用 ABI", 1)[1].split("## 5.", 1)[0]
except IndexError:
    fail("docs/MICROKERNEL.md 缺少 §4 系统调用 ABI")
documented = {}
for line in section.splitlines():
    match = re.match(r"^\|\s*(\d+)\s*\|\s*([A-Z][A-Z0-9_]*)\s*\|", line)
    if not match:
        continue
    number, label = int(match.group(1)), match.group(2)
    if label in documented:
        fail(f"文档重复符号 {label}")
    if number in documented.values():
        fail(f"文档重复编号 {number}: {label}")
    documented[label] = number

if abi != documented:
    only_abi = sorted(set(abi) - set(documented))
    only_doc = sorted(set(documented) - set(abi))
    changed = sorted(k for k in set(abi) & set(documented) if abi[k] != documented[k])
    fail(f"abi.rs 与 §4 不一致: 仅源码={only_abi}, 仅文档={only_doc}, 编号不同={[(k, abi[k], documented[k]) for k in changed]}")

implemented = set(re.findall(r"\bSYS_([A-Z0-9_]+)\b[^\n]*?=>", dispatch_src))
missing = sorted(set(abi) - implemented)
if missing:
    fail(f"sys_dispatch 未分派: {missing}")

errors_abi = {name: int(value) for name, value in re.findall(r"pub const (ERR_[A-Z0-9_]+)\s*:\s*isize\s*=\s*(-?\d+)\s*;", abi_src)}
errors_doc = {name: int(value) for name, value in re.findall(r"^\|\s*(ERR_[A-Z0-9_]+)\s*\|\s*(-?\d+)\s*\|", section, re.M)}
if not errors_abi or errors_abi != errors_doc:
    fail(f"错误码与文档 §4.1 不一致: abi={errors_abi}, doc={errors_doc}")
print(f"ABI_CHECK_OK syscalls={len(abi)} numbers={min(abi.values())}..{max(abi.values())} dispatch={len(implemented)} errors={len(errors_abi)}")
