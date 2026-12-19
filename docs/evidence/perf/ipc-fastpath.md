# Lock bypass for read-only observations: before/after

Date: 2026-12-19. Environment: QEMU `virt`, RV64, 128 MiB, 10 MHz virtual
timebase; U-mode `SYS_HARTID`/`SYS_RDTIME` are the measurement path. These are
QEMU-relative virtual ticks, not hardware cycle claims. Each configuration was
measured three times with `scripts/bench-ipc.sh` on the unchanged regression
suite; the full outputs are [before](ipc-before-fastpath.md) and
[after](ipc-after-fastpath.md).

## Change

`SYS_HARTID` and `SYS_RDTIME` read only the calling hart id or the monotonic
time CSR and mutate no kernel object. `trap_handler` now completes exactly
these two U-mode ecalls directly and advances `sepc` by one instruction. All
other syscalls, including notification, RPC, mapping and capability changes,
still enter the existing global-lock path. S-mode interrupts and the timer/IPI
preemption path are unchanged; a pending kill is observed on the next timer
or IPI trap, just as for a task that stays in user code.

## Results — empty_syscall_hartid, ns/op (4096 calls per run)

| harts | before runs | before median | after runs | after median | median reduction |
|---|---:|---:|---:|---:|---:|
| 1 | 774, 735, 779 | 774 | 415, 412, 363 | 412 | 46.8% |
| 2 | 883, 816, 823 | 823 | 358, 371, 360 | 360 | 56.3% |
| 4 | 1395, 1461, 1348 | 1395 | 419, 401, 402 | 402 | 71.2% |

Before the change the four-hart median was 1.80x the one-hart median for the
same read-only call; after it, the medians are 412, 360 and 402 ns/op. This is
evidence that independent read-only observations no longer serialize through
the shared object lock. It is not evidence that IPC, notification, RPC or
mapping scale independently: those paths remain global-lock serialized in
this increment.

The same benchmark's notification pair and call/reply numbers are preserved
in the raw reports; no target was claimed for them and their mixed same/cross
hart placement remains a limitation documented in the release audit.

## Verification

After the change: `QEMU_SMP_LIST="1 2 4" bash kernel/test-random.sh` rc=0;
`bash scripts/regression.sh all` rc=0 (smoke -smp1/2/4, eight four-hart stress
rounds, seven boot samples). The bench script itself asserts
`aista: bench-ipc-done` and `init: all checks passed` for every run.
