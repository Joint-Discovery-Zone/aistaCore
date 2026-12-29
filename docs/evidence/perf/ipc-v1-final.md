# QEMU U-mode syscall and RPC microbenchmark

- date=2026-12-29T14:03:43+08:00
- git=7522a4abd0e6effad7b7b266a7af77ae4a67133f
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
BENCH empty_syscall_hartid count=4096 total_ticks=19583 mticks_per_op=4781 ns_per_op=478
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=95167 mticks_per_op=23234 ns_per_op=2323
BENCH yield_no_other_ready count=4096 total_ticks=34425 mticks_per_op=8404 ns_per_op=840
BENCH call_reply count=256 total_ticks=75605 min_ticks=246 median_ticks=252 p95_ticks=287 max_ticks=4685 same_hart=256 cross_hart=0 throughput_calls_per_sec=33860
BENCH parallel_client worker=0 count=128 total_ticks=39899 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=54932 calls_per_sec=23301
BENCH parallel_client worker=0 count=128 total_ticks=160761 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=175227 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=185172 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=191243 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=209759 calls_per_sec=24408
```

## smp=1 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=20773 mticks_per_op=5071 ns_per_op=507
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=92443 mticks_per_op=22569 ns_per_op=2256
BENCH yield_no_other_ready count=4096 total_ticks=35325 mticks_per_op=8624 ns_per_op=862
BENCH call_reply count=256 total_ticks=71937 min_ticks=252 median_ticks=260 p95_ticks=277 max_ticks=3152 same_hart=256 cross_hart=0 throughput_calls_per_sec=35586
BENCH parallel_client worker=0 count=128 total_ticks=41306 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=55125 calls_per_sec=23219
BENCH parallel_client worker=1 count=128 total_ticks=165455 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=186186 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=197671 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=211801 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=226703 calls_per_sec=22584
```

## smp=1 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=19028 mticks_per_op=4645 ns_per_op=464
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=112785 mticks_per_op=27535 ns_per_op=2753
BENCH yield_no_other_ready count=4096 total_ticks=48020 mticks_per_op=11723 ns_per_op=1172
BENCH call_reply count=256 total_ticks=73323 min_ticks=250 median_ticks=260 p95_ticks=284 max_ticks=3890 same_hart=256 cross_hart=0 throughput_calls_per_sec=34914
BENCH parallel_client worker=0 count=128 total_ticks=37926 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=53739 calls_per_sec=23818
BENCH parallel_client worker=0 count=128 total_ticks=156943 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=166452 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=175357 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=186549 caller_hart_mask=1 reply_hart_mask=1 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=206429 calls_per_sec=24802
```

## smp=2 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=98518 mticks_per_op=24052 ns_per_op=2405
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=292901 mticks_per_op=71509 ns_per_op=7150
BENCH yield_no_other_ready count=4096 total_ticks=144930 mticks_per_op=35383 ns_per_op=3538
BENCH call_reply count=256 total_ticks=122686 min_ticks=291 median_ticks=415 p95_ticks=539 max_ticks=6441 same_hart=256 cross_hart=0 throughput_calls_per_sec=20866
BENCH parallel_client worker=0 count=128 total_ticks=53670 caller_hart_mask=3 reply_hart_mask=3 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=1 calls=128 span_ticks=74643 calls_per_sec=17148
BENCH parallel_client worker=0 count=128 total_ticks=112824 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=118428 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=140912 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=147537 caller_hart_mask=3 reply_hart_mask=3 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=4 calls=512 span_ticks=176952 calls_per_sec=28934
```

## smp=2 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=24381 mticks_per_op=5952 ns_per_op=595
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=230326 mticks_per_op=56231 ns_per_op=5623
BENCH yield_no_other_ready count=4096 total_ticks=104518 mticks_per_op=25517 ns_per_op=2551
BENCH call_reply count=256 total_ticks=101279 min_ticks=221 median_ticks=362 p95_ticks=463 max_ticks=4756 same_hart=256 cross_hart=0 throughput_calls_per_sec=25276
BENCH parallel_client worker=0 count=128 total_ticks=44469 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=63145 calls_per_sec=20270
BENCH parallel_client worker=3 count=128 total_ticks=113843 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=129874 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=135692 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=157344 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=177578 calls_per_sec=28832
```

## smp=2 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=38305 mticks_per_op=9351 ns_per_op=935
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=437981 mticks_per_op=106928 ns_per_op=10692
BENCH yield_no_other_ready count=4096 total_ticks=133575 mticks_per_op=32611 ns_per_op=3261
BENCH call_reply count=256 total_ticks=127079 min_ticks=273 median_ticks=432 p95_ticks=578 max_ticks=5736 same_hart=256 cross_hart=0 throughput_calls_per_sec=20144
BENCH parallel_client worker=0 count=128 total_ticks=59579 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=83455 calls_per_sec=15337
BENCH parallel_client worker=0 count=128 total_ticks=120218 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=140722 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=163315 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=189069 caller_hart_mask=3 reply_hart_mask=3 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=221061 calls_per_sec=23161
```

## smp=4 run=1
```text
BENCH empty_syscall_hartid count=4096 total_ticks=125279 mticks_per_op=30585 ns_per_op=3058
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=281097 mticks_per_op=68627 ns_per_op=6862
BENCH yield_no_other_ready count=4096 total_ticks=174453 mticks_per_op=42591 ns_per_op=4259
BENCH call_reply count=256 total_ticks=117244 min_ticks=261 median_ticks=405 p95_ticks=527 max_ticks=6951 same_hart=256 cross_hart=0 throughput_calls_per_sec=21834
BENCH parallel_client worker=0 count=128 total_ticks=58606 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=81695 calls_per_sec=15668
BENCH parallel_client worker=3 count=128 total_ticks=59374 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=65266 caller_hart_mask=14 reply_hart_mask=14 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=74335 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=102723 caller_hart_mask=14 reply_hart_mask=14 same_hart=127 cross_hart=1
BENCH_PARALLEL workers=4 calls=512 span_ticks=168110 calls_per_sec=30456
```

## smp=4 run=2
```text
BENCH empty_syscall_hartid count=4096 total_ticks=168793 mticks_per_op=41209 ns_per_op=4120
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=325180 mticks_per_op=79389 ns_per_op=7938
BENCH yield_no_other_ready count=4096 total_ticks=122501 mticks_per_op=29907 ns_per_op=2990
BENCH call_reply count=256 total_ticks=128623 min_ticks=253 median_ticks=415 p95_ticks=1044 max_ticks=3475 same_hart=256 cross_hart=0 throughput_calls_per_sec=19903
BENCH parallel_client worker=0 count=128 total_ticks=63712 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=87727 calls_per_sec=14590
BENCH parallel_client worker=3 count=128 total_ticks=58999 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=62038 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=0 count=128 total_ticks=88982 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=93290 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=136885 calls_per_sec=37403
```

## smp=4 run=3
```text
BENCH empty_syscall_hartid count=4096 total_ticks=82450 mticks_per_op=20129 ns_per_op=2012
BENCH notify_signal_wait_immediate_pair count=4096 total_ticks=321255 mticks_per_op=78431 ns_per_op=7843
BENCH yield_no_other_ready count=4096 total_ticks=180064 mticks_per_op=43960 ns_per_op=4396
BENCH call_reply count=256 total_ticks=113017 min_ticks=232 median_ticks=406 p95_ticks=512 max_ticks=6461 same_hart=256 cross_hart=0 throughput_calls_per_sec=22651
BENCH parallel_client worker=0 count=128 total_ticks=58603 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=1 calls=128 span_ticks=79050 calls_per_sec=16192
BENCH parallel_client worker=0 count=128 total_ticks=58922 caller_hart_mask=11 reply_hart_mask=11 same_hart=128 cross_hart=0
BENCH parallel_client worker=2 count=128 total_ticks=67212 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=1 count=128 total_ticks=91188 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH parallel_client worker=3 count=128 total_ticks=93529 caller_hart_mask=15 reply_hart_mask=15 same_hart=128 cross_hart=0
BENCH_PARALLEL workers=4 calls=512 span_ticks=123444 calls_per_sec=41476
```

BENCH_IPC_OK harts=[1 2 4] runs=3
