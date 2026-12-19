# QEMU boot-to-shutdown host wall-clock baseline
date=2026-12-19T11:09:39+08:00
git=4d01c9dde27e75c242dad7273d77ab89991799d8
qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
runtime=rustc rustc 1.85.1 (4eb161250 2025-03-15)
machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none
metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work
runs=7 samples_ms=615 596 615 610 631 619 615
min=596 median=615 mean=614 max=631
