# QEMU boot-to-shutdown host wall-clock baseline
date=2026-12-19T11:59:53+08:00
git=28c019230a234d113aceee1ac0564638bf1191ac
qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
runtime=rustc rustc 1.85.1 (4eb161250 2025-03-15)
machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none
metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work
runs=7 samples_ms=676 679 679 694 670 678 708
min=670 median=679 mean=683 max=708
