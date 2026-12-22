//! The Mac resources side: a sampler thread, the last 30 minutes in memory, and the history store.
//!
//! It samples every 2 s while a page is open and every 15 s otherwise. The counters are
//! cumulative, so averages stay right at either pace.
pub mod groups;
pub mod store;
pub mod sys;

use crate::util::{log, now_ms};
use groups::Groups;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};
use store::{APPS_STEP, AppTotals, SYSTEM_STEP, Store, SystemRow};

pub const LIVE_MS: u64 = 2000;
const IDLE_MS: u64 = 15_000;
const MAX_POLL_MS: u64 = 10_000;
/// Rates over a shorter interval than this are mostly noise.
const MIN_GAP: Duration = Duration::from_millis(500);
const HISTORY_MS: i64 = 1_800_000;
const TOP_PER_GROUP: usize = 6;
const SHIPPED: &str = include_str!("../../config/groups.json");

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub t: i64,
    cpu: f64,
    user: f64,
    system: f64,
    mem_used: u64,
    swap_used: u64,
    app: u64,
    wired: u64,
    compressed: u64,
    gpu: Option<f64>,
    rx: Option<f64>,
    tx: Option<f64>,
    io: Option<f64>,
    power: Option<f32>,
}

#[derive(Serialize)]
struct MachineInfo {
    cores: usize,
    model: String,
    memory: u64,
    host: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Cpu {
    user: f64,
    system: f64,
    cores: Vec<f64>,
    /// The part of each core spent on macOS itself.
    cores_system: Vec<f64>,
    total: f64,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct Gpu {
    utilization: Option<f64>,
    renderer: Option<f64>,
    memory_bytes: Option<u64>,
    freq_mhz: Option<u32>,
}

#[derive(Serialize)]
struct Fan {
    name: String,
    rpm: u32,
    max: Option<u32>,
}

#[derive(Serialize)]
struct Battery {
    percent: u8,
    charging: bool,
    plugged: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Power {
    system: f32,
    chip: f32,
    cpu: f32,
    gpu: f32,
    ane: f32,
    ram: f32,
    display: Option<f32>,
    cpu_temp: Option<f32>,
    gpu_temp: Option<f32>,
    fans: Vec<Fan>,
    battery: Option<Battery>,
}

#[derive(Serialize)]
struct ProcRow {
    pid: i32,
    name: String,
    cpu: f64,
    gpu: f64,
    memory: u64,
}

#[derive(Serialize)]
struct Group {
    name: String,
    cpu: f64,
    gpu: f64,
    memory: u64,
    processes: usize,
    procs: Vec<ProcRow>,
}

pub struct Snapshot {
    t: i64,
    interval_sec: Option<f64>,
    cpu: Option<Cpu>,
    memory: sys::Memory,
    gpu: Gpu,
    rx: Option<f64>,
    tx: Option<f64>,
    io: Option<f64>,
    disk: Option<(u64, u64)>,
    power: Option<Power>,
    process_count: usize,
    groups: Vec<Group>,
}

/// One sample's use per app: (app id, CPU seconds, GPU seconds, bytes).
struct Slice {
    t: i64,
    dt: f64,
    rows: Box<[(u32, f32, f32, f32)]>,
}

#[derive(Default, Clone, Copy)]
struct Acc {
    cpu: f64,
    gpu: f64,
    mem_sec: f64,
    mem_peak: f64,
}

impl Acc {
    fn add(&mut self, row: &(u32, f32, f32, f32), dt: f64) {
        self.cpu += f64::from(row.1);
        self.gpu += f64::from(row.2);
        self.mem_sec += f64::from(row.3) * dt;
        self.mem_peak = self.mem_peak.max(f64::from(row.3));
    }
}

#[derive(Default)]
struct Shared {
    latest: Option<Snapshot>,
    history: VecDeque<Point>,
    slices: VecDeque<Slice>,
    names: Vec<String>,
    ids: HashMap<String, u32>,
    since_start: HashMap<u32, Acc>,
    since_start_sec: f64,
    /// Samples taken so far; pages wait for it to grow.
    seq: u64,
    viewers: usize,
    /// The menu bar panel is open: it asks again every so many ms, the second value, instead of streaming.
    polled: Option<(Instant, u64)>,
    /// Turned off in the settings: nothing is measured.
    off: bool,
}

impl Shared {
    fn live(&self) -> bool {
        self.pace() < IDLE_MS
    }

    /// Time between samples, in ms: as often as someone looks.
    fn pace(&self) -> u64 {
        match self.polled {
            _ if self.viewers > 0 => LIVE_MS,
            Some((t, every)) if t.elapsed() < Duration::from_millis(every + 2 * LIVE_MS) => every,
            _ => IDLE_MS,
        }
    }

    fn id(&mut self, name: &str) -> u32 {
        if let Some(id) = self.ids.get(name) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names.push(name.to_string());
        self.ids.insert(name.to_string(), id);
        id
    }

    fn summarize(&self, acc: &HashMap<u32, Acc>, covered: f64) -> Vec<AppTotals> {
        let mut out: Vec<_> = acc
            .iter()
            .map(|(id, a)| AppTotals {
                name: self.names[*id as usize].clone(),
                cpu_seconds: a.cpu,
                gpu_seconds: a.gpu,
                memory_avg: if covered > 0.0 { a.mem_sec / covered } else { 0.0 },
                memory_peak: a.mem_peak,
            })
            .collect();
        out.sort_by(|a, b| b.memory_avg.total_cmp(&a.memory_avg));
        out
    }

    /// Totals per app for samples in [from, to). An app absent for part of it counts as 0 there.
    fn range(&self, from: i64, to: i64) -> (f64, Vec<AppTotals>) {
        let mut acc: HashMap<u32, Acc> = HashMap::new();
        let mut covered = 0.0;
        for s in self.slices.iter().filter(|s| s.t >= from && s.t < to) {
            covered += s.dt;
            for r in &s.rows {
                acc.entry(r.0).or_default().add(r, s.dt);
            }
        }
        (covered, self.summarize(&acc, covered))
    }

    fn minute(&self, t: i64) -> Option<SystemRow> {
        let pts: Vec<_> = self.history.iter().filter(|p| p.t >= t && p.t < t + SYSTEM_STEP).collect();
        if pts.is_empty() {
            return None;
        }
        let avg = |f: fn(&Point) -> Option<f64>| {
            let v: Vec<f64> = pts.iter().filter_map(|p| f(p)).collect();
            (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
        };
        Some([
            avg(|p| Some(p.cpu)),
            avg(|p| Some(p.mem_used as f64)),
            avg(|p| Some(p.app as f64)),
            avg(|p| Some(p.wired as f64)),
            avg(|p| Some(p.compressed as f64)),
            avg(|p| Some(p.swap_used as f64)),
            avg(|p| p.gpu),
            avg(|p| p.rx),
            avg(|p| p.tx),
            avg(|p| p.io),
        ])
    }
}

/// What is remembered about a process between samples.
struct Tracked {
    key: u64,
    /// Command line behind the names below; a process can change it while it runs.
    args: String,
    group: String,
    label: String,
    seen: i64,
    cpu: f64,
    gpu: Option<u64>,
    rss: u64,
    cpu_pct: f64,
    gpu_pct: f64,
    /// Use since the previous sample, not yet credited to its app.
    cpu_new: f64,
    gpu_new: f64,
}

pub struct Mac {
    shared: Mutex<Shared>,
    tick: Condvar,
    pub store: Mutex<Store>,
    dir: PathBuf,
    machine: MachineInfo,
    started: i64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps the sampler at the live pace while a page is open.
pub struct Viewer<'a>(&'a Mac);
impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        lock(&self.0.shared).viewers -= 1;
    }
}

impl Mac {
    pub fn new(dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let keep = std::env::var("RECURSOS_KEEP_DAYS").ok().and_then(|v| v.parse().ok()).unwrap_or(90);
        let m = sys::machine();
        Ok(Self {
            shared: Mutex::default(),
            tick: Condvar::new(),
            store: Mutex::new(Store::open(&dir.join("history.db"), keep)?),
            dir,
            machine: MachineInfo { cores: m.cores, model: m.model, memory: m.memory, host: m.host },
            started: now_ms(),
        })
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn set_on(&self, on: bool) {
        lock(&self.shared).off = !on;
        self.tick.notify_all();
    }

    pub fn watch(&self) -> Viewer<'_> {
        lock(&self.shared).viewers += 1;
        self.tick.notify_all();
        Viewer(self)
    }

    /// The next sample after `seen` as an event payload, or `None` when none came in time.
    pub fn next_sample(&self, seen: &mut u64, wait: Duration) -> Option<String> {
        let s = lock(&self.shared);
        let (s, _) = self.tick.wait_timeout_while(s, wait, |s| s.seq <= *seen).unwrap_or_else(|e| e.into_inner());
        if s.seq <= *seen {
            return None;
        }
        *seen = s.seq;
        let snap = s.latest.as_ref()?;
        snap.cpu.as_ref()?;
        let point = s.history.back().map(|p| serde_json::to_string(p).unwrap_or_default());
        Some(format!("{{\"snapshot\":{},\"point\":{}}}", self.render(snap), point.unwrap_or("null".into())))
    }

    pub fn state_json(&self) -> String {
        let s = lock(&self.shared);
        let snap = s.latest.as_ref().map_or("null".into(), |x| self.render(x));
        let history = serde_json::to_string(&s.history).unwrap_or("[]".into());
        format!("{{\"snapshot\":{snap},\"history\":{history},\"intervalMs\":{LIVE_MS}}}")
    }

    /// The numbers the menu bar shows. `every` is how often, in ms, the open panel will ask again.
    pub fn now_json(&self, every: Option<u64>) -> String {
        let mut s = lock(&self.shared);
        if let Some(every) = every {
            let start = !s.live();
            s.polled = Some((Instant::now(), every.clamp(LIVE_MS, MAX_POLL_MS)));
            if start {
                self.tick.notify_all();
            }
        }
        let Some(x) = s.latest.as_ref().filter(|_| !s.off) else { return "null".into() };
        let row = |g: &&Group| serde_json::json!({"name": g.name, "memory": g.memory, "cpu": g.cpu, "gpu": g.gpu});
        let top: Vec<_> = x.groups.iter().take(5).map(|g| row(&g)).collect();
        let mut by_cpu: Vec<_> = x.groups.iter().collect();
        by_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        let (m, power, (disk_total, disk_free)) = (&x.memory, x.power.as_ref(), x.disk.unzip());
        serde_json::json!({
            "t": x.t, "memUsed": x.memory.used, "memTotal": self.machine.memory, "pressure": x.memory.pressure,
            "swapUsed": x.memory.swap_used, "cpu": x.cpu.as_ref().map(|c| c.total), "gpu": x.gpu.utilization,
            "watts": power.map(|p| p.system), "top": top, "topCpu": by_cpu.iter().take(5).map(row).collect::<Vec<_>>(),
            "memory": {"app": m.app, "wired": m.wired, "compressed": m.compressed, "cached": m.cached, "swapTotal": m.swap_total},
            "cores": x.cpu.as_ref().map(|c| &c.cores), "coresSystem": x.cpu.as_ref().map(|c| &c.cores_system), "gpuMemory": x.gpu.memory_bytes,
            "rx": x.rx, "tx": x.tx, "io": x.io, "diskTotal": disk_total, "diskFree": disk_free,
            "cpuTemp": power.and_then(|p| p.cpu_temp), "gpuTemp": power.and_then(|p| p.gpu_temp),
            "battery": power.and_then(|p| p.battery.as_ref()), "uptimeSec": sys::uptime_sec(), "model": self.machine.model,
        })
        .to_string()
    }

    fn render(&self, x: &Snapshot) -> String {
        let m = &x.memory;
        let (total, free) = x.disk.unzip();
        serde_json::json!({
            "t": x.t, "intervalSec": x.interval_sec,
            "machine": {
                "cores": self.machine.cores, "model": self.machine.model, "memory": self.machine.memory, "host": self.machine.host,
                "uptimeSec": sys::uptime_sec(), "load": sys::load(),
            },
            "cpu": x.cpu,
            "memory": {
                "total": self.machine.memory, "app": m.app, "wired": m.wired, "compressed": m.compressed, "cached": m.cached, "used": m.used,
                "swapins": m.swapins, "swapouts": m.swapouts, "pressure": m.pressure, "swapUsed": m.swap_used, "swapTotal": m.swap_total,
            },
            "gpu": x.gpu,
            "network": {"rx": x.rx, "tx": x.tx},
            "disk": {"io": x.io, "total": total, "free": free},
            "power": x.power,
            "processCount": x.process_count,
            "groups": x.groups,
        })
        .to_string()
    }

    pub fn window_json(&self, seconds: Option<i64>) -> String {
        let s = lock(&self.shared);
        let now = now_ms();
        let (seconds, groups) = match seconds {
            Some(sec) => s.range(now - sec * 1000, i64::MAX),
            None => ((now - self.started) as f64 / 1000.0, s.summarize(&s.since_start, s.since_start_sec)),
        };
        serde_json::json!({"seconds": seconds, "groups": groups}).to_string()
    }

    fn load_groups(&self) -> Result<Groups, String> {
        let user = std::fs::read_to_string(self.dir.join("groups.json")).ok();
        Groups::load(SHIPPED, user.as_deref())
    }

    /// Samples whenever this half is on. Runs in its own thread.
    pub fn run(&self) {
        loop {
            drop(self.tick.wait_while(lock(&self.shared), |s| s.off));
            self.sample_while_on();
            // What was in memory would look like the present when turned on again.
            let mut s = lock(&self.shared);
            (s.latest, s.history, s.slices) = Default::default();
            drop(s);
            crate::util::release_memory();
        }
    }

    fn sample_while_on(&self) {
        let mut c = Collector::new(self.load_groups().unwrap_or_else(|e| {
            log(&format!("groups.json ignored: {e}"));
            Groups::load(SHIPPED, None).unwrap()
        }));
        let groups_file = self.dir.join("groups.json");
        let modified = || -> Option<SystemTime> { std::fs::metadata(&groups_file).ok()?.modified().ok() };
        let mut groups_at = modified();
        let mut saver = Saver::new(now_ms());
        let mut live = false;
        loop {
            let at = Instant::now();
            if modified() != groups_at {
                groups_at = modified();
                match self.load_groups() {
                    Ok(g) => c.set_groups(g),
                    Err(e) => log(&format!("groups.json not reloaded: {e}")),
                }
            }
            self.sample(&mut c, live);
            saver.save(self);

            let mut s = lock(&self.shared);
            let woke_live = live;
            loop {
                if s.off {
                    return;
                }
                let pace = Duration::from_millis(s.pace());
                live = s.live();
                // A page that just opened gets a fresh sample at once, unless one was just taken.
                let wait = if (live && !woke_live) || s.history.is_empty() { MIN_GAP } else { pace };
                let left = wait.saturating_sub(at.elapsed());
                if left.is_zero() {
                    break;
                }
                s = self.tick.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
    }

    fn sample(&self, c: &mut Collector, live: bool) {
        let now = now_ms();
        let (snap, point, slice) = c.sample(now, live);
        let mut s = lock(&self.shared);
        if let Some((dt, rows)) = slice {
            let rows: Box<[_]> = rows.into_iter().map(|(name, cpu, gpu, mem)| (s.id(&name), cpu as f32, gpu as f32, mem as f32)).collect();
            for r in &rows {
                s.since_start.entry(r.0).or_default().add(r, dt);
            }
            s.since_start_sec += dt;
            s.slices.push_back(Slice { t: now, dt, rows });
        }
        s.history.extend(point);
        while s.history.front().is_some_and(|p| p.t < now - HISTORY_MS) {
            s.history.pop_front();
        }
        while s.slices.front().is_some_and(|p| p.t < now - HISTORY_MS) {
            s.slices.pop_front();
        }
        s.latest = Some(snap);
        s.seq += 1;
        drop(s);
        self.tick.notify_all();
    }
}

/// Writes each finished minute (system) and 5-minute slot (apps) to the history.
struct Saver {
    minute: i64,
    slot: i64,
    pruned: i64,
}

impl Saver {
    fn new(start: i64) -> Self {
        Self { minute: start / SYSTEM_STEP * SYSTEM_STEP, slot: start / APPS_STEP * APPS_STEP, pruned: 0 }
    }

    fn save(&mut self, mac: &Mac) {
        self.save_at(mac, now_ms());
    }

    /// Each counter moves only past what was written, so a failed save is retried from memory.
    fn save_at(&mut self, mac: &Mac, now: i64) {
        let (minute, slot) = (now / SYSTEM_STEP * SYSTEM_STEP, now / APPS_STEP * APPS_STEP);
        // Older samples are gone from memory, or only partly there.
        self.minute = self.minute.max(minute - HISTORY_MS + APPS_STEP);
        self.slot = self.slot.max(slot - HISTORY_MS + APPS_STEP);
        if self.minute == minute && self.slot == slot {
            return;
        }
        let result: rusqlite::Result<()> = (|| {
            while self.minute < minute {
                let (row, (seconds, apps)) = {
                    let s = lock(&mac.shared);
                    (s.minute(self.minute), s.range(self.minute, self.minute + SYSTEM_STEP))
                };
                if let Some(r) = row {
                    let store = lock(&mac.store);
                    store.save_system(self.minute, &r)?;
                    if seconds > 0.0 {
                        store.save_peaks(self.minute, &r, seconds, &apps)?;
                    }
                }
                self.minute += SYSTEM_STEP;
            }
            while self.slot < slot {
                let (covered, apps) = lock(&mac.shared).range(self.slot, self.slot + APPS_STEP);
                if covered > 0.0 {
                    lock(&mac.store).save_apps(self.slot, &apps)?;
                }
                self.slot += APPS_STEP;
            }
            if now - self.pruned > 3_600_000 {
                lock(&mac.store).prune(now)?;
                self.pruned = now;
            }
            Ok(())
        })();
        if let Err(e) = result {
            log(&format!("history not saved, will retry: {e}"));
        }
    }
}

type SliceRows = Vec<(String, f64, f64, u64)>;

fn open_sensors() -> Option<macmon::Sampler> {
    macmon::Sampler::new().map_err(|e| log(&format!("no GPU or power sensors: {e}"))).ok()
}

struct Collector {
    groups: Groups,
    sensors: Option<macmon::Sampler>,
    procs: HashMap<i32, Tracked>,
    prev_t: Option<i64>,
    cores: Vec<sys::CoreTicks>,
    net: sys::Counters,
    ps_at: i64,
    names_at: i64,
    sensors_at: i64,
    disk: Option<(u64, u64)>,
    disk_at: i64,
}

impl Collector {
    fn new(groups: Groups) -> Self {
        Self { groups, sensors: open_sensors(), procs: HashMap::new(), prev_t: None, cores: Vec::new(), net: Default::default(), ps_at: 0, names_at: 0, sensors_at: now_ms(), disk: None, disk_at: 0 }
    }

    fn set_groups(&mut self, groups: Groups) {
        self.groups = groups;
        for p in self.procs.values_mut() {
            p.key = 0; // name every process again
        }
        self.ps_at = 0;
        log("groups.json reloaded");
    }

    fn sample(&mut self, now: i64, live: bool) -> (Snapshot, Option<Point>, Option<(f64, SliceRows)>) {
        let dt = self.prev_t.map(|t| ((now - t) as f64 / 1000.0).max(0.001));

        let cores = sys::cpu_ticks();
        let cpu = (dt.is_some() && cores.len() == self.cores.len() && !cores.is_empty()).then(|| {
            let per: Vec<(f64, f64)> = cores
                .iter()
                .zip(&self.cores)
                .map(|(c, p)| {
                    let (u, s, i) = (c.user.wrapping_sub(p.user), c.system.wrapping_sub(p.system), c.idle.wrapping_sub(p.idle));
                    let total = (f64::from(u) + f64::from(s) + f64::from(i)).max(1.0);
                    (f64::from(u) / total * 100.0, f64::from(s) / total * 100.0)
                })
                .collect();
            let n = per.len() as f64;
            let (user, system) = (per.iter().map(|c| c.0).sum::<f64>() / n, per.iter().map(|c| c.1).sum::<f64>() / n);
            Cpu { user, system, cores: per.iter().map(|c| c.0 + c.1).collect(), cores_system: per.iter().map(|c| c.1).collect(), total: user + system }
        });
        self.cores = cores;

        self.update_processes(now, live);
        let (groups, rows) = self.group_up(dt);

        let memory = sys::memory();
        // After a failed reading the next one still covers all that moved in between.
        let net = sys::network();
        let rate = |of: fn((u64, u64)) -> u64| Some(of(sys::moved(&self.net, net.as_ref()?)) as f64 / dt?);
        let (rx, tx) = (rate(|m| m.0), rate(|m| m.1));
        self.net = net.unwrap_or(std::mem::take(&mut self.net));
        if now - self.disk_at > 30_000 {
            self.disk = sys::disk_space();
            self.disk_at = now;
        }
        if self.sensors.is_none() && now - self.sensors_at > 300_000 {
            self.sensors_at = now;
            self.sensors = open_sensors();
        }
        let m = self.sensors.as_mut().and_then(|s| s.get_metrics_now().ok());
        let io = m.as_ref().and_then(|m| match (m.disk_read, m.disk_write) {
            (None, None) => None,
            (r, w) => Some((r.unwrap_or(0) + w.unwrap_or(0)) as f64),
        });
        let gpu = m.as_ref().map_or(Gpu::default(), |m| Gpu {
            utilization: Some(f64::from(m.gpu_active_ratio) * 100.0),
            renderer: None,
            memory_bytes: m.gpu_mem_in_use,
            freq_mhz: Some(m.gpu_freq_mhz),
        });
        let power = m.map(|m| Power {
            system: m.sys_power,
            chip: m.chip_power,
            cpu: m.cpu_power,
            gpu: m.gpu_power,
            ane: m.ane_power,
            ram: m.ram_power,
            display: m.display_power,
            cpu_temp: m.temp.cpu_temp_avg,
            gpu_temp: m.temp.gpu_temp_avg,
            fans: m.fans.into_iter().map(|f| Fan { name: f.name, rpm: f.rpm, max: f.max_rpm }).collect(),
            battery: m.battery_percent.map(|percent| Battery {
                percent,
                charging: m.battery_charging.unwrap_or(false),
                plugged: m.battery_plugged.unwrap_or(false),
            }),
        });

        let point = cpu.as_ref().map(|c| Point {
            t: now,
            cpu: c.total,
            user: c.user,
            system: c.system,
            mem_used: memory.used,
            swap_used: memory.swap_used,
            app: memory.app,
            wired: memory.wired,
            compressed: memory.compressed,
            gpu: gpu.utilization,
            rx,
            tx,
            io,
            power: power.as_ref().map(|p| p.system),
        });
        self.prev_t = Some(now);
        let process_count = self.procs.len();
        let snap = Snapshot { t: now, interval_sec: dt, cpu, memory, gpu, rx, tx, io, disk: self.disk, power, process_count, groups };
        (snap, point, dt.map(|d| (d, rows)))
    }

    /// Reads this user's processes directly, and everyone's through `ps` now and then.
    fn update_processes(&mut self, now: i64, live: bool) {
        for p in self.procs.values_mut() {
            (p.cpu_new, p.gpu_new) = (0.0, 0.0);
        }
        let alive: HashSet<i32> = sys::all_pids().into_iter().collect();
        self.procs.retain(|pid, _| alive.contains(pid));
        let first = self.prev_t.is_none();

        let recheck = now - self.names_at >= IDLE_MS as i64 - 1000;
        if recheck {
            self.names_at = now;
        }
        let since = self.prev_t.unwrap_or(now);

        let mut others = HashSet::new();
        for pid in &alive {
            match sys::own_proc(*pid) {
                Some(p) => {
                    let new = self.procs.get(pid).is_none_or(|t| t.key != p.key);
                    if new || recheck {
                        match self.describe(*pid) {
                            Some((path, args)) if new || self.procs[pid].args != args => self.track(&p, &path, &args, first, since),
                            None if new => continue,
                            _ => {}
                        }
                    }
                    self.credit(&p, now);
                }
                None => drop(others.insert(*pid)),
            }
        }

        if now - self.ps_at >= if live { 6000 } else { 60_000 } {
            let since = if self.ps_at == 0 { since } else { self.ps_at };
            self.ps_at = now;
            let rows: Vec<_> = sys::ps_all().into_iter().filter(|(p, _)| others.contains(&p.pid)).collect();
            let new: Vec<i32> = rows.iter().filter(|(p, _)| self.procs.get(&p.pid).is_none_or(|t| t.key != p.key)).map(|(p, _)| p.pid).collect();
            let args = if new.is_empty() { HashMap::new() } else { sys::ps_args(&new) };
            for (p, path) in &rows {
                if new.contains(&p.pid) {
                    self.track(p, path, args.get(&p.pid).map_or("", String::as_str), first, since);
                }
                self.credit(p, now);
            }
        }

        for (pid, ns) in sys::gpu_times() {
            let Some(p) = self.procs.get_mut(&pid) else { continue };
            // A closed GPU client takes its time with it: count only growth.
            p.gpu_new = p.gpu.map_or(0.0, |old| ns.saturating_sub(old) as f64 / 1e9);
            p.gpu = Some(ns);
        }
        let dt = self.prev_t.map(|t| ((now - t) as f64 / 1000.0).max(0.001));
        for p in self.procs.values_mut() {
            p.gpu_pct = dt.map_or(0.0, |d| (p.gpu_new / d * 100.0).min(100.0));
        }
    }

    /// Program and command line of one of this user's processes.
    fn describe(&self, pid: i32) -> Option<(String, String)> {
        let argv = sys::argv(pid)?;
        let path = argv.first().cloned().unwrap_or_default();
        let mut args = argv.join(" ");
        if self.groups.is_interpreter(&path) && groups::has_relative_script(&args) {
            if let Some(cwd) = sys::cwd(pid) {
                args = groups::absolute_args(&args, &cwd);
            }
        }
        Some((path, args))
    }

    fn track(&mut self, p: &sys::Proc, path: &str, args: &str, first: bool, since: i64) {
        // A process that started after `since`, the last look at its kind, has used all its CPU
        // time since then; one that only runs another program now keeps its count.
        let (cpu, gpu, seen) = match self.procs.get(&p.pid) {
            Some(old) if p.cpu >= old.cpu => (old.cpu, old.gpu, old.seen),
            _ if first => (p.cpu, None, since),
            _ => (0.0, None, since),
        };
        let t = Tracked {
            key: p.key,
            args: args.to_string(),
            group: self.groups.group_of(path, args),
            label: groups::label(path, args),
            seen,
            cpu,
            gpu,
            rss: 0,
            cpu_pct: 0.0,
            gpu_pct: 0.0,
            cpu_new: 0.0,
            gpu_new: 0.0,
        };
        self.procs.insert(p.pid, t);
    }

    fn credit(&mut self, p: &sys::Proc, now: i64) {
        let has_prev = self.prev_t.is_some();
        let Some(t) = self.procs.get_mut(&p.pid) else { return };
        t.cpu_new = (p.cpu - t.cpu).max(0.0);
        t.cpu_pct = if has_prev && now > t.seen { t.cpu_new / ((now - t.seen) as f64 / 1000.0) * 100.0 } else { 0.0 };
        (t.cpu, t.rss, t.seen) = (p.cpu, p.rss, now);
    }

    fn group_up(&self, dt: Option<f64>) -> (Vec<Group>, SliceRows) {
        let mut by: HashMap<&str, (Vec<(i32, &Tracked)>, f64, f64)> = HashMap::new();
        for (pid, p) in &self.procs {
            let g = by.entry(&p.group).or_default();
            g.0.push((*pid, p));
            g.1 += p.cpu_new;
            g.2 += p.gpu_new;
        }
        let mut rows = Vec::with_capacity(if dt.is_some() { by.len() } else { 0 });
        let mut out: Vec<Group> = by
            .into_iter()
            .map(|(name, (mut ps, cpu_s, gpu_s))| {
                let memory = ps.iter().map(|(_, p)| p.rss).sum();
                if dt.is_some() {
                    rows.push((name.to_string(), cpu_s, gpu_s, memory));
                }
                ps.sort_by(|(_, a), (_, b)| b.rss.cmp(&a.rss).then(b.cpu_pct.total_cmp(&a.cpu_pct)));
                Group {
                    name: name.to_string(),
                    cpu: ps.iter().map(|(_, p)| p.cpu_pct).sum(),
                    gpu: ps.iter().map(|(_, p)| p.gpu_pct).sum(),
                    memory,
                    processes: ps.len(),
                    procs: ps
                        .iter()
                        .take(TOP_PER_GROUP)
                        .map(|(pid, p)| ProcRow { pid: *pid, name: p.label.clone(), cpu: p.cpu_pct, gpu: p.gpu_pct, memory: p.rss })
                        .collect(),
                }
            })
            .collect();
        out.sort_by(|a, b| b.memory.cmp(&a.memory).then(b.cpu.total_cmp(&a.cpu)));
        (out, rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn mac(d: &TempDir) -> Mac {
        Mac::new(d.path("data")).unwrap()
    }

    fn add_sample(m: &Mac, t: i64, cpu: f64) {
        let mut s = lock(&m.shared);
        let id = s.id("App");
        s.slices.push_back(Slice { t, dt: 2.0, rows: Box::new([(id, 1.0, 0.0, 1e9)]) });
        s.history.push_back(Point {
            t, cpu, user: cpu, system: 0.0, mem_used: 1, swap_used: 0, app: 1, wired: 0, compressed: 0,
            gpu: None, rx: None, tx: None, io: None, power: None,
        });
    }

    #[test]
    fn a_failed_save_is_retried_until_it_works() {
        let d = TempDir::new();
        let m = mac(&d);
        let t0 = 1_800_000_000_000;
        add_sample(&m, t0 + 1000, 10.0);
        add_sample(&m, t0 + 61_000, 20.0);
        let mut saver = Saver::new(t0);
        let other = rusqlite::Connection::open(d.path("data/history.db")).unwrap();
        other.execute_batch("ALTER TABLE system RENAME TO away").unwrap();
        saver.save_at(&m, t0 + APPS_STEP);
        other.execute_batch("ALTER TABLE away RENAME TO system").unwrap();
        saver.save_at(&m, t0 + APPS_STEP + 1000);
        let r = lock(&m.store).query(t0, t0 + APPS_STEP, "", None).unwrap();
        assert_eq!(r["system"].as_array().unwrap().len(), 2);
        assert_eq!(r["apps"][0]["cpuSeconds"], 2.0);
    }

    #[test]
    fn collects_this_mac() {
        let mut c = Collector::new(Groups::load(SHIPPED, None).unwrap());
        c.sample(now_ms(), false);
        let mut busy = std::process::Command::new("/bin/sh").args(["-c", "while :; do :; done"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let (snap, point, slice) = c.sample(now_ms(), false);
        let tracked = c.procs.get(&(busy.id() as i32)).map(|p| p.cpu_new);
        busy.kill().unwrap();
        busy.wait().unwrap();
        assert!(tracked.unwrap() > 0.1, "a new process brings the CPU time it already used");
        assert!(point.is_some() && slice.unwrap().1.len() > 5);
        assert!(snap.groups.iter().all(|g| g.cpu < 100.0 * 64.0));
    }
}
