//! Host handles serialize access to endpoint state owned by one `System`.
use crate::kernel::Kernel;
use crate::{Capability, Error, Limits, Message, TaskId, Value};
use alloc::sync::Arc;
use std::sync::Mutex;

/// All shared endpoint state belongs to this system.
/// Its mutex protects individual kernel operations, not whole transactions.
pub struct System {
    inner: Arc<Mutex<Kernel>>,
}
pub struct Service {
    system: Arc<Mutex<Kernel>>,
    task: TaskId,
}
pub struct Reader {
    system: Arc<Mutex<Kernel>>,
    cap: Capability,
}
pub struct Writer {
    system: Arc<Mutex<Kernel>>,
    cap: Capability,
}
impl System {
    pub fn new(limits: Limits) -> Result<Self, Error> {
        Kernel::new(limits).map(|inner| Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }
    pub fn task(&self) -> Result<Service, Error> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let task = guard.spawn()?;
        drop(guard);
        Ok(Service {
            system: Arc::clone(&self.inner),
            task,
        })
    }
}
impl Service {
    fn lock(&self) -> std::sync::MutexGuard<'_, Kernel> {
        self.system
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub fn endpoint(&self) -> Result<(Reader, Writer), Error> {
        let (r, s) = self.lock().endpoint(self.task)?;
        Ok((
            Reader {
                system: Arc::clone(&self.system),
                cap: r,
            },
            Writer {
                system: Arc::clone(&self.system),
                cap: s,
            },
        ))
    }
    pub fn send(&self, ep: &Writer, message: Message) -> Result<Value, Error> {
        if !Arc::ptr_eq(&self.system, &ep.system) {
            return Err(Error::Invalid);
        }
        self.lock().send(ep.cap, message)
    }
    pub fn receive(&self, ep: &Reader) -> Result<Value, Error> {
        if !Arc::ptr_eq(&self.system, &ep.system) {
            return Err(Error::Invalid);
        }
        self.lock().receive(ep.cap)
    }
    pub fn retire_reader(&self, ep: &Reader) -> Result<(), Error> {
        if !Arc::ptr_eq(&self.system, &ep.system) {
            return Err(Error::Invalid);
        }
        self.lock().retire(ep.cap)
    }
    pub fn retire_writer(&self, ep: &Writer) -> Result<(), Error> {
        if !Arc::ptr_eq(&self.system, &ep.system) {
            return Err(Error::Invalid);
        }
        self.lock().retire(ep.cap)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn cross_task_access_and_retirement() {
        let system = System::new(Limits::new(2, 12, 4)).unwrap();
        let task = system.task().unwrap();
        let (reader, writer) = task.endpoint().unwrap();
        let other = system.task().unwrap();
        let (other_reader, other_writer) = other.endpoint().unwrap();
        assert_eq!(
            other.send(&writer, Message::data(vec![4])).unwrap(),
            Value::Sent { tag: 0 }
        );
        assert_eq!(
            other.receive(&reader).unwrap(),
            Value::Received {
                bytes: vec![4],
                tag: 0
            }
        );
        for result in [
            task.retire_writer(&writer),
            task.retire_reader(&reader),
            other.retire_reader(&other_reader),
            other.retire_writer(&other_writer),
        ] {
            assert_eq!(result, Ok(()));
        }
        assert_eq!(task.send(&writer, Message::data(vec![])), Err(Error::Stale));
        assert_eq!(other.receive(&other_reader), Err(Error::Stale));
    }
    #[test]
    fn send_and_receive_roundtrip() {
        let system = System::new(Limits::new(2, 12, 4)).unwrap();
        let task = system.task().unwrap();
        let (reader, writer) = task.endpoint().unwrap();
        task.send(&writer, Message::data(vec![3])).unwrap();
        assert!(
            matches!(task.receive(&reader).unwrap(), Value::Received { bytes, tag: 0 } if bytes == vec![3])
        );
        assert_eq!(task.receive(&reader), Ok(Value::Empty));
        task.retire_writer(&writer).unwrap();
        task.retire_reader(&reader).unwrap();
    }
    #[test]
    fn foreign_handles_are_rejected_without_consuming_the_message() {
        let first = System::new(Limits::new(1, 2, 1)).unwrap();
        let second = System::new(Limits::new(1, 2, 1)).unwrap();
        let (first_task, second_task) = (first.task().unwrap(), second.task().unwrap());
        let (reader, _) = first_task.endpoint().unwrap();
        let (second_reader, foreign_writer) = second_task.endpoint().unwrap();
        let mut message = Message::tagged(7, vec![2, 3]);
        assert_eq!(second_task.retire_reader(&reader), Err(Error::Invalid));
        assert_eq!(
            first_task.send(&foreign_writer, message.clone()),
            Err(Error::Invalid)
        );
        assert_eq!(first_task.receive(&reader), Ok(Value::Empty));
        assert_eq!(first_task.receive(&second_reader), Err(Error::Invalid));
        assert_eq!(message.take(), vec![2, 3]);
        assert_eq!(second_task.receive(&second_reader), Ok(Value::Empty));
    }
}
