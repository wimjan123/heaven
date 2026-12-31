//! Opt-in critical-path tracing (Chrome Trace JSON) and lightweight counters gated by `HEAVEN_TRACE`.
//!
//! When `HEAVEN_TRACE` is unset, every helper short-circuits on a single relaxed check with zero allocations.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum Metric {
    SeenOf = 0,
    SeenIsStill = 1,
    TrailRead = 2,
    TrailReadBytes = 3,
    LiveFolder = 4,
    StoreStamp = 5,
    StoreHit = 6,
    StoreMiss = 7,
    GpuIdle = 8,
    ShaderCacheHit = 9,
    ShaderCacheMiss = 10,
    DrawCall = 11,
}

impl Metric {
    const ALL: [(Self, &'static str); 12] = [
        (Self::SeenOf, "seen_of"),
        (Self::SeenIsStill, "seen_is_still"),
        (Self::TrailRead, "trail_read"),
        (Self::TrailReadBytes, "trail_read_bytes"),
        (Self::LiveFolder, "live_folder"),
        (Self::StoreStamp, "store_stamp"),
        (Self::StoreHit, "store_hit"),
        (Self::StoreMiss, "store_miss"),
        (Self::GpuIdle, "gpu_idle"),
        (Self::ShaderCacheHit, "shader_cache_hit"),
        (Self::ShaderCacheMiss, "shader_cache_miss"),
        (Self::DrawCall, "draw_call"),
    ];
}

struct Event {
    ph: char,
    cat: &'static str,
    name: String,
    tid: u64,
    ts_us: u64,
    dur_us: u64,
    detail: Option<String>,
    counter_val: Option<u64>,
}

struct State {
    path: PathBuf,
    origin: Instant,
    events: Mutex<Vec<Event>>,
    threads: Mutex<HashMap<std::thread::ThreadId, (u64, String)>>,
    next_tid: AtomicU64,
    counters: [AtomicU64; 12],
}

static STATE: OnceLock<Option<State>> = OnceLock::new();

fn state() -> Option<&'static State> {
    STATE
        .get_or_init(|| {
            let path = std::env::var_os("HEAVEN_TRACE").filter(|it| !it.is_empty()).map(PathBuf::from)?;
            Some(State {
                path,
                origin: Instant::now(),
                events: Mutex::new(Vec::with_capacity(4096)),
                threads: Mutex::new(HashMap::new()),
                next_tid: AtomicU64::new(1),
                counters: std::array::from_fn(|_| AtomicU64::new(0)),
            })
        })
        .as_ref()
}

/// Initialize the trace origin as early as possible (no-op if `HEAVEN_TRACE` is unset).
pub fn init() {
    let _ = state();
}

#[inline]
pub fn enabled() -> bool {
    state().is_some()
}

/// Microseconds elapsed since trace origin, or 0 if tracing is disabled.
pub fn now_us() -> u64 {
    state().map_or(0, |s| s.origin.elapsed().as_micros() as u64)
}

fn current_tid(s: &State) -> u64 {
    let id = std::thread::current().id();
    let mut map = s.threads.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&(tid, _)) = map.get(&id) {
        return tid;
    }
    let tid = s.next_tid.fetch_add(1, Ordering::Relaxed);
    let name = std::thread::current().name().map(str::to_owned).unwrap_or_else(|| format!("thread-{tid}"));
    map.insert(id, (tid, name));
    tid
}

pub struct Span {
    active: Option<ActiveSpan>,
}

struct ActiveSpan {
    cat: &'static str,
    name: String,
    detail: Option<String>,
    start_us: u64,
    tid: u64,
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(span) = self.active.take()
            && let Some(s) = state()
        {
            let end_us = s.origin.elapsed().as_micros() as u64;
            let dur_us = end_us.saturating_sub(span.start_us);
            let mut events = s.events.lock().unwrap_or_else(|e| e.into_inner());
            events.push(Event { ph: 'X', cat: span.cat, name: span.name, tid: span.tid, ts_us: span.start_us, dur_us, detail: span.detail, counter_val: None });
        }
    }
}

#[inline]
pub fn span(cat: &'static str, name: &'static str) -> Span {
    let Some(s) = state() else { return Span { active: None } };
    let start_us = s.origin.elapsed().as_micros() as u64;
    let tid = current_tid(s);
    Span { active: Some(ActiveSpan { cat, name: name.to_owned(), detail: None, start_us, tid }) }
}

#[inline]
pub fn span_detail(cat: &'static str, name: &'static str, detail: impl FnOnce() -> String) -> Span {
    let Some(s) = state() else { return Span { active: None } };
    let start_us = s.origin.elapsed().as_micros() as u64;
    let tid = current_tid(s);
    Span { active: Some(ActiveSpan { cat, name: name.to_owned(), detail: Some(detail()), start_us, tid }) }
}

pub fn instant(cat: &'static str, name: &'static str, detail: &str) {
    let Some(s) = state() else { return };
    let ts_us = s.origin.elapsed().as_micros() as u64;
    let tid = current_tid(s);
    let mut events = s.events.lock().unwrap_or_else(|e| e.into_inner());
    events.push(Event {
        ph: 'i',
        cat,
        name: name.to_owned(),
        tid,
        ts_us,
        dur_us: 0,
        detail: (!detail.is_empty()).then(|| detail.to_owned()),
        counter_val: None,
    });
}

pub fn counter(name: &'static str, value: u64) {
    let Some(s) = state() else { return };
    let ts_us = s.origin.elapsed().as_micros() as u64;
    let tid = current_tid(s);
    let mut events = s.events.lock().unwrap_or_else(|e| e.into_inner());
    events.push(Event { ph: 'C', cat: "counter", name: name.to_owned(), tid, ts_us, dur_us: 0, detail: None, counter_val: Some(value) });
}

/// Record a GPU pass duration (placed on a synthetic `gpu` track at the current timestamp).
pub fn record_gpu_pass(name: &str, dur_ms: f32) {
    let Some(s) = state() else { return };
    let ts_us = s.origin.elapsed().as_micros() as u64;
    let dur_us = (f64::from(dur_ms.max(0.0)) * 1000.0).round() as u64;
    let mut events = s.events.lock().unwrap_or_else(|e| e.into_inner());
    events.push(Event { ph: 'X', cat: "gpu_pass", name: name.to_owned(), tid: 9999, ts_us, dur_us, detail: None, counter_val: None });
}

#[inline]
pub fn count(metric: Metric) {
    if let Some(s) = state() {
        s.counters[metric as usize].fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn count_add(metric: Metric, n: u64) {
    if let Some(s) = state() {
        s.counters[metric as usize].fetch_add(n, Ordering::Relaxed);
    }
}

pub fn snapshot_counters() -> BTreeMap<&'static str, u64> {
    let mut out = BTreeMap::new();
    if let Some(s) = state() {
        for (metric, label) in Metric::ALL {
            out.insert(label, s.counters[metric as usize].load(Ordering::Relaxed));
        }
    }
    out
}

pub fn proc_snapshot() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = fs::read_to_string("/proc/self/io") {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(':')
                    && let Ok(val) = v.trim().parse::<u64>()
                {
                    out.insert(format!("io_{}", k.trim()), val);
                }
            }
        }
        if let Ok(text) = fs::read_to_string("/proc/self/status") {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    if matches!(key, "VmRSS" | "VmHWM" | "Threads" | "voluntary_ctxt_switches" | "nonvoluntary_ctxt_switches")
                        && let Some(first) = v.split_whitespace().next()
                        && let Ok(val) = first.parse::<u64>()
                    {
                        out.insert(key.to_owned(), val);
                    }
                }
            }
        }
    }
    out
}

/// Write accumulated Chrome Trace JSON to `HEAVEN_TRACE` (and `<path>.meta.json`).
pub fn flush() {
    let Some(s) = state() else { return };
    let _ = flush_to(s, &s.path);
}

fn flush_to(s: &State, path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let pid = std::process::id();
    let threads: Vec<(u64, String)> = {
        let map = s.threads.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<_> = map.values().cloned().collect();
        list.sort_by_key(|(tid, _)| *tid);
        list
    };
    let events_guard = s.events.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = serde_json::Map::new();
    let mut trace_events = Vec::with_capacity(events_guard.len() + threads.len() + 2);
    for (tid, name) in &threads {
        trace_events.push(serde_json::json!({
            "ph": "M",
            "pid": pid,
            "tid": tid,
            "name": "thread_name",
            "args": { "name": name }
        }));
    }
    trace_events.push(serde_json::json!({
        "ph": "M",
        "pid": pid,
        "tid": 9999,
        "name": "thread_name",
        "args": { "name": "gpu-passes" }
    }));
    for ev in events_guard.iter() {
        let obj = match ev.ph {
            'X' => {
                if let Some(detail) = &ev.detail {
                    serde_json::json!({
                        "ph": "X", "cat": ev.cat, "name": ev.name,
                        "pid": pid, "tid": ev.tid, "ts": ev.ts_us, "dur": ev.dur_us,
                        "args": { "detail": detail }
                    })
                } else {
                    serde_json::json!({
                        "ph": "X", "cat": ev.cat, "name": ev.name,
                        "pid": pid, "tid": ev.tid, "ts": ev.ts_us, "dur": ev.dur_us
                    })
                }
            }
            'i' => {
                if let Some(detail) = &ev.detail {
                    serde_json::json!({
                        "ph": "i", "s": "g", "cat": ev.cat, "name": ev.name,
                        "pid": pid, "tid": ev.tid, "ts": ev.ts_us,
                        "args": { "detail": detail }
                    })
                } else {
                    serde_json::json!({
                        "ph": "i", "s": "g", "cat": ev.cat, "name": ev.name,
                        "pid": pid, "tid": ev.tid, "ts": ev.ts_us
                    })
                }
            }
            'C' => serde_json::json!({
                "ph": "C", "cat": ev.cat, "name": ev.name,
                "pid": pid, "tid": ev.tid, "ts": ev.ts_us,
                "args": { "value": ev.counter_val.unwrap_or(0) }
            }),
            _ => continue,
        };
        trace_events.push(obj);
    }
    drop(events_guard);

    out.insert("traceEvents".into(), serde_json::Value::Array(trace_events));
    out.insert("counters".into(), serde_json::to_value(snapshot_counters()).unwrap_or_default());
    out.insert("proc".into(), serde_json::to_value(proc_snapshot()).unwrap_or_default());
    out.insert("total_us".into(), serde_json::json!(s.origin.elapsed().as_micros() as u64));

    let tmp = path.with_extension(format!("tmp.{pid}"));
    let mut file = fs::File::create(&tmp)?;
    serde_json::to_writer(&mut file, &serde_json::Value::Object(out))?;
    file.flush()?;
    fs::rename(&tmp, path)?;
    Ok(())
}
