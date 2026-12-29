#!/usr/bin/env bash
# Source this file to select a reproducible bare-metal toolchain on Linux or Windows (Git Bash).
_aista_repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Do not trust a stale absolute RUSTC inherited from an old shell/session.
if [ -n "${RUSTC:-}" ] && [ "${RUSTC#*/}" != "$RUSTC" ] && [ ! -x "$RUSTC" ]; then
  unset RUSTC
fi
if [ -z "${RUSTC:-}" ]; then
  for _candidate in \
    /opt/aista-rust-1.85.1-x86/tool/bin/rustc \
    /tmp/aista-rust-1.85.1-x86/tool/bin/rustc \
    "$HOME/.rustup/toolchains/1.85.1-x86_64-unknown-linux-gnu/bin/rustc" \
    "$HOME/.rustup/toolchains/1.85.1-x86_64-pc-windows-msvc/bin/rustc.exe" \
    "$HOME/.rustup/toolchains/1.85.1-x86_64-pc-windows-gnu/bin/rustc.exe"
  do
    if [ -x "$_candidate" ]; then RUSTC="$_candidate"; break; fi
  done
fi
if [ -n "${RUSTC:-}" ]; then export RUSTC; fi
_aista_rustc="${RUSTC:-$(command -v rustc || true)}"
if [ -z "${AISTA_NONE_SYSROOT:-}" ] && [ -n "$_aista_rustc" ]; then
  if "$_aista_rustc" --version 2>/dev/null | grep -q '^rustc 1\.85\.1 '; then
    if [ -d "$_aista_repo/vendor/rust-std-1.85.1/lib/rustlib/riscv64gc-unknown-none-elf/lib" ]; then
      export AISTA_NONE_SYSROOT="$_aista_repo/vendor/rust-std-1.85.1"
    else
      _sr="$("$_aista_rustc" --print sysroot 2>/dev/null | tr -d '\r')"
      if [ -n "$_sr" ]; then
        if command -v cygpath >/dev/null 2>&1; then _sr="$(cygpath -m "$_sr")"; fi
        export AISTA_NONE_SYSROOT="$_sr"
      fi
    fi
  fi
fi

# Auto-discover llvm-tools (rust-lld / llvm-objcopy) when system binutils are absent.
if [ -n "$_aista_rustc" ]; then
  _sr_host="$("$_aista_rustc" --print sysroot 2>/dev/null | tr -d '\r')"
  if command -v cygpath >/dev/null 2>&1 && [ -n "$_sr_host" ]; then _sr_host="$(cygpath -u "$_sr_host")"; fi
  if [ -z "${LD_LLD:-}" ] && ! command -v ld.lld >/dev/null 2>&1; then
    for _lld in "$_sr_host"/lib/rustlib/*/bin/rust-lld "$_sr_host"/lib/rustlib/*/bin/rust-lld.exe; do
      if [ -x "$_lld" ]; then export LD_LLD="$_lld"; break; fi
    done
  fi
  if [ -z "${OBJCOPY:-}" ] && ! command -v riscv64-linux-gnu-objcopy >/dev/null 2>&1; then
    for _oc in "$_sr_host"/lib/rustlib/*/bin/llvm-objcopy "$_sr_host"/lib/rustlib/*/bin/llvm-objcopy.exe; do
      if [ -x "$_oc" ]; then export OBJCOPY="$_oc"; break; fi
    done
  fi
fi

# Auto-discover QEMU when not on default PATH (e.g., portable Windows xPack install).
if [ -z "${QEMU:-}" ] && ! command -v qemu-system-riscv64 >/dev/null 2>&1; then
  for _q in \
    "$HOME"/tools/qemu-riscv/*/bin/qemu-system-riscv64.exe \
    "/c/Program Files/qemu/qemu-system-riscv64.exe"
  do
    if [ -x "$_q" ]; then export QEMU="$_q"; break; fi
  done
fi

# Auto-discover Python 3.
if [ -z "${PYTHON:-}" ]; then
  if command -v python3 >/dev/null 2>&1 && python3 --version >/dev/null 2>&1; then
    export PYTHON=python3
  elif command -v python >/dev/null 2>&1 && python --version >/dev/null 2>&1; then
    export PYTHON=python
  fi
fi

# Convert MSYS/Git-Bash paths to native OS paths for native Windows tools (QEMU, rustc).
aista_native_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -m "$1"
  else
    printf '%s\n' "$1"
  fi
}

unset _aista_repo _candidate _aista_rustc _sr _sr_host _lld _oc _q
