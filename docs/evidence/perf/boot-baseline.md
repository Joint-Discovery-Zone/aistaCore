# QEMU boot-to-shutdown host wall-clock baseline
date=2026-12-19T12:41:27+08:00
git=a694e1f65d42bc5c1b03f3f66baf9be9e280f2c5
qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
runtime=rustc rustc 1.85.1 (4eb161250 2025-03-15)
machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none
metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work
runs=7 samples_ms=699 697 690 691 702 682 709
min=682 median=697 mean=695 max=709
