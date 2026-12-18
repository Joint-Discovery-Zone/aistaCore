//! Shared identifiers, values, errors and construction limits for the endpoint service.
use alloc::vec::Vec;
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskId(pub(crate) u64);
impl TaskId {
    pub const fn raw(self) -> u64 {
        self.0
    }
}
impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "t{}", self.0)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Capability {
    task: TaskId,
    slot: u32,
    generation: u64,
}
impl Capability {
    #[cfg(feature = "std")]
    pub(crate) const fn new(task: TaskId, slot: u32, generation: u64) -> Self {
        Self {
            task,
            slot,
            generation,
        }
    }
    #[cfg(feature = "std")]
    pub(crate) const fn parts(self) -> (TaskId, u32, u64) {
        (self.task, self.slot, self.generation)
    }
    pub const fn owner(self) -> TaskId {
        self.task
    }
    pub const fn slot(self) -> u32 {
        self.slot
    }
}
impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.task, self.slot)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    NoRight,
    Budget,
    Stale,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
#[cfg(feature = "std")]
impl std::error::Error for Error {}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub tasks: usize,
    pub slots: usize,
    pub objects: usize,
    pub message_bytes: usize,
    pub messages: usize,
}
impl Limits {
    pub const fn new(tasks: usize, slots: usize, objects: usize) -> Self {
        Self {
            tasks,
            slots,
            objects,
            message_bytes: 1024,
            messages: 8,
        }
    }
    #[cfg(feature = "std")]
    pub(crate) fn valid(self) -> bool {
        self.tasks > 0
            && self.slots > 0
            && self.objects > 0
            && self.message_bytes > 0
            && self.messages > 0
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub bytes: Vec<u8>,
    pub tag: u64,
    moved: bool,
}
impl Message {
    pub fn data(bytes: Vec<u8>) -> Self {
        Self::tagged(0, bytes)
    }
    pub fn tagged(tag: u64, bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            tag,
            moved: false,
        }
    }
    pub fn view(&self) -> &[u8] {
        if self.moved {
            &[]
        } else {
            &self.bytes
        }
    }
    pub fn take(&mut self) -> Vec<u8> {
        if self.moved {
            Vec::new()
        } else {
            self.moved = true;
            core::mem::take(&mut self.bytes)
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Sent { tag: u64 },
    Received { bytes: Vec<u8>, tag: u64 },
    Empty,
}
