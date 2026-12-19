# QEMU boot-to-shutdown host wall-clock baseline
date=2026-12-19T12:36:06+08:00
git=a3715e6d90b638afdd3f25196171e43fc227eb6e
qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
runtime=rustc rustc 1.85.1 (4eb161250 2025-03-15)
machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none
metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work
runs=7 samples_ms=688 680 699 667 666 703 682
min=666 median=682 mean=683 max=703
