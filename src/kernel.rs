//! Single-threaded endpoint state held by the host runtime.
use crate::model::{Limits, Message, TaskId, Value};
use crate::{Capability, Error};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Reader,
    Writer,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    role: Role,
    id: usize,
    generation: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    tag: u64,
    bytes: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Endpoint {
    queue: VecDeque<Entry>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Task {
    table: Vec<Option<Held>>,
}
#[derive(Clone, Debug)]
pub(crate) struct Kernel {
    limits: Limits,
    tasks: BTreeMap<TaskId, Task>,
    objects: Vec<Option<Endpoint>>,
    next_task: u64,
    next_object: u64,
    messages: usize,
}
impl Kernel {
    pub(crate) fn new(limits: Limits) -> Result<Self, Error> {
        if !limits.valid() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            limits,
            tasks: BTreeMap::new(),
            objects: Vec::new(),
            next_task: 1,
            next_object: 1,
            messages: 0,
        })
    }
    fn task(&self, id: TaskId) -> Result<&Task, Error> {
        self.tasks.get(&id).ok_or(Error::Stale)
    }
    fn held(&self, cap: Capability) -> Result<Held, Error> {
        let (task, slot, generation) = cap.parts();
        let t = self.task(task)?;
        let h = t
            .table
            .get(slot as usize)
            .and_then(Option::as_ref)
            .ok_or(Error::Stale)?;
        if h.generation != generation {
            return Err(Error::Stale);
        }
        if !self.objects.get(h.id).is_some_and(Option::is_some) {
            return Err(Error::Stale);
        }
        Ok(h.clone())
    }
    pub(crate) fn spawn(&mut self) -> Result<TaskId, Error> {
        if self.tasks.len() >= self.limits.tasks {
            return Err(Error::Budget);
        }
        let id = TaskId(self.next_task);
        self.next_task = self.next_task.checked_add(1).ok_or(Error::Budget)?;
        self.tasks.insert(id, Task { table: Vec::new() });
        Ok(id)
    }
    pub(crate) fn endpoint(&mut self, owner: TaskId) -> Result<(Capability, Capability), Error> {
        // Reserve all successful-path allocations before changing table or object state.
        self.tasks
            .get_mut(&owner)
            .ok_or(Error::Stale)?
            .table
            .try_reserve(2)
            .map_err(|_| Error::Budget)?;
        let mut queue = VecDeque::new();
        queue.try_reserve(1).map_err(|_| Error::Budget)?;
        let slot = self.task(owner)?.table.len();
        if slot
            .checked_add(2)
            .map_or(true, |length| length > self.limits.slots)
        {
            return Err(Error::Budget);
        }
        let rslot = u32::try_from(slot).map_err(|_| Error::Budget)?;
        let sslot = rslot.checked_add(1).ok_or(Error::Budget)?;
        let free = self.objects.iter().position(Option::is_none);
        let id = if let Some(id) = free {
            if self.objects.len() - self.objects.iter().filter(|e| e.is_none()).count()
                >= self.limits.objects
            {
                return Err(Error::Budget);
            }
            id
        } else {
            if self.objects.len() >= self.limits.objects || self.objects.try_reserve(1).is_err() {
                return Err(Error::Budget);
            }
            self.objects.len()
        };
        // Each endpoint owns a fresh generation; the remaining handles pin it.
        let generation = self.next_object;
        let next_object = generation.checked_add(1).ok_or(Error::Budget)?;
        if free.is_none() {
            self.objects.push(None);
        }
        self.next_object = next_object;
        self.objects[id] = Some(Endpoint { queue });
        let task = self.tasks.get_mut(&owner).ok_or(Error::Stale)?;
        task.table.push(Some(Held {
            role: Role::Reader,
            id,
            generation,
        }));
        task.table.push(Some(Held {
            role: Role::Writer,
            id,
            generation,
        }));
        Ok((
            Capability::new(owner, rslot, generation),
            Capability::new(owner, sslot, generation),
        ))
    }
    pub(crate) fn send(&mut self, cap: Capability, mut message: Message) -> Result<Value, Error> {
        let h = self.held(cap)?;
        if h.role != Role::Writer {
            return Err(Error::NoRight);
        }
        if message.bytes.len() > self.limits.message_bytes {
            return Err(Error::Budget);
        }
        if self.messages >= self.limits.messages {
            return Err(Error::Budget);
        }
        let bytes = message.take();
        let tag = message.tag;
        if let Some(queue) = self
            .objects
            .get_mut(h.id)
            .and_then(Option::as_mut)
            .map(|e| &mut e.queue)
        {
            queue.try_reserve(1).map_err(|_| Error::Budget)?;
            queue.push_back(Entry { tag, bytes });
        } else {
            return Err(Error::Stale);
        }
        self.messages += 1;
        Ok(Value::Sent { tag })
    }
    pub(crate) fn receive(&mut self, cap: Capability) -> Result<Value, Error> {
        let h = self.held(cap)?;
        if h.role != Role::Reader {
            return Err(Error::NoRight);
        }
        let e = self
            .objects
            .get_mut(h.id)
            .and_then(Option::as_mut)
            .ok_or(Error::Stale)?;
        let Some(entry) = e.queue.pop_front() else {
            return Ok(Value::Empty);
        };
        self.messages -= 1;
        Ok(Value::Received {
            bytes: entry.bytes,
            tag: entry.tag,
        })
    }
    /// Retiring the last writer preserves already queued data for a reader.
    /// When that reader retires too, queued capacity is reclaimed.
    pub(crate) fn retire(&mut self, cap: Capability) -> Result<(), Error> {
        let h = self.held(cap)?;
        let (task, slot, _) = cap.parts();
        self.tasks.get_mut(&task).ok_or(Error::Stale)?.table[slot as usize] = None;
        let live = self
            .tasks
            .values()
            .flat_map(|t| t.table.iter().flatten())
            .any(|held| held.id == h.id && held.generation == h.generation);
        if !live {
            let endpoint = self
                .objects
                .get_mut(h.id)
                .and_then(Option::take)
                .ok_or(Error::Stale)?;
            self.messages = self
                .messages
                .checked_sub(endpoint.queue.len())
                .ok_or(Error::Stale)?;
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    fn fresh() -> (Kernel, TaskId) {
        let mut k = Kernel::new(Limits::new(2, 8, 2)).unwrap();
        let t = k.spawn().unwrap();
        (k, t)
    }
    #[test]
    fn bounded_rights_and_one_way_transfer() {
        let (mut k, task) = fresh();
        let (old_reader, old_writer) = k.endpoint(task).unwrap();
        k.retire(old_reader).unwrap();
        k.retire(old_writer).unwrap();
        assert_eq!(k.messages, 0);
        let (reader, writer) = k.endpoint(task).unwrap();
        assert_eq!((reader.owner(), reader.slot(), writer.slot()), (task, 2, 3));
        assert_eq!(k.send(old_reader, Message::data(vec![])), Err(Error::Stale));
        assert_eq!(k.send(reader, Message::data(vec![])), Err(Error::NoRight));
        assert_eq!(k.receive(writer), Err(Error::NoRight));
        assert_eq!(k.receive(reader), Ok(Value::Empty));
        assert_eq!(
            k.send(writer, Message::data(vec![1])),
            Ok(Value::Sent { tag: 0 })
        );
        // A FIFO endpoint hands each message to exactly one reader.
        assert_eq!(
            k.receive(reader),
            Ok(Value::Received {
                bytes: vec![1],
                tag: 0
            })
        );
        assert_eq!(k.receive(reader), Ok(Value::Empty));
        assert_eq!(k.receive(reader), Ok(Value::Empty));
        let mut msg = Message::tagged(19, vec![4, 5]);
        let sent = msg.clone();
        assert_eq!(k.send(writer, msg.clone()), Ok(Value::Sent { tag: 19 }));
        assert_eq!(msg.take(), vec![4, 5]);
        assert_eq!(msg.take(), Vec::<u8>::new());
        assert_eq!(msg.view(), []);
        assert_eq!(
            k.receive(reader),
            Ok(Value::Received {
                bytes: vec![4, 5],
                tag: 19
            })
        );
        assert_eq!(sent.bytes, vec![4, 5]);
        assert_eq!(k.receive(reader), Ok(Value::Empty));
        assert_eq!(k.send(writer, msg.clone()), Ok(Value::Sent { tag: 19 }));
        let (_, w2) = k.endpoint(task).unwrap();
        assert_eq!(k.send(writer, msg.clone()), Ok(Value::Sent { tag: 19 }));
        assert_eq!(
            k.receive(reader),
            Ok(Value::Received {
                bytes: vec![],
                tag: 19
            })
        );
        assert_eq!(k.send(reader, msg.clone()), Err(Error::NoRight));
        k.retire(w2).unwrap();
        k.retire(reader).unwrap();
        assert_eq!(k.retire(writer), Ok(()));
        assert_eq!(k.messages, 0);
        assert_eq!(k.receive(writer), Err(Error::Stale));
        k.limits.objects = 3;
        k.limits.slots = 18;
        let (new_reader, _) = k.endpoint(task).unwrap();
        assert_eq!(new_reader.slot(), 6);
        assert!(reader.slot() < new_reader.slot());
        assert_eq!(k.endpoint(task).map(|_| ()), Ok(()));
        assert_eq!(k.receive(new_reader), Ok(Value::Empty));
        assert_eq!(k.receive(writer), Err(Error::Stale));
        assert_eq!(k.retire(writer), Err(Error::Stale));
        assert_eq!(k.retire(new_reader), Ok(()));
        assert_eq!(k.retire(reader), Err(Error::Stale));
        assert_eq!(k.messages, 0);
    }
    #[test]
    fn rejection_does_not_mutate_the_message_or_limits() {
        let mut k = Kernel::new(Limits::new(1, 3, 1)).unwrap();
        let task = k.spawn().unwrap();
        let (reader, writer) = k.endpoint(task).unwrap();
        assert!(reader != writer);
        assert_eq!(k.spawn(), Err(Error::Budget));
        for tag in 0..8 {
            assert_eq!(
                k.send(writer, Message::tagged(tag, vec![])),
                Ok(Value::Sent { tag })
            );
        }
        for limits in [
            Limits::new(0, 1, 1),
            Limits::new(1, 1, 0),
            Limits::new(1, 0, 1),
        ] {
            assert_eq!(Kernel::new(limits).unwrap_err(), Error::Invalid);
        }
        let mut k = Kernel::new(Limits::new(1, 3, 1)).unwrap();
        let task = k.spawn().unwrap();
        let (reader, writer) = k.endpoint(task).unwrap();
        for tag in 0..8 {
            k.send(writer, Message::tagged(tag, vec![])).unwrap();
        }
        let msg = Message::tagged(95, vec![7]);
        assert_eq!(k.send(writer, msg.clone()), Err(Error::Budget));
        assert_eq!(msg.view(), vec![7]);
        assert_eq!(msg.tag, 95);
        let oversize = Message::tagged(96, vec![0; 1025]);
        assert_eq!(k.send(writer, oversize.clone()), Err(Error::Budget));
        assert_eq!(oversize.view().len(), 1025);
        assert_eq!(oversize.tag, 96);
        for _ in 0..8 {
            assert!(matches!(k.receive(reader), Ok(Value::Received { .. })));
        }
        assert_eq!(k.messages, 0);
        assert_eq!(k.send(writer, oversize), Err(Error::Budget));
        assert_eq!(
            k.send(writer, Message::data(vec![0; 1024])),
            Ok(Value::Sent { tag: 0 })
        );
        assert_eq!(k.receive(writer), Err(Error::NoRight));
        assert!(
            matches!(k.receive(reader), Ok(Value::Received { bytes, .. }) if bytes.len() == 1024)
        );
        let mut other = Kernel::new(Limits::new(2, 2, 2)).unwrap();
        let first = other.spawn().unwrap();
        let second = other.spawn().unwrap();
        assert_eq!(other.endpoint(first).unwrap().0.slot(), 0);
        assert_eq!(other.endpoint(first).map(|_| ()), Err(Error::Budget));
        assert_eq!(other.endpoint(second).unwrap().0.slot(), 0);
        assert_eq!(other.endpoint(TaskId(0)), Err(Error::Stale));
    }
    #[test]
    fn tasks_and_tables_are_fresh_and_one_shot() {
        let mut k = Kernel::new(Limits::new(2, 3, 1)).unwrap();
        let task = k.spawn().unwrap();
        assert_ne!(task, k.spawn().unwrap());
        assert_eq!(k.spawn(), Err(Error::Budget));
        let (reader, writer) = k.endpoint(task).unwrap();
        assert_eq!(k.endpoint(task), Err(Error::Budget));
        for tag in 0..8 {
            k.send(
                writer,
                Message::tagged(tag, vec![u8::try_from(tag).unwrap()]),
            )
            .unwrap();
        }
        k.retire(reader).unwrap();
        assert_eq!(k.receive(reader), Err(Error::Stale));
        assert_eq!(k.send(writer, Message::data(vec![])), Err(Error::Budget));
        k.retire(writer).unwrap();
        assert_eq!(k.endpoint(task), Err(Error::Budget));
        assert_eq!(k.messages, 0);
    }
}
