//! The objects behind the handles of a program.
//!
//! A handle looks like a pointer to the program, but it is only a number to look up here. The
//! library never follows it. So a handle that is destroyed, belongs to another kind of object or
//! was never given out is refused, whatever its value. No number is used twice.

use crate::status::{Failure, Outcome, Status};
use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

/// `RUSTCAPX_HOST_MAX_HANDLES`. A program that creates handles and never destroys them gets to know
/// it before the memory is full.
pub(crate) const MAX_HANDLES: usize = 64;

pub(crate) struct Handles(Mutex<Table>);

struct Table {
    last: usize,
    /// Each one is a `Mutex<T>` for the type of the object.
    objects: BTreeMap<usize, Arc<dyn Any + Send + Sync>>,
}

impl Handles {
    pub const fn new() -> Self {
        Self(Mutex::new(Table {
            last: 0,
            objects: BTreeMap::new(),
        }))
    }

    /// Takes over an object and returns its handle, which is never 0.
    pub fn insert<T: Send + 'static>(&self, object: T) -> Outcome<usize> {
        let mut table = self.table();
        let next = table.last.checked_add(1);
        let Some(handle) = next.filter(|_| table.objects.len() < MAX_HANDLES) else {
            return Err(Failure::new(
                Status::Limit,
                format!("{MAX_HANDLES} handles exist already. Destroy the ones that are not used"),
            ));
        };
        table.last = handle;
        table.objects.insert(handle, Arc::new(Mutex::new(object)));
        Ok(handle)
    }

    /// Lends an object to `work`. A second call that wants it meanwhile is refused and not kept
    /// waiting, because it is a mistake of the program.
    pub fn with<T: Send + 'static, R>(
        &self,
        handle: usize,
        work: impl FnOnce(&mut T) -> Outcome<R>,
    ) -> Outcome<R> {
        let object = self.table().objects.get(&handle).cloned();
        let object = object.and_then(|object| object.downcast::<Mutex<T>>().ok());
        let object = object.ok_or_else(|| unknown(handle))?;
        let mut object = match object.try_lock() {
            Ok(object) => object,
            Err(TryLockError::WouldBlock) => return Err(busy()),
            Err(TryLockError::Poisoned(_)) => {
                return Err(Failure::new(
                    Status::Internal,
                    "An earlier call with this handle ran into a defect. Destroy it",
                ));
            }
        };
        work(&mut object)
    }

    /// Drops an object, unless a call is using it. The handle 0 stands for none.
    pub fn remove<T: Send + 'static>(&self, handle: usize) -> Outcome {
        if handle == 0 {
            return Ok(());
        }
        let mut table = self.table();
        let object = table.objects.get(&handle);
        let Some(object) = object.filter(|object| object.is::<Mutex<T>>()) else {
            return Err(unknown(handle));
        };
        // `with` only takes a share under the lock of the table, so none can be added now.
        if Arc::strong_count(object) > 1 {
            return Err(busy());
        }
        let object = table.objects.remove(&handle);
        // Calls with other handles need not wait until the object is gone.
        drop(table);
        drop(object);
        Ok(())
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        // Nothing leaves the table half changed, so a panic under its lock would do no harm.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn unknown(handle: usize) -> Failure {
    let reason = if handle == 0 {
        "The handle is null"
    } else {
        "The handle was destroyed or belongs to something else"
    };
    Failure::new(Status::InvalidHandle, reason)
}

fn busy() -> Failure {
    Failure::new(
        Status::Busy,
        "Another thread is in a call with this handle, so this one did nothing. Make all calls \
         with a handle on one thread. A limiter is in its wait for most of a frame",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status<T: std::fmt::Debug>(outcome: Outcome<T>) -> Status {
        outcome.unwrap_err().status
    }

    #[test]
    fn an_object_is_only_reached_by_its_own_handle_and_type() {
        let handles = Handles::new();
        let number = handles.insert(1_u32).unwrap();
        let text = handles.insert("one".to_owned()).unwrap();
        handles
            .with(number, |number: &mut u32| {
                *number += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(handles.with(number, |n: &mut u32| Ok(*n)).unwrap(), 2);
        assert_eq!(handles.with(text, |t: &mut String| Ok(t.len())).unwrap(), 3);

        let as_text = |handle| status(handles.with(handle, |t: &mut String| Ok(t.len())));
        for wrong in [0, number, text + 1, usize::MAX] {
            assert_eq!(as_text(wrong), Status::InvalidHandle, "{wrong}");
        }
        let other_type = handles.remove::<String>(number);
        assert_eq!(status(other_type), Status::InvalidHandle);
    }

    #[test]
    fn a_removed_object_is_gone_and_its_handle_never_returns() {
        let handles = Handles::new();
        let object = Arc::new(());
        let first = handles.insert(Arc::clone(&object)).unwrap();
        handles.remove::<Arc<()>>(first).unwrap();
        assert_eq!(Arc::strong_count(&object), 1);
        let again = handles.remove::<Arc<()>>(first);
        assert_eq!(status(again), Status::InvalidHandle);
        assert_ne!(handles.insert(Arc::clone(&object)).unwrap(), first);
        // None at all is nothing to remove, as with `free`.
        handles.remove::<Arc<()>>(0).unwrap();
    }

    #[test]
    fn a_program_that_never_destroys_anything_reaches_the_limit() {
        let handles = Handles::new();
        let all: Vec<usize> = (0..MAX_HANDLES)
            .map(|index| handles.insert(index).unwrap())
            .collect();
        assert_eq!(status(handles.insert(0_usize)), Status::Limit);
        handles.remove::<usize>(all[7]).unwrap();
        let handle = handles.insert(0_usize).unwrap();
        assert!(!all.contains(&handle));
    }

    #[test]
    fn an_object_in_use_is_neither_lent_nor_removed() {
        let handles = Handles::new();
        let handle = handles.insert(1_u32).unwrap();
        handles
            .with(handle, |_: &mut u32| {
                let second = handles.with(handle, |_: &mut u32| Ok(()));
                assert_eq!(status(second), Status::Busy);
                assert_eq!(status(handles.remove::<u32>(handle)), Status::Busy);
                Ok(())
            })
            .unwrap();
        handles.remove::<u32>(handle).unwrap();
    }
}
