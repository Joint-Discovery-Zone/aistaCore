# Clean-clone regression after YIELD return fix — 2026-12-19

- Fresh `git clone -q /home/aistaCore /tmp/aista-clean-r31`, committed HEAD `7c101b5`.
- Command: `bash scripts/regression.sh all`; exit status 0.
- Smoke `-smp 1/2/4`: `QEMU_SMOKE_OK harts=[1 2 4]`; each serial total `exited=630 faulted=5 killed=9 bad=4` (deliberate negative cases included).
- Stress: eight `-smp 4` runs passed, `AISTA_STRESS_OK runs=8 harts=4`.
- Boot benchmark (includes complete init, host wall-clock ms): `min=667 median=676 mean=676 max=690`.
- Raw output including warnings/benchmark is compressed alongside. This supersedes the clean-clone run at 1155801 for the YIELD-fixed kernel, but remains mid-project evidence rather than final G7 sign-off.
