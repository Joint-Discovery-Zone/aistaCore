# Clean-clone independent suites — 2026-12-19

Fresh `git clone -q /home/aistaCore /tmp/aista-clean-r29`, committed HEAD `0b987da` (no working-tree files or build outputs copied). Commands run in the clone; all returned exit status 0.

| Suite | Command | Observed result |
|---|---|---|
| Deterministic RECV_REPLY fault | `bash kernel/test-fault.sh` | `FAULT_SUITE_OK harts=[1 2 4]` |
| External UART RX interrupt | `bash kernel/test-uart-rx.sh` | `UART_RX_OK smp=1/2/4 payload=b'uart-rx:ping\n' delegated_irq=10`; `UART_RX_SUITE_OK harts=[1 2 4]` |
| Cooperative migration observation | `bash kernel/test-migrate.sh` | `MIGRATE_SUITE_OK harts=[4]` |
| IPC latency/throughput benchmark | `bash scripts/bench-ipc.sh` | `BENCH_IPC_OK harts=[1 2 4] runs=3` |

Compressed raw command output is stored alongside. The benchmarks measure QEMU virtual ticks plus host wall-clock environment dependencies; they are baseline observations, not proof of a performance optimization or physical-hardware latency. These focused suites are not part of `regression.sh all` and this run does not satisfy E3, exhaustive failure/random concurrency coverage, or final G7 sign-off.
