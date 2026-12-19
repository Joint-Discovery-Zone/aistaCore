# QEMU U-mode syscall and RPC microbenchmark

- date=2026-12-19T12:42:19+08:00
- git=4c605de0cfac835c7f38abbae0fa85f803c0b3ea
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
BENCH empty_syscall_hartid count=4096 total_ticks=31705 mticks_per_op=7740 ns_per_op=774
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=187462 mticks_per_op=45767 ns_per_op=4576
BENCH yield_no_other_ready count=4096 total_ticks=153135 mticks_per_op=37386 ns_per_op=3738
BENCH call_reply count=256 total_ticks=124843 min_ticks=423 median_ticks=427 p95_ticks=616 max_ticks=3893 same_hart=256 cross_hart=0 throughput_calls_per_sec=20505
```

## smp=1 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=30139 mticks_per_op=7358 ns_per_op=735
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=180237 mticks_per_op=44003 ns_per_op=4400
BENCH yield_no_other_ready count=4096 total_ticks=146931 mticks_per_op=35871 ns_per_op=3587
BENCH call_reply count=256 total_ticks=119075 min_ticks=420 median_ticks=428 p95_ticks=561 max_ticks=3300 same_hart=256 cross_hart=0 throughput_calls_per_sec=21499
```

## smp=1 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=31929 mticks_per_op=7795 ns_per_op=779
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=183005 mticks_per_op=44678 ns_per_op=4467
BENCH yield_no_other_ready count=4096 total_ticks=143835 mticks_per_op=35115 ns_per_op=3511
BENCH call_reply count=256 total_ticks=119876 min_ticks=420 median_ticks=427 p95_ticks=612 max_ticks=3631 same_hart=256 cross_hart=0 throughput_calls_per_sec=21355
```

## smp=2 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=36204 mticks_per_op=8838 ns_per_op=883
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=196435 mticks_per_op=47957 ns_per_op=4795
BENCH yield_no_other_ready count=4096 total_ticks=165002 mticks_per_op=40283 ns_per_op=4028
BENCH call_reply count=256 total_ticks=118629 min_ticks=392 median_ticks=440 p95_ticks=580 max_ticks=1438 same_hart=256 cross_hart=0 throughput_calls_per_sec=21579
```

## smp=2 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=33428 mticks_per_op=8161 ns_per_op=816
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=202606 mticks_per_op=49464 ns_per_op=4946
BENCH yield_no_other_ready count=4096 total_ticks=170386 mticks_per_op=41598 ns_per_op=4159
BENCH call_reply count=256 total_ticks=129338 min_ticks=403 median_ticks=449 p95_ticks=616 max_ticks=4109 same_hart=256 cross_hart=0 throughput_calls_per_sec=19793
```

## smp=2 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=33742 mticks_per_op=8237 ns_per_op=823
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=212984 mticks_per_op=51998 ns_per_op=5199
BENCH yield_no_other_ready count=4096 total_ticks=160611 mticks_per_op=39211 ns_per_op=3921
BENCH call_reply count=256 total_ticks=128907 min_ticks=391 median_ticks=437 p95_ticks=586 max_ticks=4163 same_hart=255 cross_hart=1 throughput_calls_per_sec=19859
```

## smp=4 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=57163 mticks_per_op=13955 ns_per_op=1395
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=258687 mticks_per_op=63156 ns_per_op=6315
BENCH yield_no_other_ready count=4096 total_ticks=179404 mticks_per_op=43799 ns_per_op=4379
BENCH call_reply count=256 total_ticks=137334 min_ticks=413 median_ticks=464 p95_ticks=703 max_ticks=5196 same_hart=255 cross_hart=1 throughput_calls_per_sec=18640
```

## smp=4 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=59860 mticks_per_op=14614 ns_per_op=1461
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=258291 mticks_per_op=63059 ns_per_op=6305
BENCH yield_no_other_ready count=4096 total_ticks=199561 mticks_per_op=48720 ns_per_op=4872
BENCH call_reply count=256 total_ticks=152450 min_ticks=448 median_ticks=510 p95_ticks=818 max_ticks=5558 same_hart=255 cross_hart=1 throughput_calls_per_sec=16792
```

## smp=4 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=55241 mticks_per_op=13486 ns_per_op=1348
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=237309 mticks_per_op=57936 ns_per_op=5793
BENCH yield_no_other_ready count=4096 total_ticks=177321 mticks_per_op=43291 ns_per_op=4329
BENCH call_reply count=256 total_ticks=132531 min_ticks=407 median_ticks=463 p95_ticks=654 max_ticks=3549 same_hart=256 cross_hart=0 throughput_calls_per_sec=19316
```

BENCH_IPC_OK harts=[1 2 4] runs=3
