//! Real time and CPU placement (V12): the `SYS_NICE` capability and the CPU of
//! the audio thread.
//!
//! The audio thread is pinned to a CPU taken from the process's own affinity
//! mask, never to a fixed number. A whole core (all SMT siblings inside the mask)
//! is preferred. All other threads are kept off those CPUs when the mask has two
//! or more CPUs. Every failure is a warning, never an error.

use std::path::Path;

/// `CAP_SYS_NICE` (linux/capability.h).
pub const CAP_SYS_NICE: u32 = 23;

/// Parse a kernel CPU list such as `0-1,4,6-7`. Bad parts are skipped.
pub fn parse_cpu_list(text: &str) -> Vec<usize> {
    let mut cpus = Vec::new();
    for part in text.trim().split(',') {
        let part = part.trim();
        let range = match part.split_once('-') {
            Some((a, b)) => a.trim().parse::<usize>().ok().zip(b.trim().parse().ok()),
            None => part.parse::<usize>().ok().map(|n| (n, n)),
        };
        if let Some((a, b)) = range {
            // 8192 is the kernel's CPU limit; it also bounds a corrupt range.
            if a <= b && b < 8192 {
                cpus.extend(a..=b);
            }
        }
    }
    cpus.sort_unstable();
    cpus.dedup();
    cpus
}

/// The CPUs that share a core with `cpu` (including itself). Without SMT
/// information the core is the CPU alone.
pub fn core_of(sysfs_cpu_dir: &Path, cpu: usize) -> Vec<usize> {
    let path = sysfs_cpu_dir
        .join(format!("cpu{cpu}"))
        .join("topology/thread_siblings_list");
    let list = std::fs::read_to_string(path)
        .map(|t| parse_cpu_list(&t))
        .unwrap_or_default();
    if list.contains(&cpu) {
        list
    } else {
        vec![cpu]
    }
}

/// Where the audio thread runs and where everything else may run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CpuPlan {
    /// CPUs of the audio thread; empty: no pinning.
    pub audio: Vec<usize>,
    /// CPUs for all other threads (the mask without `audio`; the whole mask when
    /// nothing is pinned).
    pub others: Vec<usize>,
}

/// Choose the CPUs of the audio thread from `mask` (sorted, unique).
///
/// - Fewer than two CPUs: no pinning.
/// - Otherwise the highest-numbered whole core that leaves at least one CPU of
///   the mask to the other threads (low CPUs often take interrupts and the
///   process's other work).
/// - If no whole core qualifies (for example the mask is one core with its SMT
///   siblings): the highest-numbered CPU alone.
pub fn plan_cpus(mask: &[usize], core: impl Fn(usize) -> Vec<usize>) -> CpuPlan {
    let mut mask: Vec<usize> = mask.to_vec();
    mask.sort_unstable();
    mask.dedup();
    if mask.len() < 2 {
        return CpuPlan {
            audio: Vec::new(),
            others: mask,
        };
    }
    let mut audio = None;
    for &cpu in mask.iter().rev() {
        let siblings = core(cpu);
        let inside = siblings.iter().all(|s| mask.contains(s));
        if inside && siblings.len() < mask.len() {
            audio = Some(siblings);
            break;
        }
    }
    let audio = audio.unwrap_or_else(|| vec![*mask.last().expect("two or more CPUs")]);
    let others = mask
        .iter()
        .copied()
        .filter(|c| !audio.contains(c))
        .collect();
    CpuPlan { audio, others }
}

/// The CPUs this process may use (`sched_getaffinity` of the calling thread).
pub fn current_mask() -> Result<Vec<usize>, String> {
    // SAFETY: cpu_set_t is plain data; the call fills it for its size.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok((0..libc::CPU_SETSIZE as usize)
            .filter(|c| libc::CPU_ISSET(*c, &set))
            .collect())
    }
}

fn cpu_set(cpus: &[usize]) -> libc::cpu_set_t {
    // SAFETY: cpu_set_t is plain data.
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    for &c in cpus.iter().filter(|c| **c < libc::CPU_SETSIZE as usize) {
        // SAFETY: c is below CPU_SETSIZE.
        unsafe { libc::CPU_SET(c, &mut set) };
    }
    set
}

/// Restrict the calling thread (and the threads it starts later) to `cpus`.
pub fn set_current_thread_cpus(cpus: &[usize]) -> Result<(), String> {
    if cpus.is_empty() {
        return Ok(());
    }
    let set = cpu_set(cpus);
    // SAFETY: valid set; pid 0 is the calling thread.
    let r = unsafe { libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// Pin another thread of this process.
pub fn set_thread_cpus(thread: libc::pthread_t, cpus: &[usize]) -> Result<(), String> {
    let set = cpu_set(cpus);
    // SAFETY: a live pthread of this process and a valid set.
    let r = unsafe {
        libc::pthread_setaffinity_np(thread, std::mem::size_of::<libc::cpu_set_t>(), &set)
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(r).to_string())
    }
}

/// Make `SCHED_FIFO` with `priority` the policy of `thread`. The caller needs the
/// capability in its effective set (see `raise_sys_nice`).
pub fn set_thread_fifo(thread: libc::pthread_t, priority: u8) -> Result<(), String> {
    let param = libc::sched_param {
        sched_priority: i32::from(priority),
    };
    // SAFETY: a live pthread of this process and a valid parameter.
    let r = unsafe { libc::pthread_setschedparam(thread, libc::SCHED_FIFO, &param) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(r).to_string())
    }
}

impl CpuPlan {
    /// The plan for this process from its own mask and `/sys`. An error reading the
    /// mask gives an empty plan and a message for the log.
    pub fn detect() -> (Self, Option<String>) {
        Self::detect_in(Path::new("/sys/devices/system/cpu"))
    }

    pub fn detect_in(sysfs_cpu_dir: &Path) -> (Self, Option<String>) {
        match current_mask() {
            Ok(mask) => (plan_cpus(&mask, |c| core_of(sysfs_cpu_dir, c)), None),
            Err(e) => (Self::default(), Some(format!("sched_getaffinity: {e}"))),
        }
    }
}

// ---- capability ----------------------------------------------------------

/// `struct __user_cap_data_struct`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct CapData {
    pub effective: u32,
    pub permitted: u32,
    pub inheritable: u32,
}

#[repr(C)]
struct CapHeader {
    version: u32,
    pid: i32,
}

const CAP_VERSION_3: u32 = 0x2008_0522;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raise {
    /// The capability was effective already.
    Already,
    /// It was permitted and is now effective.
    Raised,
    /// It is not in the permitted set (no file capability, or not granted).
    NotPermitted,
}

/// Pure part of the raise: set `cap` in the effective set when it is permitted.
pub fn raise_in(data: &mut [CapData; 2], cap: u32) -> Raise {
    let (word, bit) = ((cap / 32) as usize, 1u32 << (cap % 32));
    if data[word].effective & bit != 0 {
        Raise::Already
    } else if data[word].permitted & bit != 0 {
        data[word].effective |= bit;
        Raise::Raised
    } else {
        Raise::NotPermitted
    }
}

/// Raise `CAP_SYS_NICE` from permitted to effective in the calling thread. Threads
/// started afterwards inherit it. The image carries the capability as a file
/// capability (`setcap cap_sys_nice+p`), because Kubernetes puts `SYS_NICE` only
/// in the bounding set of a process that does not run as root.
pub fn raise_sys_nice() -> Result<Raise, String> {
    let mut header = CapHeader {
        version: CAP_VERSION_3,
        pid: 0,
    };
    let mut data = [CapData::default(); 2];
    // SAFETY: header and a two-element data array as capget(2) wants for version 3.
    let r = unsafe { libc::syscall(libc::SYS_capget, &mut header, data.as_mut_ptr()) };
    if r != 0 {
        return Err(format!("capget: {}", std::io::Error::last_os_error()));
    }
    let result = raise_in(&mut data, CAP_SYS_NICE);
    if result == Raise::Raised {
        // SAFETY: as above; the data came from capget with one bit added.
        let r = unsafe { libc::syscall(libc::SYS_capset, &mut header, data.as_ptr()) };
        if r != 0 {
            return Err(format!("capset: {}", std::io::Error::last_os_error()));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smt(pairs: &[(usize, usize)]) -> impl Fn(usize) -> Vec<usize> + '_ {
        move |c| {
            pairs
                .iter()
                .find(|(a, b)| *a == c || *b == c)
                .map_or(vec![c], |(a, b)| vec![*a, *b])
        }
    }

    #[test]
    fn cpu_lists_parse() {
        assert_eq!(parse_cpu_list("0-1,4,6-7\n"), vec![0, 1, 4, 6, 7]);
        assert_eq!(parse_cpu_list("3"), vec![3]);
        assert_eq!(parse_cpu_list(""), Vec::<usize>::new());
        assert_eq!(parse_cpu_list("x,2-1,5, 7 - 8"), vec![5, 7, 8]);
        assert_eq!(parse_cpu_list("0-99999"), Vec::<usize>::new());
    }

    #[test]
    fn smt_pairs_pin_the_highest_whole_core() {
        // 4 CPUs of two cores: (0,2) and (1,3), like many Intel layouts.
        let plan = plan_cpus(&[0, 1, 2, 3], smt(&[(0, 2), (1, 3)]));
        assert_eq!(plan.audio, vec![1, 3]);
        assert_eq!(plan.others, vec![0, 2]);
    }

    #[test]
    fn a_core_only_partly_in_the_mask_is_skipped() {
        // cpuset 1,2,3: core (1,3) is whole, core (0,2) is not.
        let plan = plan_cpus(&[1, 2, 3], smt(&[(0, 2), (1, 3)]));
        assert_eq!(plan.audio, vec![1, 3]);
        assert_eq!(plan.others, vec![2]);
        // cpuset 0,1,2: only (0,2) is whole.
        let plan = plan_cpus(&[0, 1, 2], smt(&[(0, 2), (1, 3)]));
        assert_eq!(plan.audio, vec![0, 2]);
        assert_eq!(plan.others, vec![1]);
    }

    #[test]
    fn without_smt_the_highest_cpu_is_taken() {
        let plan = plan_cpus(&[2, 3, 4, 5], |c| vec![c]);
        assert_eq!(plan.audio, vec![5]);
        assert_eq!(plan.others, vec![2, 3, 4]);
    }

    #[test]
    fn a_single_core_with_two_threads_pins_one_cpu() {
        let plan = plan_cpus(&[6, 7], smt(&[(6, 7)]));
        assert_eq!(plan.audio, vec![7]);
        assert_eq!(plan.others, vec![6]);
    }

    #[test]
    fn one_cpu_or_no_cpu_means_no_pinning() {
        assert_eq!(plan_cpus(&[4], |c| vec![c]).audio, Vec::<usize>::new());
        assert_eq!(plan_cpus(&[4], |c| vec![c]).others, vec![4]);
        assert_eq!(plan_cpus(&[], |c| vec![c]), CpuPlan::default());
    }

    #[test]
    fn siblings_come_from_sysfs() {
        let dir = tempfile::tempdir().unwrap();
        for (cpu, list) in [(0, "0,2"), (1, "1,3"), (2, "0,2"), (3, "1,3")] {
            let t = dir.path().join(format!("cpu{cpu}/topology"));
            std::fs::create_dir_all(&t).unwrap();
            std::fs::write(t.join("thread_siblings_list"), format!("{list}\n")).unwrap();
        }
        assert_eq!(core_of(dir.path(), 3), vec![1, 3]);
        // missing file or a list without the CPU itself: the CPU alone
        assert_eq!(core_of(dir.path(), 9), vec![9]);
        std::fs::write(dir.path().join("cpu0/topology/thread_siblings_list"), "5-6").unwrap();
        assert_eq!(core_of(dir.path(), 0), vec![0]);
    }

    #[test]
    fn the_real_mask_gives_a_consistent_plan() {
        let (plan, err) = CpuPlan::detect();
        assert!(err.is_none());
        let mask = current_mask().unwrap();
        assert!(!mask.is_empty());
        for c in plan.audio.iter().chain(&plan.others) {
            assert!(mask.contains(c));
        }
        assert_eq!(plan.audio.is_empty(), mask.len() < 2);
    }

    #[test]
    fn the_capability_is_raised_only_when_permitted() {
        let bit = 1u32 << (CAP_SYS_NICE % 32);
        let mut d = [CapData::default(); 2];
        assert_eq!(raise_in(&mut d, CAP_SYS_NICE), Raise::NotPermitted);
        assert_eq!(d[0].effective, 0);
        d[0].permitted = bit;
        assert_eq!(raise_in(&mut d, CAP_SYS_NICE), Raise::Raised);
        assert_eq!(d[0].effective, bit);
        assert_eq!(raise_in(&mut d, CAP_SYS_NICE), Raise::Already);
        // only that bit moves
        let mut d = [CapData::default(); 2];
        d[0].permitted = u32::MAX;
        raise_in(&mut d, CAP_SYS_NICE);
        assert_eq!(d[0].effective, bit);
        assert_eq!(d[1].effective, 0);
    }

    /// V8: ending the runtime with `shutdown_timeout` does not wait for a long
    /// blocking job (analysis, decoding), unlike dropping it.
    #[test]
    fn a_running_blocking_job_does_not_hold_the_runtime() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let started = std::sync::Arc::new(std::sync::Barrier::new(2));
        let b = started.clone();
        rt.spawn_blocking(move || {
            b.wait();
            std::thread::sleep(std::time::Duration::from_secs(20));
        });
        started.wait();
        let t = std::time::Instant::now();
        rt.shutdown_timeout(std::time::Duration::from_millis(200));
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_real_capability_call_does_not_fail() {
        // Root: Already or Raised. Without the capability: NotPermitted.
        assert!(raise_sys_nice().is_ok());
    }
}
