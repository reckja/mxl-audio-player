//! Listening to the live playback in the browser («Monitor»).
//!
//! The audio thread writes a stereo downmix of every monitored player (group) into a ring. The hub
//! thread here reads the rings every few milliseconds and mixes, for every listening browser, the
//! groups it asked for into that browser's queue. A stream thread of `preview` encodes the queue
//! as Opus and publishes it to MediaMTX. For listening only: it is tens of milliseconds behind
//! the outputs and not sample-aligned with them.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::{Shared, MAX_GROUPS, MAX_OUTPUTS};

/// Sources of the hub: the players' groups first, then the outputs (slot order).
const SOURCES: usize = MAX_GROUPS + MAX_OUTPUTS;

/// At most this much waits in a browser's queue (samples, interleaved stereo): 100 ms.
const QUEUE_MAX: usize = 9_600;

#[derive(Clone, Copy)]
pub struct Wanted {
    /// Every player, also those added later.
    pub all: bool,
    pub groups: [bool; MAX_GROUPS],
    /// These outputs, as they go out (the stereo downmix of the output).
    pub outputs: [bool; MAX_OUTPUTS],
}

impl Wanted {
    pub fn none() -> Self {
        Self {
            all: false,
            groups: [false; MAX_GROUPS],
            outputs: [false; MAX_OUTPUTS],
        }
    }

    /// Source `i` of the hub: a group below `MAX_GROUPS`, above it an output.
    fn wants(&self, i: usize) -> bool {
        if i < MAX_GROUPS {
            self.all || self.groups[i]
        } else {
            self.outputs[i - MAX_GROUPS]
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.all && !self.groups.iter().any(|g| *g) && !self.outputs.iter().any(|o| *o)
    }
}

/// Several listened sources add up: above 0.9 the sum bends towards 1.0 (never above) instead of
/// clipping hard.
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.9;
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        x.signum() * (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh())
    }
}

/// What one listening browser gets.
pub struct Feed {
    wanted: Mutex<Wanted>,
    queue: Mutex<VecDeque<f32>>,
    /// The stream thread has ended.
    pub closed: AtomicBool,
}

impl Feed {
    pub fn new(wanted: Wanted) -> Arc<Self> {
        Arc::new(Self {
            wanted: Mutex::new(wanted),
            queue: Mutex::new(VecDeque::new()),
            closed: AtomicBool::new(false),
        })
    }

    pub fn set_wanted(&self, w: Wanted) {
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = w;
    }

    fn wanted(&self) -> Wanted {
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, samples: &[f32]) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.extend(samples.iter().copied());
        let over = q.len().saturating_sub(QUEUE_MAX);
        q.drain(..over);
    }

    /// The next 10 ms (silence when not enough has arrived).
    pub fn pop(&self, out: &mut [f32]) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= out.len() {
            for o in out.iter_mut() {
                *o = q.pop_front().unwrap_or(0.0);
            }
        } else {
            out.fill(0.0);
        }
    }
}

pub struct Hub {
    shared: Arc<Shared>,
    feeds: Mutex<HashMap<String, Arc<Feed>>>,
}

impl Hub {
    /// Start the hub for the engine's rings. `None` when the rings were taken already.
    pub fn start(shared: Arc<Shared>) -> Option<Arc<Self>> {
        let mut rings = shared.take_monitor_rings()?;
        rings.extend(shared.take_output_monitor_rings()?);
        let hub = Arc::new(Self {
            shared,
            feeds: Mutex::new(HashMap::new()),
        });
        let weak = Arc::downgrade(&hub);
        std::thread::Builder::new()
            .name("monitor".into())
            .spawn(move || {
                let mut rings = rings;
                let mut pend: Vec<Vec<f32>> = vec![Vec::new(); SOURCES];
                while let Some(hub) = weak.upgrade() {
                    hub.tick(&mut rings, &mut pend);
                    drop(hub);
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
            .ok()?;
        Some(hub)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Feed>>> {
        self.feeds.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register(&self, id: &str, feed: Arc<Feed>) {
        self.lock().insert(id.to_string(), feed);
    }

    pub fn set_wanted(&self, id: &str, w: Wanted) -> bool {
        match self.lock().get(id) {
            Some(f) if !f.closed.load(Ordering::Relaxed) => {
                f.set_wanted(w);
                true
            }
            _ => false,
        }
    }

    /// Browsers that listen now, and per group how many listen to it.
    pub fn listeners(&self) -> (usize, Vec<u32>) {
        let (n, per, _) = self.listeners_all();
        (n, per)
    }

    /// Browsers that listen now, and per group and per output slot how many listen to it.
    pub fn listeners_all(&self) -> (usize, Vec<u32>, Vec<u32>) {
        let mut per = vec![0u32; MAX_GROUPS];
        let mut outs = vec![0u32; MAX_OUTPUTS];
        let mut n = 0;
        for f in self
            .lock()
            .values()
            .filter(|f| !f.closed.load(Ordering::Relaxed))
        {
            n += 1;
            let w = f.wanted();
            for (g, c) in per.iter_mut().enumerate() {
                if w.wants(g) {
                    *c += 1;
                }
            }
            for (o, c) in outs.iter_mut().enumerate() {
                if w.wants(MAX_GROUPS + o) {
                    *c += 1;
                }
            }
        }
        (n, per, outs)
    }

    fn tick(&self, rings: &mut [rtrb::Consumer<f32>], pend: &mut [Vec<f32>]) {
        let feeds: Vec<(Arc<Feed>, Wanted)> = {
            let mut m = self.lock();
            m.retain(|_, f| !f.closed.load(Ordering::Relaxed));
            m.values().map(|f| (f.clone(), f.wanted())).collect()
        };
        let mut union = [false; SOURCES];
        for (_, w) in &feeds {
            for (g, u) in union.iter_mut().enumerate() {
                *u |= w.wants(g);
            }
        }
        for g in 0..SOURCES {
            let flag = if g < MAX_GROUPS {
                &self.shared.mon_on[g]
            } else {
                &self.shared.mon_out_on[g - MAX_GROUPS]
            };
            if flag.load(Ordering::Relaxed) != union[g] {
                flag.store(union[g], Ordering::Relaxed);
            }
            let n = rings[g].slots();
            if n > 0 {
                if let Ok(chunk) = rings[g].read_chunk(n) {
                    let (a, b) = chunk.as_slices();
                    if union[g] {
                        pend[g].extend_from_slice(a);
                        pend[g].extend_from_slice(b);
                    }
                    chunk.commit_all();
                }
            }
            if !union[g] {
                pend[g].clear();
            } else if pend[g].len() > QUEUE_MAX {
                let over = (pend[g].len() - QUEUE_MAX) & !1;
                pend[g].drain(..over);
            }
        }
        let Some(len) = (0..SOURCES)
            .filter(|g| union[*g])
            .map(|g| pend[g].len())
            .min()
        else {
            return;
        };
        let len = len & !1;
        if len == 0 {
            return;
        }
        let mut mix = vec![0.0f32; len];
        for (feed, w) in &feeds {
            mix.fill(0.0);
            for g in (0..SOURCES).filter(|g| w.wants(*g)) {
                for (m, s) in mix.iter_mut().zip(&pend[g][..len]) {
                    *m += s;
                }
            }
            for m in mix.iter_mut() {
                *m = soft_limit(*m);
            }
            feed.push(&mix);
        }
        for g in (0..SOURCES).filter(|g| union[*g]) {
            pend[g].drain(..len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, EngineConfig};

    #[test]
    fn the_sum_is_limited_softly() {
        assert_eq!(soft_limit(0.5), 0.5);
        assert_eq!(soft_limit(-0.9), -0.9);
        assert!(soft_limit(1.5) < 1.0 && soft_limit(1.5) > 0.95);
        assert!(soft_limit(-8.0) > -1.0001 && soft_limit(-8.0) < -0.99);
        assert!(soft_limit(1.2) > soft_limit(1.0), "still rising");
    }

    #[test]
    fn the_hub_switches_the_engine_on_for_wanted_groups_and_feeds_the_queue() {
        let engine = Engine::start(EngineConfig::default()).unwrap();
        let shared = engine.shared().clone();
        let hub = Hub::start(shared.clone()).unwrap();
        assert!(Hub::start(shared.clone()).is_none(), "rings are taken once");
        let mut w = Wanted::none();
        w.groups[2] = true;
        let feed = Feed::new(w);
        hub.register("s", feed.clone());
        assert_eq!(hub.listeners().0, 1);
        assert_eq!(hub.listeners().1[2], 1);
        assert_eq!(hub.listeners().1[3], 0);
        let t = std::time::Instant::now();
        while feed.queue.lock().unwrap().len() < 960 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(shared.mon_on[2].load(Ordering::Relaxed));
        assert!(!shared.mon_on[3].load(Ordering::Relaxed));
        assert!(
            feed.queue.lock().unwrap().len() >= 960,
            "the engine writes blocks for it"
        );
        // an output is a source of its own
        let mut w = Wanted::none();
        w.outputs[5] = true;
        feed.set_wanted(w);
        let (_, per, outs) = hub.listeners_all();
        assert_eq!((per[2], outs[5], outs[4]), (0, 1, 0));
        let t = std::time::Instant::now();
        while !shared.mon_out_on[5].load(Ordering::Relaxed) && t.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(shared.mon_out_on[5].load(Ordering::Relaxed));
        assert!(!shared.mon_on[2].load(Ordering::Relaxed));
        feed.closed.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(hub.listeners().0, 0);
        assert!(!shared.mon_out_on[5].load(Ordering::Relaxed));
        assert!(!shared.mon_on[2].load(Ordering::Relaxed));
        engine.shutdown();
    }
}
