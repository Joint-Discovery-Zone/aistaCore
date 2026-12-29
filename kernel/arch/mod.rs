//! Architecture Hardware Abstraction Layer (HAL).
//!
//! All ISA-specific code (boot/trap assembly, SBI firmware calls, PLIC
//! interrupt controller access, Sv39 MMU CSRs, fences, and timebase) lives
//! beneath `arch/<target>/`. The architecture-independent kernel modules
//! (`sync`, `memory`, `objects`, `main`) only call through this facade.

#[cfg(target_arch = "riscv64")]
pub mod riscv64;

#[cfg(target_arch = "riscv64")]
pub use riscv64::*;
