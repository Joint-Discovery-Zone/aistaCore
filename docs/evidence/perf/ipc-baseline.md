# QEMU U-mode syscall and RPC microbenchmark

- date=2026-12-19T11:41:23+08:00
- git=064244b888fb5d2b7da377d0833daf144e91995f
- qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
- environment: QEMU virt, 128 MiB, RISC-V timebase 10 MHz (100 ns/tick)
- clock: monotonic `SYS_RDTIME` virtual ticks, not host wall-clock or real hardware cycles
- samples: empty syscall / immediate notification pair / uncontended yield: 4096 loops per run; call/reply: 256 per-call latency samples per run
- repetitions: 3 per hart count; hart counts: 1 2 4
- `mticks_per_op` is milli-ticks/op (1000 ticks = 1 tick at this scale); `ns_per_op` converts ticks at 100 ns.
- call/reply `same_hart`/`cross_hart` classify the server reply hart against the caller hart before each call; placement is scheduler-observed, not pinned.
- absolute values are QEMU-relative; no hardware performance claim is made.

## smp=1 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=29782 mticks_per_op=7270 ns_per_op=727
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=170377 mticks_per_op=41595 ns_per_op=4159
BENCH yield_no_other_ready count=4096 total_ticks=140007 mticks_per_op=34181 ns_per_op=3418
BENCH call_reply count=256 total_ticks=117711 min_ticks=415 median_ticks=422 p95_ticks=528 max_ticks=3974 same_hart=256 cross_hart=0 throughput_calls_per_sec=21748
```

## smp=1 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=28788 mticks_per_op=7028 ns_per_op=702
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=170653 mticks_per_op=41663 ns_per_op=4166
BENCH yield_no_other_ready count=4096 total_ticks=141461 mticks_per_op=34536 ns_per_op=3453
BENCH call_reply count=256 total_ticks=114404 min_ticks=414 median_ticks=418 p95_ticks=613 max_ticks=2072 same_hart=256 cross_hart=0 throughput_calls_per_sec=22376
```

## smp=1 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=29466 mticks_per_op=7193 ns_per_op=719
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=170149 mticks_per_op=41540 ns_per_op=4154
BENCH yield_no_other_ready count=4096 total_ticks=138146 mticks_per_op=33727 ns_per_op=3372
BENCH call_reply count=256 total_ticks=116212 min_ticks=412 median_ticks=420 p95_ticks=654 max_ticks=1915 same_hart=256 cross_hart=0 throughput_calls_per_sec=22028
```

## smp=2 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=33422 mticks_per_op=8159 ns_per_op=815
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=189331 mticks_per_op=46223 ns_per_op=4622
BENCH yield_no_other_ready count=4096 total_ticks=159225 mticks_per_op=38873 ns_per_op=3887
BENCH call_reply count=256 total_ticks=125990 min_ticks=421 median_ticks=431 p95_ticks=572 max_ticks=7771 same_hart=255 cross_hart=1 throughput_calls_per_sec=20319
```

## smp=2 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=32632 mticks_per_op=7966 ns_per_op=796
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=186099 mticks_per_op=45434 ns_per_op=4543
BENCH yield_no_other_ready count=4096 total_ticks=150862 mticks_per_op=36831 ns_per_op=3683
BENCH call_reply count=256 total_ticks=116220 min_ticks=388 median_ticks=430 p95_ticks=599 max_ticks=1271 same_hart=255 cross_hart=1 throughput_calls_per_sec=22027
```

## smp=2 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=32367 mticks_per_op=7902 ns_per_op=790
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=183682 mticks_per_op=44844 ns_per_op=4484
BENCH yield_no_other_ready count=4096 total_ticks=154689 mticks_per_op=37765 ns_per_op=3776
BENCH call_reply count=256 total_ticks=116533 min_ticks=384 median_ticks=432 p95_ticks=620 max_ticks=1483 same_hart=256 cross_hart=0 throughput_calls_per_sec=21968
```

## smp=4 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=59067 mticks_per_op=14420 ns_per_op=1442
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=236052 mticks_per_op=57629 ns_per_op=5762
BENCH yield_no_other_ready count=4096 total_ticks=190158 mticks_per_op=46425 ns_per_op=4642
BENCH call_reply count=256 total_ticks=131195 min_ticks=402 median_ticks=455 p95_ticks=665 max_ticks=3186 same_hart=254 cross_hart=2 throughput_calls_per_sec=19512
```

## smp=4 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=54299 mticks_per_op=13256 ns_per_op=1325
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=238252 mticks_per_op=58166 ns_per_op=5816
BENCH yield_no_other_ready count=4096 total_ticks=177040 mticks_per_op=43222 ns_per_op=4322
BENCH call_reply count=256 total_ticks=126901 min_ticks=395 median_ticks=453 p95_ticks=684 max_ticks=2916 same_hart=255 cross_hart=1 throughput_calls_per_sec=20173
```

## smp=4 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=57212 mticks_per_op=13967 ns_per_op=1396
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=255150 mticks_per_op=62292 ns_per_op=6229
BENCH yield_no_other_ready count=4096 total_ticks=185946 mticks_per_op=45396 ns_per_op=4539
BENCH call_reply count=256 total_ticks=161315 min_ticks=405 median_ticks=456 p95_ticks=1194 max_ticks=7423 same_hart=255 cross_hart=1 throughput_calls_per_sec=15869
```

BENCH_IPC_OK harts=[1 2 4] runs=3
