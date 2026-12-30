//! Read memory from existing, broker-owned process handles. No searching by
//! executable name, new access rights or requests on the media control pipe.
use super::WATCH;
use std::{os::windows::io::AsRawHandle, sync::Weak};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::GetCurrentProcess,
    },
};

pub struct ProcessMemory {
    pub host_bytes: Option<u64>,
    pub worker_bytes: Option<u64>,
    pub process_ids: Vec<u32>,
}

fn private_resident(process: HANDLE) -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: the process is alive for this call. Older Windows builds may
    // accept the larger structure but leave the EX2-only fields untouched.
    let ok = unsafe { K32GetProcessMemoryInfo(process, (&raw mut counters).cast(), counters.cb) };
    (ok != 0 && counters.PrivateWorkingSetSize != 0)
        .then_some(counters.PrivateWorkingSetSize as u64)
}

/// Private working sets only. Never add shared GPU mappings a second time.
pub fn process_memory() -> ProcessMemory {
    let mut result = ProcessMemory {
        host_bytes: private_resident(unsafe { GetCurrentProcess() }),
        worker_bytes: Some(0),
        process_ids: vec![std::process::id()],
    };
    let Some(watch) = WATCH.get() else {
        return result;
    };
    // Do not hold the watchdog lock while making process queries.
    let workers = watch.lock().unwrap().clone();
    for worker in workers.iter().filter_map(Weak::upgrade) {
        let bytes = private_resident(worker.process.as_raw_handle());
        if worker.running() {
            result.process_ids.push(worker.id());
            result.worker_bytes = result.worker_bytes.zip(bytes).map(|(sum, n)| sum + n);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_is_reported_once_even_without_a_media_worker() {
        let sample = super::process_memory();
        assert_eq!(sample.process_ids[0], std::process::id());
        assert!(!sample.process_ids[1..].contains(&std::process::id()));
        assert_ne!(sample.host_bytes, Some(0));
        if sample.process_ids.len() == 1 {
            assert_eq!(sample.worker_bytes, Some(0));
        }
    }
}
