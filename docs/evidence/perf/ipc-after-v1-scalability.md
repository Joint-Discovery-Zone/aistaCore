# QEMU U-mode syscall and RPC microbenchmark

- date=2026-12-29T13:37:11+08:00
- git=e6048cc7ce9edf531b668039c9ca0b91c88dfe2d
- qemu=xPack QEMU emulator version 9.2.4
- environment: QEMU virt, 128 MiB, RISC-V timebase 10 MHz (100 ns/tick)
- clock: monotonic `SYS_RDTIME` virtual ticks, not host wall-clock or real hardware cycles
- samples: empty syscall / immediate notification pair / uncontended yield: 4096 loops per run; call/reply: 256 per-call latency samples per run; parallel RPC: one and four independent client/server pairs, 128 calls per client, from a shared start barrier
- repetitions: 3 per hart count; hart counts: 1 2 4
- `mticks_per_op` is milli-ticks/op (1000 ticks = 1 tick at this scale); `ns_per_op` converts ticks at 100 ns.
- call/reply `same_hart`/`cross_hart` classify the server reply hart against the caller hart before each call; placement is scheduler-observed, not pinned; parallel `*_hart_mask` records every hart actually observed and `span_ticks` covers barrier release through all exits (one QEMU timebase, scheduler-dependent).
- absolute values are QEMU-relative; no hardware performance claim is made.

## smp=1 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=20683 mticks_per_op=5049 ns_per_op=504
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=87900 mticks_per_op=21459 ns_per_op=2145
BENCH yield_no_other_ready count=4096 total_ticks=30578 mticks_per_op=7465 ns_per_op=746
BENCH call_reply count=256 total_ticks=66510 min_ticks=216 median_ticks=220 p95_ticks=256 max_ticks=3700 same_hart=256 cross_hart=0 throughput_calls_per_sec=38490
BENCH parallel_client worker=0 count=128 total_ticks=32755 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=46225 calls_per_sec=27690
BENCH parallel_client worker=0 count=128 total_ticks=156020 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=166999 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=178800 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=177734 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=205268 calls_per_sec=24943
```

## smp=1 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=20544 mticks_per_op=5015 ns_per_op=501
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=89352 mticks_per_op=21814 ns_per_op=2181
BENCH yield_no_other_ready count=4096 total_ticks=29237 mticks_per_op=7137 ns_per_op=713
BENCH call_reply count=256 total_ticks=65418 min_ticks=207 median_ticks=210 p95_ticks=283 max_ticks=3502 same_hart=256 cross_hart=0 throughput_calls_per_sec=39132
BENCH parallel_client worker=0 count=128 total_ticks=30997 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=44056 calls_per_sec=29053
BENCH parallel_client worker=0 count=128 total_ticks=138338 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=148776 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=158845 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=168772 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=183992 calls_per_sec=27827
```

## smp=1 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=20562 mticks_per_op=5020 ns_per_op=502
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=86565 mticks_per_op=21134 ns_per_op=2113
BENCH yield_no_other_ready count=4096 total_ticks=29821 mticks_per_op=7280 ns_per_op=728
BENCH call_reply count=256 total_ticks=64229 min_ticks=211 median_ticks=214 p95_ticks=239 max_ticks=3278 same_hart=256 cross_hart=0 throughput_calls_per_sec=39857
BENCH parallel_client worker=0 count=128 total_ticks=31788 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=44825 calls_per_sec=28555
BENCH parallel_client worker=0 count=128 total_ticks=143642 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=154357 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=167064 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=173794 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=193279 calls_per_sec=26490
```

## smp=2 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=31286 mticks_per_op=7638 ns_per_op=763
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=163864 mticks_per_op=40005 ns_per_op=4000
BENCH yield_no_other_ready count=4096 total_ticks=72382 mticks_per_op=17671 ns_per_op=1767
BENCH call_reply count=256 total_ticks=66980 min_ticks=217 median_ticks=224 p95_ticks=254 max_ticks=5520 same_hart=256 cross_hart=0 throughput_calls_per_sec=38220
BENCH parallel_client worker=0 count=128 total_ticks=34582 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=50060 calls_per_sec=25569
BENCH parallel_client worker=1 count=128 total_ticks=76760 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=78947 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=92550 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=97260 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=115322 calls_per_sec=44397
```

## smp=2 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=22620 mticks_per_op=5522 ns_per_op=552
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=113236 mticks_per_op=27645 ns_per_op=2764
BENCH yield_no_other_ready count=4096 total_ticks=65940 mticks_per_op=16098 ns_per_op=1609
BENCH call_reply count=256 total_ticks=60917 min_ticks=215 median_ticks=219 p95_ticks=229 max_ticks=2957 same_hart=256 cross_hart=0 throughput_calls_per_sec=42024
BENCH parallel_client worker=0 count=128 total_ticks=29280 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=43702 calls_per_sec=29289
BENCH parallel_client worker=0 count=128 total_ticks=79068 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=81799 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=94819 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=97625 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=117911 calls_per_sec=43422
```

## smp=2 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=21071 mticks_per_op=5144 ns_per_op=514
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=96952 mticks_per_op=23669 ns_per_op=2366
BENCH yield_no_other_ready count=4096 total_ticks=70537 mticks_per_op=17220 ns_per_op=1722
BENCH call_reply count=256 total_ticks=60803 min_ticks=214 median_ticks=219 p95_ticks=238 max_ticks=2785 same_hart=256 cross_hart=0 throughput_calls_per_sec=42103
BENCH parallel_client worker=0 count=128 total_ticks=33167 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=47993 calls_per_sec=26670
BENCH parallel_client worker=2 count=128 total_ticks=99860 caller_hart_mask=3 reply_hart_mask=3 same_hart=127 cross_hart=1
BENCH parallel_client worker=3 count=128 total_ticks=102269 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=121336 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=135415 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=153133 calls_per_sec=33434
```

## smp=4 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=51355 mticks_per_op=12537 ns_per_op=1253
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=216476 mticks_per_op=52850 ns_per_op=5285
BENCH yield_no_other_ready count=4096 total_ticks=79952 mticks_per_op=19519 ns_per_op=1951
BENCH call_reply count=256 total_ticks=71630 min_ticks=224 median_ticks=245 p95_ticks=314 max_ticks=2684 same_hart=256 cross_hart=0 throughput_calls_per_sec=35739
BENCH parallel_client worker=0 count=128 total_ticks=37308 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=50734 calls_per_sec=25229
BENCH parallel_client worker=2 count=128 total_ticks=35402 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=51359 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=63265 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=83579 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=98731 calls_per_sec=51858
```

## smp=4 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=92190 mticks_per_op=22507 ns_per_op=2250
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=469246 mticks_per_op=114562 ns_per_op=11456
BENCH yield_no_other_ready count=4096 total_ticks=135908 mticks_per_op=33180 ns_per_op=3318
BENCH call_reply count=256 total_ticks=130894 min_ticks=260 median_ticks=402 p95_ticks=858 max_ticks=5811 same_hart=256 cross_hart=0 throughput_calls_per_sec=19557
BENCH parallel_client worker=0 count=128 total_ticks=52165 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=75961 calls_per_sec=16850
BENCH parallel_client worker=1 count=128 total_ticks=54829 caller_hart_mask=15 reply_hart_mask=15 same_hart=127 cross_hart=1
BENCH parallel_client worker=2 count=128 total_ticks=70710 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=76623 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=73303 caller_hart_mask=15 reply_hart_mask=15 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=4 calls=512 span_ticks=110037 calls_per_sec=46529
```

## smp=4 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=52223 mticks_per_op=12749 ns_per_op=1274
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=200844 mticks_per_op=49034 ns_per_op=4903
BENCH yield_no_other_ready count=4096 total_ticks=97586 mticks_per_op=23824 ns_per_op=2382
BENCH call_reply count=256 total_ticks=74558 min_ticks=223 median_ticks=240 p95_ticks=326 max_ticks=4150 same_hart=256 cross_hart=0 throughput_calls_per_sec=34335
BENCH parallel_client worker=0 count=128 total_ticks=34129 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=51188 calls_per_sec=25005
BENCH parallel_client worker=3 count=128 total_ticks=33872 caller_hart_mask=15 reply_hart_mask=15 same_hart=127 cross_hart=1
BENCH parallel_client worker=2 count=128 total_ticks=47180 caller_hart_mask=15 reply_hart_mask=15 same_hart=127 cross_hart=1
BENCH parallel_client worker=1 count=128 total_ticks=65428 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=69682 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=115963 calls_per_sec=44152
```

BENCH_IPC_OK harts=[1 2 4] runs=3
