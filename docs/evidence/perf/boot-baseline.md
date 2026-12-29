# QEMU boot-to-shutdown host wall-clock baseline
date=2026-12-29T14:01:27+08:00
git=7522a4abd0e6effad7b7b266a7af77ae4a67133f
qemu=xPack QEMU emulator version 9.2.4
runtime=rustc rustc 1.85.1 (4eb161250 2025-03-15)
machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none
metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work
runs=7 samples_ms=1476 1495 1559 1512 1640 1620 1655
min=1476 median=1559 mean=1565 max=1655
