//! Direct macOS readings: no commands are launched here except `ps` for other users' processes.
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType, kCFAllocatorDefault};
use core_foundation::dictionary::{CFDictionary, CFMutableDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use libc::{c_char, c_int, c_void};
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::mem::{size_of, zeroed};
use std::sync::LazyLock;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFMutableDictionaryRef, iter: *mut u32) -> i32;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IORegistryEntryGetChildIterator(entry: u32, plane: *const c_char, iter: *mut u32) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: CFStringRef, alloc: *const c_void, options: u32) -> *const c_void;
    fn IOObjectRelease(object: u32) -> i32;
}

#[allow(deprecated)]
static HOST: LazyLock<libc::mach_port_t> = LazyLock::new(|| unsafe { libc::mach_host_self() });

/// Reads a sysctl of a fixed-size type by name.
fn sysctl<T>(name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let mut size = size_of::<T>();
    unsafe {
        let mut v: T = zeroed();
        let ok = libc::sysctlbyname(name.as_ptr(), (&raw mut v).cast(), &mut size, std::ptr::null_mut(), 0) == 0;
        (ok && size <= size_of::<T>()).then_some(v)
    }
}

/// Reads a variable-size sysctl by MIB.
fn sysctl_bytes(mib: &mut [c_int]) -> Option<Vec<u8>> {
    let mut size = 0;
    unsafe {
        let n = mib.len() as u32;
        if libc::sysctl(mib.as_mut_ptr(), n, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
        size += size / 8; // the answer can grow between the two calls
        let mut buf = vec![0u8; size];
        if libc::sysctl(mib.as_mut_ptr(), n, buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
        buf.truncate(size);
        Some(buf)
    }
}

pub struct Machine {
    pub cores: usize,
    pub model: String,
    pub memory: u64,
    pub host: String,
}

pub fn machine() -> Machine {
    let model: [u8; 128] = sysctl("machdep.cpu.brand_string").unwrap_or([0; 128]);
    let mut host = [0u8; 256];
    unsafe { libc::gethostname(host.as_mut_ptr().cast(), 255) };
    let text = |b: &[u8]| CStr::from_bytes_until_nul(b).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Machine {
        cores: sysctl::<i32>("hw.logicalcpu").unwrap_or(1) as usize,
        model: text(&model),
        memory: sysctl("hw.memsize").unwrap_or(0),
        host: text(&host),
    }
}

pub fn uptime_sec() -> i64 {
    sysctl::<libc::timeval>("kern.boottime").map_or(0, |b| crate::util::now_ms() / 1000 - b.tv_sec)
}

pub fn load() -> [f64; 3] {
    let mut l = [0.0; 3];
    unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
    l
}

/// Ticks since boot of one core: user (nice included), system, idle.
#[derive(Clone, Copy, Default)]
pub struct CoreTicks {
    pub user: u32,
    pub system: u32,
    pub idle: u32,
}

pub fn cpu_ticks() -> Vec<CoreTicks> {
    let (mut cores, mut info, mut count) = (0, std::ptr::null_mut(), 0);
    unsafe {
        if libc::host_processor_info(*HOST, libc::PROCESSOR_CPU_LOAD_INFO, &mut cores, &mut info, &mut count) != 0 {
            return Vec::new();
        }
        let raw = std::slice::from_raw_parts(info, count as usize);
        let out = raw
            .chunks_exact(4)
            .map(|c| CoreTicks { user: (c[0] as u32).wrapping_add(c[3] as u32), system: c[1] as u32, idle: c[2] as u32 })
            .collect();
        #[allow(deprecated)]
        libc::vm_deallocate(libc::mach_task_self(), info as usize, count as usize * size_of::<c_int>());
        out
    }
}

/// Memory in bytes, matching Activity Monitor: used = app (anonymous − purgeable) + wired + compressed.
#[derive(Clone, Copy, Default)]
pub struct Memory {
    pub app: u64,
    pub wired: u64,
    pub compressed: u64,
    pub cached: u64,
    pub used: u64,
    pub swapins: u64,
    pub swapouts: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub pressure: &'static str,
}

pub fn memory() -> Memory {
    let mut vm: libc::vm_statistics64 = unsafe { zeroed() };
    let mut count = (size_of::<libc::vm_statistics64>() / size_of::<c_int>()) as u32;
    unsafe { libc::host_statistics64(*HOST, libc::HOST_VM_INFO64, (&raw mut vm).cast(), &mut count) };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let app = u64::from(vm.internal_page_count).saturating_sub(vm.purgeable_count.into()) * page;
    let wired = u64::from(vm.wire_count) * page;
    let compressed = u64::from(vm.compressor_page_count) * page;
    let swap: Option<libc::xsw_usage> = sysctl("vm.swapusage");
    Memory {
        app,
        wired,
        compressed,
        cached: (u64::from(vm.external_page_count) + u64::from(vm.purgeable_count)) * page,
        used: app + wired + compressed,
        swapins: vm.swapins,
        swapouts: vm.swapouts,
        swap_used: swap.map_or(0, |s| s.xsu_used),
        swap_total: swap.map_or(0, |s| s.xsu_total),
        pressure: match sysctl::<u32>("kern.memorystatus_vm_pressure_level") {
            Some(1) => "normal",
            Some(2) => "warning",
            Some(4) => "critical",
            _ => "unknown",
        },
    }
}

/// Bytes received and sent by each interface since it appeared, by its index.
pub type Counters = std::collections::HashMap<u16, (u64, u64)>;

/// `None` when the system did not answer.
pub fn network() -> Option<Counters> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let buf = sysctl_bytes(&mut mib).filter(|b| !b.is_empty())?;
    let (mut all, mut at) = (Counters::new(), 0);
    while at + 4 <= buf.len() {
        let len = u16::from_ne_bytes([buf[at], buf[at + 1]]) as usize;
        if len == 0 || at + len > buf.len() {
            break;
        }
        if c_int::from(buf[at + 3]) == libc::RTM_IFINFO2 && len >= size_of::<libc::if_msghdr2>() {
            let m: libc::if_msghdr2 = unsafe { std::ptr::read_unaligned(buf[at..].as_ptr().cast()) };
            let d = m.ifm_data;
            // What goes through a VPN or a bridge is counted once, by the interface that carries it.
            if m.ifm_flags & libc::IFF_LOOPBACK == 0 && !matches!(d.ifi_type, IFT_OTHER | IFT_BRIDGE) {
                all.insert(m.ifm_index, (d.ifi_ibytes, d.ifi_obytes));
            }
        }
        at += len;
    }
    Some(all)
}

/// Bytes moved between two readings. An interface that was not in the first one, or that started
/// again from zero, says nothing about this stretch: its counter covers everything since it appeared.
pub fn moved(old: &Counters, new: &Counters) -> (u64, u64) {
    new.iter().filter_map(|(i, n)| Some((old.get(i)?, n))).fold((0, 0), |(rx, tx), (o, n)| {
        (rx + n.0.saturating_sub(o.0), tx + n.1.saturating_sub(o.1))
    })
}

/// Interface types of `net/if_types.h`: tunnels and bridges.
const IFT_OTHER: u8 = 0x01;
const IFT_BRIDGE: u8 = 0xd1;

/// Total and available bytes of the system volume, as `df` shows them.
pub fn disk_space() -> Option<(u64, u64)> {
    unsafe {
        let mut s: libc::statfs = zeroed();
        (libc::statfs(c"/".as_ptr(), &mut s) == 0).then(|| (s.f_blocks * u64::from(s.f_bsize), s.f_bavail * u64::from(s.f_bsize)))
    }
}

/// One process as seen by either source.
pub struct Proc {
    pub pid: i32,
    pub rss: u64,
    pub cpu: f64,
    /// Changes when a pid is reused or the process runs another program.
    pub key: u64,
}

#[allow(deprecated)]
fn ticks_to_seconds() -> f64 {
    static K: LazyLock<f64> = LazyLock::new(|| unsafe {
        let mut tb: libc::mach_timebase_info = zeroed();
        libc::mach_timebase_info(&mut tb);
        f64::from(tb.numer) / f64::from(tb.denom) / 1e9
    });
    *K
}

fn hash(parts: &[&[u8]]) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    for p in parts {
        h.write(p);
    }
    h.finish()
}

pub fn all_pids() -> Vec<i32> {
    let mut pids = vec![0i32; 4096];
    loop {
        let bytes = (pids.len() * 4) as c_int;
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) }.max(0) as usize;
        if n < pids.len() {
            pids.truncate(n);
            return pids;
        }
        pids.resize(pids.len() * 2, 0);
    }
}

/// A process this user may inspect; `None` for other users' (macOS answers those only to root).
pub fn own_proc(pid: i32) -> Option<Proc> {
    let size = size_of::<libc::proc_taskallinfo>() as c_int;
    unsafe {
        let mut i: libc::proc_taskallinfo = zeroed();
        if libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, (&raw mut i).cast(), size) != size {
            return None;
        }
        let comm = i.pbsd.pbi_comm.map(|c| c as u8);
        Some(Proc {
            pid,
            rss: i.ptinfo.pti_resident_size,
            cpu: (i.ptinfo.pti_total_user + i.ptinfo.pti_total_system) as f64 * ticks_to_seconds(),
            key: hash(&[&i.pbsd.pbi_start_tvsec.to_ne_bytes(), &i.pbsd.pbi_start_tvusec.to_ne_bytes(), &comm]),
        })
    }
}

/// Arguments of one of this user's processes, `argv[0]` first.
pub fn argv(pid: i32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let buf = sysctl_bytes(&mut mib)?;
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?) as usize;
    let rest = &buf[4..];
    let path_end = rest.iter().position(|b| *b == 0)?;
    let start = path_end + rest[path_end..].iter().position(|b| *b != 0)?;
    Some(rest[start..].split(|b| *b == 0).take(argc).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

pub fn cwd(pid: i32) -> Option<String> {
    let size = size_of::<libc::proc_vnodepathinfo>() as c_int;
    unsafe {
        let mut i: libc::proc_vnodepathinfo = zeroed();
        if libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut i).cast(), size) != size {
            return None;
        }
        let path = CStr::from_ptr(i.pvi_cdir.vip_path.as_ptr().cast()).to_string_lossy().into_owned();
        (!path.is_empty()).then_some(path)
    }
}

fn run(cmd: &str, args: &[&str]) -> String {
    let out = std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// `ps` cumulative CPU time ("[[dd-]hh:]mm:ss.cc") to seconds.
fn ps_seconds(s: &str) -> f64 {
    let (days, rest) = s.split_once('-').map_or((0.0, s), |(d, r)| (d.parse().unwrap_or(0.0), r));
    days * 86_400.0 + rest.split(':').fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0))
}

fn parse_ps(out: &str) -> Vec<(Proc, String)> {
    let mut rows = Vec::new();
    for line in out.lines() {
        let mut rest = line.trim_start();
        let mut next = || {
            let (a, b) = rest.split_once(char::is_whitespace)?;
            rest = b.trim_start();
            Some(a)
        };
        let (Some(pid), Some(rss), Some(time)) = (next(), next(), next()) else { continue };
        let (Ok(pid), Ok(rss)) = (pid.parse(), rss.parse::<u64>()) else { continue };
        let path = rest.trim_end().to_string();
        rows.push((Proc { pid, rss: rss * 1024, cpu: ps_seconds(time), key: hash(&[path.as_bytes()]) }, path));
    }
    rows
}

/// Every process with its program path, through the setuid `ps`: the only unprivileged way to
/// see system processes such as WindowServer. About 30 ms of CPU, so it is called sparingly.
pub fn ps_all() -> Vec<(Proc, String)> {
    parse_ps(&run("/bin/ps", &["-axo", "pid=,rss=,time=,comm="]))
}

/// Full command lines of the given processes.
pub fn ps_args(pids: &[i32]) -> HashMap<i32, String> {
    let list = pids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
    run("/bin/ps", &["-o", "pid=,args=", "-p", &list])
        .lines()
        .filter_map(|l| {
            let (pid, args) = l.trim_start().split_once(' ')?;
            Some((pid.parse().ok()?, args.to_string()))
        })
        .collect()
}

struct IoObject(u32);
impl Drop for IoObject {
    fn drop(&mut self) {
        unsafe { IOObjectRelease(self.0) };
    }
}
impl Iterator for IoObject {
    type Item = IoObject;
    fn next(&mut self) -> Option<IoObject> {
        let next = unsafe { IOIteratorNext(self.0) };
        (next != 0).then_some(IoObject(next))
    }
}
impl IoObject {
    fn property(&self, key: &CFString) -> Option<CFType> {
        unsafe {
            let v = IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), kCFAllocatorDefault, 0);
            (!v.is_null()).then(|| CFType::wrap_under_create_rule(v))
        }
    }
}

/// GPU nanoseconds used by each process's open GPU clients, as Activity Monitor counts them.
/// The clients are unregistered children of the accelerator service.
pub fn gpu_times() -> HashMap<i32, u64> {
    let creator_key = CFString::from_static_string("IOUserClientCreator");
    let usage_key = CFString::from_static_string("AppUsage");
    let time_key = CFString::from_static_string("accumulatedGPUTime");
    let mut out = HashMap::new();
    let mut iter = 0;
    if unsafe { IOServiceGetMatchingServices(0, IOServiceMatching(c"IOAccelerator".as_ptr()), &mut iter) } != 0 {
        return out;
    }
    for gpu in IoObject(iter) {
        let mut kids = 0;
        if unsafe { IORegistryEntryGetChildIterator(gpu.0, c"IOService".as_ptr(), &mut kids) } != 0 {
            continue;
        }
        for client in IoObject(kids) {
            let creator = client.property(&creator_key).and_then(|v| v.downcast_into::<CFString>()).map(|s| s.to_string());
            let pid = creator.as_deref().and_then(|c| c.strip_prefix("pid ")?.split(',').next()?.parse::<i32>().ok());
            let (Some(pid), Some(usage)) = (pid, client.property(&usage_key).and_then(|v| v.downcast_into::<CFArray>())) else { continue };
            for entry in usage.iter() {
                let ns = unsafe {
                    CFType::wrap_under_get_rule(*entry)
                        .downcast_into::<CFDictionary>()
                        .and_then(|d| d.find(time_key.as_CFTypeRef()).map(|v| CFType::wrap_under_get_rule(*v)))
                        .and_then(|v| v.downcast_into::<CFNumber>())
                        .and_then(|n| n.to_i64())
                };
                *out.entry(pid).or_insert(0) += ns.unwrap_or(0).max(0) as u64;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ps_rows() {
        let rows = parse_ps("  419 20480 1-02:03:04.50 /System/Library/Core Services/WindowServer\n    1  10   0:01.25 /sbin/launchd\n");
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].0.pid, rows[0].0.rss), (419, 20480 * 1024));
        assert_eq!(rows[0].0.cpu, 93_784.5);
        assert_eq!(rows[0].1, "/System/Library/Core Services/WindowServer");
        assert_eq!(rows[1].0.cpu, 1.25);
    }

    #[test]
    fn reads_this_mac() {
        let me = std::process::id() as i32;
        assert!(all_pids().contains(&me));
        assert!(own_proc(me).unwrap().rss > 0);
        assert!(!argv(me).unwrap().is_empty());
        assert_eq!(cwd(me).unwrap(), std::env::current_dir().unwrap().to_string_lossy());
        assert!(own_proc(1).is_none(), "launchd belongs to root");
        let m = memory();
        assert!(m.used > 0 && m.used < machine().memory * 2);
        assert_eq!(cpu_ticks().len(), machine().cores);
        assert!(disk_space().unwrap().0 > 0);
    }

    #[test]
    fn only_what_moved_since_the_last_reading_counts() {
        let of = |v: &[(u16, u64, u64)]| v.iter().map(|&(i, rx, tx)| (i, (rx, tx))).collect::<Counters>();
        assert_eq!(moved(&of(&[(1, 100, 10), (2, 5, 5)]), &of(&[(1, 150, 12), (2, 6, 5)])), (51, 2));
        // An interface that appears, or comes back, brings its whole counter.
        assert_eq!(moved(&of(&[(1, 100, 10)]), &of(&[(1, 101, 10), (2, 9_000_000, 9_000_000)])), (1, 0));
        assert_eq!(moved(&of(&[(1, 100, 10)]), &of(&[(1, 40, 11)])), (0, 1));
        assert_eq!(moved(&of(&[]), &of(&[(1, 9_000_000, 9_000_000)])), (0, 0));
    }
}
