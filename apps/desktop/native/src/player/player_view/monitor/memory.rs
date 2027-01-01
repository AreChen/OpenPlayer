//! Windows counters are sampled only while the overlay is visible. Initial
//! discovery of localized counter names can take hundreds of milliseconds.
use super::{Context, PlayerView, SharedString, Task};
use std::{ptr, time::Duration};
use windows_sys::{Win32::System::Performance::*, w};

type Row = [(&'static str, SharedString); 2];
pub(in crate::player::player_view) struct MemoryMonitor {
    _task: Task<()>,
    pub(in crate::player::player_view) rows: [Row; 2],
}

impl PlayerView {
    pub(in crate::player::player_view) fn monitor_memory(
        &mut self,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        if !visible {
            self.memory_monitor = None;
        } else if self.memory_monitor.is_none() {
            let task = cx.spawn(async move |this, cx| {
                loop {
                    let sample = cx
                        .background_executor()
                        .spawn(async { Sample::read() })
                        .await;
                    let Ok(true) = this.update(cx, |view, _| {
                        let Some(memory) = &mut view.memory_monitor else {
                            return false;
                        };
                        // The stream sampler already notifies the monitor. Avoid
                        // a second redraw every time a PDH query completes.
                        memory.rows = sample.rows();
                        true
                    }) else {
                        break;
                    };
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
            });
            self.memory_monitor = Some(MemoryMonitor {
                _task: task,
                rows: Sample::default().rows(),
            });
        }
    }
}

#[derive(Default)]
struct Sample {
    host: Option<u64>,
    workers: Option<u64>,
    dedicated: Option<u64>,
    shared: Option<u64>,
}

impl Sample {
    fn read() -> Self {
        let ram = openplayer_isolation::process_memory();
        let (dedicated, shared) = gpu_usage(&ram.process_ids).unwrap_or_default();
        Self {
            host: ram.host_bytes,
            workers: ram.worker_bytes,
            dedicated,
            shared,
        }
    }

    fn rows(self) -> [Row; 2] {
        let mib = |bytes: Option<u64>| -> SharedString {
            bytes.map_or_else(
                || "—".into(),
                |b| format!("{:.1} MiB", b as f64 / 1048576.).into(),
            )
        };
        [
            [
                ("monitor.hostMemory", mib(self.host)),
                ("monitor.workerMemory", mib(self.workers)),
            ],
            [
                ("monitor.dedicatedGpu", mib(self.dedicated)),
                ("monitor.sharedGpu", mib(self.shared)),
            ],
        ]
    }
}

struct Query(PDH_HQUERY);

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

// Use PDH's per-process instances instead of summing DXGI adapter enumerations:
// multiple logical adapters can report identical allocations for one GPU.
fn gpu_usage(ids: &[u32]) -> Option<(Option<u64>, Option<u64>)> {
    let mut raw = ptr::null_mut();
    if unsafe { PdhOpenQueryW(ptr::null(), 0, &mut raw) } != 0 {
        return None;
    }
    let query = Query(raw);
    let add = |path| {
        let mut counter = ptr::null_mut();
        let status = unsafe { PdhAddEnglishCounterW(query.0, path, 0, &mut counter) };
        (status == 0).then_some(counter)
    };
    let dedicated = add(w!(r"\GPU Process Memory(*)\Dedicated Usage"));
    let shared = add(w!(r"\GPU Process Memory(*)\Shared Usage"));
    if unsafe { PdhCollectQueryData(query.0) } != 0 {
        return None;
    }
    let sum = |counter| counter_sum(counter, ids);
    Some((dedicated.and_then(sum), shared.and_then(sum)))
}

fn counter_sum(counter: PDH_HCOUNTER, ids: &[u32]) -> Option<u64> {
    let (mut bytes, mut count) = (0, 0);
    if unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, ptr::null_mut()) }
        != PDH_MORE_DATA
        || bytes == 0
        || bytes > 16 * 1024 * 1024
    {
        return None;
    }
    // The tail of this aligned buffer contains the instance names. PDH owns
    // neither the buffer nor the names after the call.
    let capacity = (bytes as usize).div_ceil(size_of::<PDH_RAW_COUNTER_ITEM_W>());
    let mut items = vec![PDH_RAW_COUNTER_ITEM_W::default(); capacity];
    if unsafe { PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, items.as_mut_ptr()) } != 0 {
        return None;
    }
    let mut total = None;
    for item in items.get(..count as usize)? {
        if item.szName.is_null()
            || !matches!(
                item.RawValue.CStatus,
                PDH_CSTATUS_NEW_DATA | PDH_CSTATUS_VALID_DATA
            )
        {
            continue;
        }
        // SAFETY: valid counter items have a NUL-terminated name in items.
        let name = windows::core::PCWSTR(item.szName);
        let name = unsafe { name.as_wide() };
        if instance_pid(name).is_some_and(|pid| ids.contains(&pid)) {
            let bytes = u64::try_from(item.RawValue.FirstValue).ok()?;
            total = Some(total.unwrap_or(0_u64).checked_add(bytes)?);
        }
    }
    total
}

fn instance_pid(name: &[u16]) -> Option<u32> {
    let suffix = name.strip_prefix(&[112, 105, 100, 95])?; // pid_
    let end = suffix.iter().position(|&c| c == u16::from(b'_'))?;
    if end == 0 {
        return None;
    }
    suffix[..end].iter().try_fold(0_u32, |pid, &c| {
        let digit = char::from_u32(c.into())?.to_digit(10)?;
        pid.checked_mul(10)?.checked_add(digit)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_instances_match_entire_decimal_process_ids() {
        let pid = |name: &str| instance_pid(&name.encode_utf16().collect::<Vec<_>>());
        assert_eq!(
            pid("pid_1234_luid_0x00000000_0x00019A46_phys_0"),
            Some(1234)
        );
        for invalid in [
            "_Total",
            "pid_12",
            "pid__luid",
            "pid_12x_luid",
            "pid_4294967296_luid",
        ] {
            assert_eq!(pid(invalid), None);
        }
    }
}
