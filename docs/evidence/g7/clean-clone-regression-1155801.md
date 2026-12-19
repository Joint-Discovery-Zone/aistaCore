# Clean-clone regression — 2026-12-19

- Source: `git clone -q /home/aistaCore /tmp/aista-clean-r28` (fresh directory; no working-tree files copied)
- Committed HEAD: `11558010b99c808a013e148c4aec1d6350937999`
- Command in clone: `bash scripts/regression.sh all`
- Exit status: `0`
- Environment: QEMU 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20), rustc 1.85.1 (4eb161250 2025-03-15)

## Observed pass markers

- Smoke: `QEMU_SMOKE_OK harts=[1 2 4]`.
- Stress: eight runs of `-smp 4`, `AISTA_STRESS_OK runs=8 harts=4`; every `AISTA_DONE` reports `harts_used=4`.
- Smoke serial totals: `exited=630 faulted=5 killed=9 bad=4` for `-smp 1`, `-smp 2`, and `-smp 4`. These include deliberate negative tests; `bad=4` is not a regression failure.
- Boot benchmark writes a timing report in the clone: samples 698, 688, 681, 688, 692, 679, 681 ms; min 679, median 688, mean 686, max 698 ms. This includes complete init work and host wall-clock scheduling; it is not a bare-kernel latency measurement and the clone's generated timing file was not merged into this repository.

Raw command output (including compiler warnings and benchmark output) is compressed alongside this file. No source file was edited in the clone during the run. This is a mid-project clean-clone regression at commit 1155801, not final G7 sign-off: E3 hardware, a full fault/random concurrency campaign and performance optimization evidence remain outside this run.
