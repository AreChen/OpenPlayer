//! Coalesced render and property notifications. A stalled client cannot
//! block a libmpv callback, and no worker can call into the host by pointer.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

struct Event {
    handle: OwnedHandle,
    closed: AtomicBool,
}

pub struct Subscription(Arc<Event>);

impl Subscription {
    pub fn new(process: &Process, wake: impl Fn() + Send + 'static) -> Result<(Self, usize)> {
        let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        let child = process.duplicate(handle.as_handle())?;
        let proc = process.process.try_clone()?;
        let event = Arc::new(Event {
            handle,
            closed: AtomicBool::new(false),
        });
        let thread = event.clone();
        std::thread::Builder::new()
            .name("media-notify".into())
            .spawn(move || {
                let wait = [thread.handle.as_raw_handle(), proc.as_raw_handle()];
                loop {
                    let result = unsafe { WaitForMultipleObjects(2, wait.as_ptr(), 0, INFINITE) };
                    if thread.closed.load(Ordering::Acquire) {
                        break;
                    }
                    wake();
                    if result != WAIT_OBJECT_0 {
                        break;
                    }
                }
            })?;
        Ok((Self(event), child))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::Release);
        unsafe { SetEvent(self.0.handle.as_raw_handle()) };
    }
}

pub struct Signal(OwnedHandle);

impl Signal {
    /// # Safety
    /// Called only in the child using a fresh event handle supplied by its host.
    pub unsafe fn receive(handle: usize) -> Self {
        Self(unsafe { OwnedHandle::from_raw_handle(handle as _) })
    }
    pub fn wake(&self) {
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }
}
