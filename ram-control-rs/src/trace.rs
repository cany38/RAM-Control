use std::collections::HashMap;
use std::ptr::null;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::core::GUID;

const NETWORK: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
const DISK: GUID = GUID::from_u128(0xc7bde69a_e1e0_4177_b6ef_283ad1525271);

#[derive(Clone, Copy, Default)]
pub struct Traffic {
    pub disk: Option<f64>,
    pub net: Option<f64>,
    pub net_bytes: Option<u64>,
}

#[derive(Default)]
pub struct Interval {
    bytes: HashMap<u32, [u64; 2]>,
    elapsed: f64,
    enabled: [bool; 2],
}

impl Interval {
    pub fn is_enabled(&self) -> [bool; 2] {
        self.enabled
    }

    pub fn dump(&self) -> Vec<(u32, u64, u64)> {
        self.bytes
            .iter()
            .map(|(pid, bytes)| (*pid, bytes[0], bytes[1]))
            .collect()
    }

    pub fn for_pid(&self, pid: u32) -> Traffic {
        let bytes = self.bytes.get(&pid).copied().unwrap_or_default();
        let enabled = |index: usize| self.enabled[index] && self.elapsed >= 0.25;
        Traffic {
            disk: enabled(0).then(|| bytes[0] as f64 / self.elapsed),
            net: enabled(1).then(|| bytes[1] as f64 / self.elapsed),
            net_bytes: enabled(1).then_some(bytes[1]),
        }
    }
}

/// Diagnostic mode used by `--probe-trace <file>`: samples for eight seconds and dumps totals.
pub fn run_probe(out: &str) {
    let mut report = String::new();
    match Trace::open("Probe") {
        None => report.push_str("opened=0\n"),
        Some(mut trace) => {
            report.push_str("opened=1\n");
            let mut totals: HashMap<u32, [u64; 2]> = HashMap::new();
            let start = Instant::now();
            let mut reported = false;
            while start.elapsed().as_secs() < 8 {
                thread::sleep(std::time::Duration::from_millis(250));
                let interval = trace.sample();
                if !reported && start.elapsed().as_millis() >= 500 {
                    report.push_str(&format!("enabled={:?}\n", interval.is_enabled()));
                    reported = true;
                }
                for (pid, disk, net) in interval.dump() {
                    let entry = totals.entry(pid).or_default();
                    entry[0] += disk;
                    entry[1] += net;
                }
            }
            let mut rows: Vec<(u32, [u64; 2])> = totals.into_iter().collect();
            rows.sort_by_key(|(_, bytes)| std::cmp::Reverse(bytes[0] + bytes[1]));
            for (pid, bytes) in rows.into_iter().take(40) {
                report.push_str(&format!("pid={pid} disk={} net={}\n", bytes[0], bytes[1]));
            }
        }
    }
    let _ = std::fs::write(out, report);
}

#[repr(C)]
struct Properties {
    etw: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

impl Properties {
    fn new() -> Self {
        let mut properties: Self = unsafe { std::mem::zeroed() };
        properties.etw.Wnode.BufferSize = size_of::<Self>() as u32;
        properties.etw.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        properties.etw.Wnode.ClientContext = 1;
        properties.etw.LogFileMode =
            EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        properties.etw.BufferSize = 32;
        properties.etw.MinimumBuffers = 4;
        properties.etw.MaximumBuffers = 16;
        properties.etw.FlushTimer = 1;
        properties.etw.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        properties
    }
}

type Counters = Mutex<HashMap<u32, [u64; 2]>>;

pub struct Trace {
    handle: CONTROLTRACE_HANDLE,
    worker: Option<JoinHandle<()>>,
    consumer: Option<PROCESSTRACE_HANDLE>,
    counters: Arc<Counters>,
    enabled: [bool; 2],
    stamp: Instant,
}

impl Trace {
    pub fn open(purpose: &str) -> Option<Self> {
        let mut session = 0;
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
        // The name stays the same between runs, so a session left behind by a crash is found and
        // stopped here. The logon session keeps two signed-in users apart.
        let mut name = crate::data::wide(&format!("RamControl-{purpose}-{session}"));
        let mut stale = Properties::new();
        unsafe {
            ControlTraceW(
                CONTROLTRACE_HANDLE { Value: 0 },
                name.as_ptr(),
                &mut stale.etw,
                EVENT_TRACE_CONTROL_STOP,
            );
        }
        let mut properties = Properties::new();
        let mut handle = CONTROLTRACE_HANDLE { Value: 0 };
        if unsafe { StartTraceW(&mut handle, name.as_ptr(), &mut properties.etw) } != 0 {
            return None;
        }
        let mut trace = Self {
            handle,
            worker: None,
            consumer: None,
            counters: Arc::new(Mutex::new(HashMap::new())),
            enabled: [false; 2],
            stamp: Instant::now(),
        };
        for (index, (id, keywords)) in [(DISK, 0), (NETWORK, 0x30)].into_iter().enumerate() {
            trace.enabled[index] = unsafe {
                EnableTraceEx2(
                    handle,
                    &id,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                    TRACE_LEVEL_VERBOSE as u8,
                    keywords,
                    0,
                    0,
                    null(),
                )
            } == 0;
        }
        if !trace.enabled.contains(&true) {
            return None;
        }
        let counters = trace.counters.clone();
        let mut log = EVENT_TRACE_LOGFILEW::default();
        log.LoggerName = name.as_mut_ptr();
        log.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(event);
        log.Context = Arc::as_ptr(&counters).cast_mut().cast();
        let consumer = unsafe { OpenTraceW(&mut log) };
        if consumer.Value == u64::MAX {
            return None;
        }
        trace.consumer = Some(consumer);
        trace.worker = Some(thread::spawn(move || {
            let _context = counters;
            unsafe {
                ProcessTrace(&consumer, 1, null(), null());
            }
        }));
        Some(trace)
    }

    pub fn sample(&mut self) -> Interval {
        let now = Instant::now();
        let elapsed = now.duration_since(self.stamp).as_secs_f64();
        self.stamp = now;
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.is_finished())
        {
            return Interval::default();
        }
        let Ok(mut counters) = self.counters.lock() else {
            return Interval::default();
        };
        Interval {
            bytes: std::mem::take(&mut *counters),
            elapsed,
            enabled: self.enabled,
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        unsafe {
            ControlTraceW(
                self.handle,
                null(),
                &mut Properties::new().etw,
                EVENT_TRACE_CONTROL_STOP,
            );
            if let Some(consumer) = self.consumer {
                CloseTrace(consumer);
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

unsafe extern "system" fn event(record: *mut EVENT_RECORD) {
    let record = unsafe { &*record };
    if record.UserData.is_null() || record.UserContext.is_null() {
        return;
    }
    let header = &record.EventHeader;
    let data = unsafe {
        std::slice::from_raw_parts(record.UserData.cast::<u8>(), record.UserDataLength as usize)
    };
    let Some((pid, bytes, index)) = event_values(header, data) else {
        return;
    };
    if pid == 0 || pid == u32::MAX {
        return;
    }
    let counters = unsafe { &*record.UserContext.cast::<Counters>() };
    if let Ok(mut counts) = counters.lock() {
        let bytes_for_pid = &mut counts.entry(pid).or_default()[index];
        *bytes_for_pid = bytes_for_pid.saturating_add(bytes as u64);
    }
}

fn event_values(header: &EVENT_HEADER, data: &[u8]) -> Option<(u32, u32, usize)> {
    let read = |offset| {
        data.get(offset..offset + 4)?
            .try_into()
            .ok()
            .map(u32::from_le_bytes)
    };
    let id = header.EventDescriptor.Id;
    // Both IPv4 and IPv6 send/receive events begin with the PID and byte count. The TCP copy
    // events (18, 34) are left out: they describe copies inside the protocol, not traffic.
    if same_guid(&header.ProviderId, &NETWORK)
        && matches!(id, 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59)
    {
        Some((read(0)?, read(4)?, 1))
    } else if same_guid(&header.ProviderId, &DISK) && matches!(id, 10 | 11) {
        Some((header.ProcessId, read(8)?, 0))
    } else {
        None
    }
}

fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_events_count_only_sent_and_received_bytes() {
        let mut data = [0u8; 8];
        data[..4].copy_from_slice(&42u32.to_le_bytes());
        data[4..].copy_from_slice(&1500u32.to_le_bytes());
        let mut header: EVENT_HEADER = unsafe { std::mem::zeroed() };
        header.ProviderId = NETWORK;
        for id in [10, 11, 26, 27, 42, 43, 58, 59] {
            header.EventDescriptor.Id = id;
            assert_eq!(event_values(&header, &data), Some((42, 1500, 1)));
        }
        for id in [14, 15, 18, 30, 34] {
            header.EventDescriptor.Id = id;
            assert_eq!(event_values(&header, &data), None);
        }
    }
}
