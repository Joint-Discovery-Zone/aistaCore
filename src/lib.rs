//! Bounded capability-endpoint state for single-host services.
//! Enable `std` for the endpoint runtime and host-facing handles.
//! This library is the host-side component. The bootable RV64 microkernel
//! lives in `kernel/` and is documented in `docs/MICROKERNEL.md`.
#![forbid(unsafe_code)]
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;
#[cfg(feature = "std")]
mod host;
#[cfg(feature = "std")]
pub use host::{Reader, Service, System, Writer};
#[cfg(feature = "std")]
mod kernel;
mod model;
pub use model::{Capability, Error, Limits, Message, TaskId, Value};
