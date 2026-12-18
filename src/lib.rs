//! Bounded capability-endpoint state for single-host services.
//! Enable `std` for the endpoint runtime and host-facing handles.
//! The model contains no boot support, virtual memory, scheduling or RPC.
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
