#!/usr/bin/env bash
# Source this file to select a reproducible bare-metal toolchain.
_aista_repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Do not trust a stale absolute RUSTC inherited from an old shell/session.
if [ -n "${RUSTC:-}" ] && [ "${RUSTC#*/}" != "$RUSTC" ] && [ ! -x "$RUSTC" ]; then
  unset RUSTC
fi
if [ -z "${RUSTC:-}" ]; then
  for _candidate in \
    /opt/aista-rust-1.85.1-x86/tool/bin/rustc \
    /tmp/aista-rust-1.85.1-x86/tool/bin/rustc
  do
    if [ -x "$_candidate" ]; then RUSTC="$_candidate"; break; fi
  done
fi
if [ -n "${RUSTC:-}" ]; then export RUSTC; fi
if [ -z "${AISTA_NONE_SYSROOT:-}" ]; then
  _aista_rustc="${RUSTC:-$(command -v rustc || true)}"
  if [ -n "$_aista_rustc" ] && "$_aista_rustc" --version 2>/dev/null | grep -q '^rustc 1\.85\.1 '; then
    export AISTA_NONE_SYSROOT="${AISTA_NONE_SYSROOT:-$_aista_repo/vendor/rust-std-1.85.1}"
  fi
fi
unset _aista_repo _candidate _aista_rustc
