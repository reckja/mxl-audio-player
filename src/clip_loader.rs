//! Background decoding for players with «Save memory»: the clips of the cues that come next are
//! decoded by a thread of their own, never by the audio thread and never while the session lock
//! is held.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use crate::session::ClipCache;

#[derive(Default)]
struct State {
    /// Asked for and not done yet.
    in_flight: HashSet<String>,
    /// Files that could not be decoded, with the reason.
    failed: HashMap<String, String>,
}

pub struct ClipLoader {
    tx: Sender<String>,
    state: Arc<Mutex<State>>,
}

impl ClipLoader {
    pub fn new(clips: Arc<ClipCache>) -> Self {
        let (tx, rx) = channel::<String>();
        let state = Arc::new(Mutex::new(State::default()));
        let st = state.clone();
        let spawned = std::thread::Builder::new()
            .name("clip-loader".into())
            .spawn(move || {
                // ends when the session (the sender) is gone
                while let Ok(name) = rx.recv() {
                    let r = if clips.get(&name).is_some() {
                        Ok(())
                    } else {
                        clips.load_checked(&name).map(|_| ())
                    };
                    let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
                    s.in_flight.remove(&name);
                    match r {
                        Ok(()) => {
                            s.failed.remove(&name);
                        }
                        Err(e) => {
                            tracing::warn!("loading ahead: {e}");
                            s.failed.insert(name, e.to_string());
                        }
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::error!("cannot start the clip loader: {e}");
        }
        Self { tx, state }
    }

    /// Ask for `name` to be decoded (once; a file that is on its way is not asked for again).
    pub fn request(&self, name: &str) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.failed.remove(name);
        if s.in_flight.insert(name.to_string()) && self.tx.send(name.to_string()).is_err() {
            s.in_flight.remove(name);
        }
    }

    /// The file is asked for and not done yet.
    pub fn busy(&self, name: &str) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight
            .contains(name)
    }

    /// Why the last attempt to decode the file failed.
    pub fn failure(&self, name: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .failed
            .get(name)
            .cloned()
    }
}
