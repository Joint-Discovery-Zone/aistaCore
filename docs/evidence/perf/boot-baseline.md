# QEMU boot-to-shutdown host wall-clock baseline
date=2026-12-19T10:50:10+08:00
git=9391dc2f736c25355d054792dbce8f3c6439e846
qemu=QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)
runtime=rustc rustc 1.85.1 (4eb161250 2025-03-15)
machine=virt,bios=default,m=128M,smp=1,display=none,serial=file,monitor=none
metric=host wall-clock ms for qemu process (build to SBI shutdown), includes init test work
runs=7 samples_ms=483 494 481 492 473 490 539
min=473 median=490 mean=493 max=539
