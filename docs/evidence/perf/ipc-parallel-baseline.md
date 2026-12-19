# QEMU U-mode syscall and RPC microbenchmark

- date=2026-12-19T14:07:22+08:00
- git=314a8c72d8df74d5fe7e34cd91ad1b5c061eda62
- qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
- environment: QEMU virt, 128 MiB, RISC-V timebase 10 MHz (100 ns/tick)
- clock: monotonic `SYS_RDTIME` virtual ticks, not host wall-clock or real hardware cycles
- samples: empty syscall / immediate notification pair / uncontended yield: 4096 loops per run; call/reply: 256 per-call latency samples per run; parallel RPC: one and four independent client/server pairs, 128 calls per client, from a shared start barrier
- repetitions: 3 per hart count; hart counts: 1 2 4
- `mticks_per_op` is milli-ticks/op (1000 ticks = 1 tick at this scale); `ns_per_op` converts ticks at 100 ns.
- call/reply `same_hart`/`cross_hart` classify the server reply hart against the caller hart before each call; placement is scheduler-observed, not pinned; parallel `*_hart_mask` records every hart actually observed and `span_ticks` covers barrier release through all exits (one QEMU timebase, scheduler-dependent).
- absolute values are QEMU-relative; no hardware performance claim is made.

## smp=1 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=14661 mticks_per_op=3579 ns_per_op=357
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=190142 mticks_per_op=46421 ns_per_op=4642
BENCH yield_no_other_ready count=4096 total_ticks=143951 mticks_per_op=35144 ns_per_op=3514
BENCH call_reply count=256 total_ticks=120442 min_ticks=425 median_ticks=429 p95_ticks=612 max_ticks=3071 same_hart=256 cross_hart=0 throughput_calls_per_sec=21255
BENCH parallel_client worker=0 count=128 total_ticks=60276 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=70350 calls_per_sec=18194
BENCH parallel_client worker=1 count=128 total_ticks=240803 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=247705 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=255979 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=265694 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=274728 calls_per_sec=18636
```

## smp=1 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=14887 mticks_per_op=3634 ns_per_op=363
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=186576 mticks_per_op=45550 ns_per_op=4555
BENCH yield_no_other_ready count=4096 total_ticks=148708 mticks_per_op=36305 ns_per_op=3630
BENCH call_reply count=256 total_ticks=122642 min_ticks=434 median_ticks=437 p95_ticks=534 max_ticks=3855 same_hart=256 cross_hart=0 throughput_calls_per_sec=20873
BENCH parallel_client worker=0 count=128 total_ticks=62379 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=72313 calls_per_sec=17700
BENCH parallel_client worker=0 count=128 total_ticks=231199 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=238605 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=245117 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=250545 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=261812 calls_per_sec=19556
```

## smp=1 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=15090 mticks_per_op=3684 ns_per_op=368
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=185428 mticks_per_op=45270 ns_per_op=4527
BENCH yield_no_other_ready count=4096 total_ticks=156248 mticks_per_op=38146 ns_per_op=3814
BENCH call_reply count=256 total_ticks=119348 min_ticks=423 median_ticks=429 p95_ticks=594 max_ticks=2875 same_hart=256 cross_hart=0 throughput_calls_per_sec=21449
BENCH parallel_client worker=0 count=128 total_ticks=64343 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=74406 calls_per_sec=17202
BENCH parallel_client worker=0 count=128 total_ticks=238941 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=249185 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=259292 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=269242 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=283652 calls_per_sec=18050
```

## smp=2 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=14251 mticks_per_op=3479 ns_per_op=347
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=198344 mticks_per_op=48423 ns_per_op=4842
BENCH yield_no_other_ready count=4096 total_ticks=154495 mticks_per_op=37718 ns_per_op=3771
BENCH call_reply count=256 total_ticks=122844 min_ticks=420 median_ticks=425 p95_ticks=509 max_ticks=4712 same_hart=256 cross_hart=0 throughput_calls_per_sec=20839
BENCH parallel_client worker=0 count=128 total_ticks=60250 caller_hart_mask=3 reply_hart_mask=3 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=1 calls=128 span_ticks=71820 calls_per_sec=17822
BENCH parallel_client worker=3 count=128 total_ticks=215348 caller_hart_mask=3 reply_hart_mask=3 same_hart=41 cross_hart=87
BENCH parallel_client worker=2 count=128 total_ticks=216416 caller_hart_mask=3 reply_hart_mask=3 same_hart=44 cross_hart=84
BENCH parallel_client worker=1 count=128 total_ticks=226359 caller_hart_mask=3 reply_hart_mask=3 same_hart=44 cross_hart=84
BENCH parallel_client worker=0 count=128 total_ticks=227599 caller_hart_mask=3 reply_hart_mask=3 same_hart=46 cross_hart=82
BENCH_PARALLEL workers=4 calls=512 span_ticks=240567 calls_per_sec=21283
```

## smp=2 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=18435 mticks_per_op=4500 ns_per_op=450
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=207330 mticks_per_op=50617 ns_per_op=5061
BENCH yield_no_other_ready count=4096 total_ticks=150159 mticks_per_op=36659 ns_per_op=3665
BENCH call_reply count=256 total_ticks=126960 min_ticks=420 median_ticks=425 p95_ticks=686 max_ticks=5125 same_hart=256 cross_hart=0 throughput_calls_per_sec=20163
BENCH parallel_client worker=0 count=128 total_ticks=67288 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=78187 calls_per_sec=16371
BENCH parallel_client worker=3 count=128 total_ticks=214120 caller_hart_mask=3 reply_hart_mask=3 same_hart=46 cross_hart=82
BENCH parallel_client worker=1 count=128 total_ticks=221735 caller_hart_mask=3 reply_hart_mask=3 same_hart=41 cross_hart=87
BENCH parallel_client worker=2 count=128 total_ticks=222891 caller_hart_mask=3 reply_hart_mask=3 same_hart=42 cross_hart=86
BENCH parallel_client worker=0 count=128 total_ticks=233111 caller_hart_mask=3 reply_hart_mask=3 same_hart=46 cross_hart=82
BENCH_PARALLEL workers=4 calls=512 span_ticks=241834 calls_per_sec=21171
```

## smp=2 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=19077 mticks_per_op=4657 ns_per_op=465
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=196475 mticks_per_op=47967 ns_per_op=4796
BENCH yield_no_other_ready count=4096 total_ticks=152714 mticks_per_op=37283 ns_per_op=3728
BENCH call_reply count=256 total_ticks=125196 min_ticks=416 median_ticks=431 p95_ticks=609 max_ticks=4579 same_hart=255 cross_hart=1 throughput_calls_per_sec=20447
BENCH parallel_client worker=0 count=128 total_ticks=60867 caller_hart_mask=3 reply_hart_mask=3 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=1 calls=128 span_ticks=71397 calls_per_sec=17927
BENCH parallel_client worker=2 count=128 total_ticks=212444 caller_hart_mask=3 reply_hart_mask=3 same_hart=46 cross_hart=82
BENCH parallel_client worker=1 count=128 total_ticks=222367 caller_hart_mask=3 reply_hart_mask=3 same_hart=45 cross_hart=83
BENCH parallel_client worker=0 count=128 total_ticks=223639 caller_hart_mask=3 reply_hart_mask=3 same_hart=42 cross_hart=86
BENCH parallel_client worker=3 count=128 total_ticks=233517 caller_hart_mask=3 reply_hart_mask=3 same_hart=46 cross_hart=82
BENCH_PARALLEL workers=4 calls=512 span_ticks=242246 calls_per_sec=21135
```

## smp=4 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=21264 mticks_per_op=5191 ns_per_op=519
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=286161 mticks_per_op=69863 ns_per_op=6986
BENCH yield_no_other_ready count=4096 total_ticks=178826 mticks_per_op=43658 ns_per_op=4365
BENCH call_reply count=256 total_ticks=129224 min_ticks=424 median_ticks=453 p95_ticks=679 max_ticks=2618 same_hart=253 cross_hart=3 throughput_calls_per_sec=19810
BENCH parallel_client worker=0 count=128 total_ticks=63368 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=76250 calls_per_sec=16786
BENCH parallel_client worker=3 count=128 total_ticks=204115 caller_hart_mask=15 reply_hart_mask=15 same_hart=86 cross_hart=42
BENCH parallel_client worker=2 count=128 total_ticks=224452 caller_hart_mask=15 reply_hart_mask=15 same_hart=73 cross_hart=55
BENCH parallel_client worker=0 count=128 total_ticks=244477 caller_hart_mask=15 reply_hart_mask=15 same_hart=78 cross_hart=50
BENCH parallel_client worker=1 count=128 total_ticks=262042 caller_hart_mask=15 reply_hart_mask=15 same_hart=79 cross_hart=49
BENCH_PARALLEL workers=4 calls=512 span_ticks=276334 calls_per_sec=18528
```

## smp=4 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=20342 mticks_per_op=4966 ns_per_op=496
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=267798 mticks_per_op=65380 ns_per_op=6538
BENCH yield_no_other_ready count=4096 total_ticks=201274 mticks_per_op=49139 ns_per_op=4913
BENCH call_reply count=256 total_ticks=147363 min_ticks=437 median_ticks=473 p95_ticks=724 max_ticks=9121 same_hart=256 cross_hart=0 throughput_calls_per_sec=17372
BENCH parallel_client worker=0 count=128 total_ticks=72766 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=85775 calls_per_sec=14922
BENCH parallel_client worker=2 count=128 total_ticks=196378 caller_hart_mask=15 reply_hart_mask=15 same_hart=64 cross_hart=64
BENCH parallel_client worker=0 count=128 total_ticks=259067 caller_hart_mask=15 reply_hart_mask=15 same_hart=73 cross_hart=55
BENCH parallel_client worker=3 count=128 total_ticks=266777 caller_hart_mask=15 reply_hart_mask=15 same_hart=82 cross_hart=46
BENCH parallel_client worker=1 count=128 total_ticks=307189 caller_hart_mask=15 reply_hart_mask=15 same_hart=99 cross_hart=29
BENCH_PARALLEL workers=4 calls=512 span_ticks=318673 calls_per_sec=16066
```

## smp=4 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=34345 mticks_per_op=8385 ns_per_op=838
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=265242 mticks_per_op=64756 ns_per_op=6475
BENCH yield_no_other_ready count=4096 total_ticks=178440 mticks_per_op=43564 ns_per_op=4356
BENCH call_reply count=256 total_ticks=125822 min_ticks=415 median_ticks=441 p95_ticks=679 max_ticks=2540 same_hart=256 cross_hart=0 throughput_calls_per_sec=20346
BENCH parallel_client worker=0 count=128 total_ticks=63738 caller_hart_mask=15 reply_hart_mask=15 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=1 calls=128 span_ticks=73721 calls_per_sec=17362
BENCH parallel_client worker=3 count=128 total_ticks=189278 caller_hart_mask=15 reply_hart_mask=15 same_hart=77 cross_hart=51
BENCH parallel_client worker=2 count=128 total_ticks=211844 caller_hart_mask=15 reply_hart_mask=15 same_hart=75 cross_hart=53
BENCH parallel_client worker=0 count=128 total_ticks=225824 caller_hart_mask=15 reply_hart_mask=15 same_hart=74 cross_hart=54
BENCH parallel_client worker=1 count=128 total_ticks=242570 caller_hart_mask=15 reply_hart_mask=15 same_hart=81 cross_hart=47
BENCH_PARALLEL workers=4 calls=512 span_ticks=253642 calls_per_sec=20185
```

BENCH_IPC_OK harts=[1 2 4] runs=3
