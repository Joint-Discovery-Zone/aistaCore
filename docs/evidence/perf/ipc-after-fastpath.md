# QEMU U-mode syscall and RPC microbenchmark

- date=2026-12-19T12:42:52+08:00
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
BENCH empty_syscall_hartid count=4096 total_ticks=17000 mticks_per_op=4150 ns_per_op=415
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=189019 mticks_per_op=46147 ns_per_op=4614
BENCH yield_no_other_ready count=4096 total_ticks=149418 mticks_per_op=36479 ns_per_op=3647
BENCH call_reply count=256 total_ticks=119602 min_ticks=414 median_ticks=419 p95_ticks=623 max_ticks=3348 same_hart=256 cross_hart=0 throughput_calls_per_sec=21404
```

## smp=1 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=16893 mticks_per_op=4124 ns_per_op=412
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=183368 mticks_per_op=44767 ns_per_op=4476
BENCH yield_no_other_ready count=4096 total_ticks=144488 mticks_per_op=35275 ns_per_op=3527
BENCH call_reply count=256 total_ticks=116139 min_ticks=411 median_ticks=418 p95_ticks=592 max_ticks=2888 same_hart=256 cross_hart=0 throughput_calls_per_sec=22042
```

## smp=1 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=14884 mticks_per_op=3633 ns_per_op=363
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=183437 mticks_per_op=44784 ns_per_op=4478
BENCH yield_no_other_ready count=4096 total_ticks=148780 mticks_per_op=36323 ns_per_op=3632
BENCH call_reply count=256 total_ticks=119240 min_ticks=412 median_ticks=417 p95_ticks=527 max_ticks=3892 same_hart=256 cross_hart=0 throughput_calls_per_sec=21469
```

## smp=2 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=14704 mticks_per_op=3589 ns_per_op=358
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=202325 mticks_per_op=49395 ns_per_op=4939
BENCH yield_no_other_ready count=4096 total_ticks=164520 mticks_per_op=40166 ns_per_op=4016
BENCH call_reply count=256 total_ticks=118799 min_ticks=403 median_ticks=411 p95_ticks=549 max_ticks=5382 same_hart=255 cross_hart=1 throughput_calls_per_sec=21549
```

## smp=2 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=15223 mticks_per_op=3716 ns_per_op=371
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=223201 mticks_per_op=54492 ns_per_op=5449
BENCH yield_no_other_ready count=4096 total_ticks=158328 mticks_per_op=38654 ns_per_op=3865
BENCH call_reply count=256 total_ticks=117183 min_ticks=394 median_ticks=414 p95_ticks=561 max_ticks=4234 same_hart=254 cross_hart=2 throughput_calls_per_sec=21846
```

## smp=2 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=14748 mticks_per_op=3600 ns_per_op=360
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=209650 mticks_per_op=51184 ns_per_op=5118
BENCH yield_no_other_ready count=4096 total_ticks=161302 mticks_per_op=39380 ns_per_op=3938
BENCH call_reply count=256 total_ticks=124990 min_ticks=404 median_ticks=415 p95_ticks=617 max_ticks=8952 same_hart=255 cross_hart=1 throughput_calls_per_sec=20481
```

## smp=4 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=17165 mticks_per_op=4190 ns_per_op=419
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=257805 mticks_per_op=62940 ns_per_op=6294
BENCH yield_no_other_ready count=4096 total_ticks=183958 mticks_per_op=44911 ns_per_op=4491
BENCH call_reply count=256 total_ticks=125193 min_ticks=393 median_ticks=431 p95_ticks=594 max_ticks=3682 same_hart=254 cross_hart=2 throughput_calls_per_sec=20448
```

## smp=4 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=16462 mticks_per_op=4019 ns_per_op=401
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=259678 mticks_per_op=63397 ns_per_op=6339
BENCH yield_no_other_ready count=4096 total_ticks=192687 mticks_per_op=47042 ns_per_op=4704
BENCH call_reply count=256 total_ticks=129629 min_ticks=416 median_ticks=443 p95_ticks=681 max_ticks=5376 same_hart=254 cross_hart=2 throughput_calls_per_sec=19748
```

## smp=4 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=16489 mticks_per_op=4025 ns_per_op=402
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=241005 mticks_per_op=58839 ns_per_op=5883
BENCH yield_no_other_ready count=4096 total_ticks=182903 mticks_per_op=44654 ns_per_op=4465
BENCH call_reply count=256 total_ticks=123916 min_ticks=404 median_ticks=436 p95_ticks=675 max_ticks=3638 same_hart=254 cross_hart=2 throughput_calls_per_sec=20659
```

BENCH_IPC_OK harts=[1 2 4] runs=3
