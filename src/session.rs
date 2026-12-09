//! The control side of the player: players with cue lists, the mode, the outputs
//! and the transport. The REST and WebSocket API (`api.rs`) is a thin layer over
//! this. Everything that plays goes to the engine as a command; the engine
//! reports positions back through `Shared`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::engine::{Command, Engine};
use crate::model::{Clip, Cue, LayerSpec};
use crate::outputs::{valid_key, ApplyReport, OutputDef};

/// Fade of a Panic: short, but without a click.
pub const PANIC_FADE_SAMPLES: u32 = 4_800;
/// Fade of a normal Stop.
pub const STOP_FADE_SAMPLES: u32 = 480;
/// A command needs one block until the engine reports it; until then the
/// intended state counts.
const SETTLE: Duration = Duration::from_millis(250);
pub const MAX_PLAYERS: usize = 64;
pub const MAX_CUES: usize = 1000;

/// A control error with the HTTP status it maps to.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotFound(String),
    /// Wrong state, for example editing in show mode.
    Conflict(String),
    Invalid(String),
    Engine(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::NotFound(m) | Self::Conflict(m) | Self::Invalid(m) | Self::Engine(m)) = self;
        f.write_str(m)
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Edit,
    Show,
}

/// The outputs of the platform side. The real one publishes MXL flows and NMOS
/// senders; the tests use a fake.
pub trait OutputBackend: Send {
    fn defs(&self) -> Vec<OutputDef>;
    fn slot(&self, key: &str) -> Option<usize>;
    fn apply(&mut self, engine: &mut Engine, wanted: &[OutputDef]) -> Result<ApplyReport, String>;
    fn release_all(&mut self, engine: &mut Engine);
}

/// Decoded clips by library file name. Loading happens before the session lock
/// is taken, so a Panic never waits for a disk.
pub struct ClipCache {
    dir: PathBuf,
    clips: Mutex<HashMap<String, Arc<Clip>>>,
}

impl ClipCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            clips: Mutex::new(HashMap::new()),
        }
    }

    /// A file name inside the library: relative, no `..`.
    pub fn check_name(name: &str) -> Result<(), Error> {
        let path = Path::new(name);
        let ok = !name.is_empty()
            && path.is_relative()
            && path.components().all(|c| matches!(c, Component::Normal(_)));
        if ok {
            Ok(())
        } else {
            Err(Error::Invalid(format!("file name {name:?} is not allowed")))
        }
    }

    /// Decode `name` unless it is cached.
    pub fn load(&self, name: &str) -> Result<Arc<Clip>, Error> {
        Self::check_name(name)?;
        if let Some(c) = self.get(name) {
            return Ok(c);
        }
        let clip = Clip::from_wav(&self.dir.join(name))
            .map_err(|e| Error::Invalid(format!("{name}: {e}")))?;
        let clip = Arc::new(clip);
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string(), clip.clone());
        Ok(clip)
    }

    /// The library directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn get(&self, name: &str) -> Option<Arc<Clip>> {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }

    /// Forget one clip (the file changes or goes).
    pub fn forget(&self, name: &str) {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
    }

    /// Forget clips nobody uses (`keep` lists the names in use).
    pub fn retain(&self, keep: &[String]) {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| keep.contains(k));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerDef {
    /// File in the library.
    pub file: String,
    /// Key of the output.
    pub output: String,
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub mute: bool,
    /// Played range in frames (non-destructive); the whole file by default.
    #[serde(default)]
    pub in_frame: Option<usize>,
    #[serde(default)]
    pub out_frame: Option<usize>,
}

fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueDef {
    pub name: String,
    pub layers: Vec<LayerDef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Stopped,
    Playing,
    Paused,
}

struct Active {
    voice: u64,
    cue: usize,
    intent: Transport,
    since: Instant,
    /// Length in frames, for the display.
    length: u64,
}

struct Player {
    name: String,
    cues: Vec<CueDef>,
    standby: usize,
    active: Vec<Active>,
}

#[derive(Debug, Serialize)]
pub struct ActiveState {
    pub voice: u64,
    pub cue: usize,
    pub state: Transport,
    pub position: u64,
    pub length: u64,
}

#[derive(Debug, Serialize)]
pub struct PlayerState {
    pub id: String,
    pub name: String,
    pub cues: Vec<CueDef>,
    pub standby: usize,
    pub state: Transport,
    pub active: Vec<ActiveState>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub mode: Mode,
    pub outputs: Vec<OutputDef>,
    pub players: Vec<PlayerState>,
}

/// The show as it is stored and exported: outputs, players with their cue lists,
/// and the mode. Layout, MIDI and the like join it in later steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowFile {
    pub version: u32,
    pub mode: Mode,
    pub outputs: Vec<OutputDef>,
    pub players: Vec<ShowPlayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowPlayer {
    pub id: String,
    pub name: String,
    pub cues: Vec<CueDef>,
    #[serde(default)]
    pub standby: usize,
}

pub const SHOW_VERSION: u32 = 1;

impl ShowFile {
    /// Library files the show needs.
    pub fn files(&self) -> Vec<String> {
        let mut f: Vec<String> = self
            .players
            .iter()
            .flat_map(|p| p.cues.iter())
            .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
            .collect();
        f.sort();
        f.dedup();
        f
    }
}

pub fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub struct Session {
    engine: Engine,
    backend: Box<dyn OutputBackend>,
    clips: Arc<ClipCache>,
    mode: Mode,
    players: BTreeMap<String, Player>,
    next_voice: u64,
}

impl Session {
    pub fn new(engine: Engine, backend: Box<dyn OutputBackend>, clips: Arc<ClipCache>) -> Self {
        Self {
            engine,
            backend,
            clips,
            mode: Mode::Edit,
            players: BTreeMap::new(),
            next_voice: 1,
        }
    }

    pub fn shared(&self) -> Arc<crate::engine::Shared> {
        self.engine.shared().clone()
    }

    /// Anything running, fade tails included.
    fn is_playing(&self) -> bool {
        self.players.values().any(|p| !p.active.is_empty())
            || self
                .engine
                .shared()
                .voices
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn clips(&self) -> &Arc<ClipCache> {
        &self.clips
    }

    fn need_edit(&self) -> Result<(), Error> {
        match self.mode {
            Mode::Edit => Ok(()),
            Mode::Show => Err(Error::Conflict("not allowed in show mode".into())),
        }
    }

    fn send(&mut self, command: Command) -> Result<(), Error> {
        self.engine.send(command).map_err(Error::Engine)
    }

    fn player(&self, id: &str) -> Result<&Player, Error> {
        self.players
            .get(id)
            .ok_or_else(|| Error::NotFound(format!("player {id}")))
    }

    fn player_mut(&mut self, id: &str) -> Result<&mut Player, Error> {
        self.players
            .get_mut(id)
            .ok_or_else(|| Error::NotFound(format!("player {id}")))
    }

    // ---- mode and outputs -------------------------------------------------

    /// Switch the mode. Leaving show mode for edit mode stops nothing: what plays
    /// keeps playing.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn outputs(&self) -> Vec<OutputDef> {
        self.backend.defs()
    }

    /// Files of all cues, for the clip cache.
    pub fn files_in_use(&self) -> Vec<String> {
        self.players
            .values()
            .flat_map(|p| p.cues.iter())
            .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
            .collect()
    }

    /// Apply: make the published outputs equal `wanted`. An output a layer still
    /// uses cannot go.
    pub fn apply_outputs(&mut self, wanted: &[OutputDef]) -> Result<ApplyReport, Error> {
        self.need_edit()?;
        for p in self.players.values() {
            for cue in &p.cues {
                for l in &cue.layers {
                    if !wanted.iter().any(|d| d.key == l.output) {
                        return Err(Error::Conflict(format!(
                            "output {} is used by a layer of cue {:?}",
                            l.output, cue.name
                        )));
                    }
                }
            }
        }
        // Nothing may play, not even a fade tail: a new output can reuse the slot of
        // a removed one. This also means a Panic never waits behind an Apply.
        if self.is_playing() {
            return Err(Error::Conflict("stop all players before Apply".into()));
        }
        self.backend
            .apply(&mut self.engine, wanted)
            .map_err(Error::Invalid)
    }

    // ---- players and cues -------------------------------------------------

    pub fn create_player(&mut self, id: &str, name: &str) -> Result<(), Error> {
        self.need_edit()?;
        if !valid_id(id) {
            return Err(Error::Invalid(
                "player id: a-z 0-9 -, 1 to 32 characters".into(),
            ));
        }
        if self.players.contains_key(id) {
            return Err(Error::Conflict(format!("player {id} exists")));
        }
        if self.players.len() >= MAX_PLAYERS {
            return Err(Error::Conflict(format!("more than {MAX_PLAYERS} players")));
        }
        self.players.insert(
            id.to_string(),
            Player {
                name: name.to_string(),
                cues: Vec::new(),
                standby: 0,
                active: Vec::new(),
            },
        );
        Ok(())
    }

    pub fn rename_player(&mut self, id: &str, name: &str) -> Result<(), Error> {
        self.need_edit()?;
        self.player_mut(id)?.name = name.to_string();
        Ok(())
    }

    pub fn delete_player(&mut self, id: &str) -> Result<(), Error> {
        self.need_edit()?;
        let voices: Vec<u64> = self.player(id)?.active.iter().map(|a| a.voice).collect();
        for voice in voices {
            self.send(Command::Stop { id: voice })?;
        }
        self.players.remove(id);
        Ok(())
    }

    /// Check a cue list against the loaded clips and the given outputs.
    fn validate_cues(&self, cues: &[CueDef], outputs: &[OutputDef]) -> Result<(), Error> {
        for cue in cues {
            if cue.layers.is_empty() {
                return Err(Error::Invalid(format!("cue {:?} has no layer", cue.name)));
            }
            for l in &cue.layers {
                ClipCache::check_name(&l.file)?;
                if !l.gain.is_finite() || !(0.0..=16.0).contains(&l.gain) {
                    return Err(Error::Invalid("gain must be 0 to 16 (linear)".into()));
                }
                let clip = self
                    .clips
                    .get(&l.file)
                    .ok_or_else(|| Error::Invalid(format!("{} is not loaded", l.file)))?;
                let out = outputs
                    .iter()
                    .find(|d| d.key == l.output)
                    .ok_or_else(|| Error::Invalid(format!("output {} does not exist", l.output)))?;
                if !valid_key(&l.output) {
                    return Err(Error::Invalid(format!("output key {}", l.output)));
                }
                if clip.channels > out.channels {
                    return Err(Error::Invalid(format!(
                        "{} has {} channels, output {} only {}",
                        l.file, clip.channels, out.key, out.channels
                    )));
                }
                let (a, b) = (l.in_frame.unwrap_or(0), l.out_frame.unwrap_or(clip.frames));
                if a >= b || b > clip.frames {
                    return Err(Error::Invalid(format!(
                        "range {a}..{b} does not fit {} ({} frames)",
                        l.file, clip.frames
                    )));
                }
            }
        }
        Ok(())
    }

    /// Replace the cue list. All files must be in the clip cache (the API loads
    /// them first) and all outputs must exist.
    pub fn set_cues(&mut self, id: &str, cues: Vec<CueDef>) -> Result<(), Error> {
        self.need_edit()?;
        if cues.len() > MAX_CUES {
            return Err(Error::Invalid(format!("more than {MAX_CUES} cues")));
        }
        if !self.player(id)?.active.is_empty() {
            return Err(Error::Conflict(
                "stop the player before changing its cues".into(),
            ));
        }
        self.validate_cues(&cues, &self.backend.defs())?;
        let p = self.player_mut(id)?;
        p.cues = cues;
        p.standby = p.standby.min(p.cues.len().saturating_sub(1));
        let keep = self.files_in_use();
        self.clips.retain(&keep);
        Ok(())
    }

    // ---- show ----------------------------------------------------------------

    pub fn export_show(&self) -> ShowFile {
        ShowFile {
            version: SHOW_VERSION,
            mode: self.mode,
            outputs: self.backend.defs(),
            players: self
                .players
                .iter()
                .map(|(id, p)| ShowPlayer {
                    id: id.clone(),
                    name: p.name.clone(),
                    cues: p.cues.clone(),
                    standby: p.standby,
                })
                .collect(),
        }
    }

    fn check_show_shape(show: &ShowFile) -> Result<(), Error> {
        if show.version != SHOW_VERSION {
            return Err(Error::Invalid(format!(
                "show version {} is not supported (need {SHOW_VERSION})",
                show.version
            )));
        }
        if show.players.len() > MAX_PLAYERS {
            return Err(Error::Invalid(format!("more than {MAX_PLAYERS} players")));
        }
        let mut ids = std::collections::BTreeSet::new();
        for p in &show.players {
            if !valid_id(&p.id) || !ids.insert(p.id.as_str()) {
                return Err(Error::Invalid(format!(
                    "player id {:?} is invalid or twice",
                    p.id
                )));
            }
            if p.cues.len() > MAX_CUES {
                return Err(Error::Invalid(format!("more than {MAX_CUES} cues")));
            }
        }
        Ok(())
    }

    /// Load a show (edit mode, nothing playing). Everything is checked before
    /// anything changes; the files must be in the clip cache. If Apply of the
    /// outputs fails the old players stay.
    pub fn load_show(&mut self, show: ShowFile) -> Result<ApplyReport, Error> {
        self.need_edit()?;
        Self::check_show_shape(&show)?;
        for p in &show.players {
            self.validate_cues(&p.cues, &show.outputs)?;
        }
        if self.is_playing() {
            return Err(Error::Conflict(
                "stop all players before loading a show".into(),
            ));
        }
        let old = std::mem::take(&mut self.players);
        match self.apply_outputs(&show.outputs) {
            Ok(report) => {
                self.install_players(&show);
                self.mode = show.mode;
                Ok(report)
            }
            Err(e) => {
                self.players = old;
                Err(e)
            }
        }
    }

    /// Restore at start-up: no checks that a file may be missing (a library that is
    /// not mounted yet must not lose the show). Playing such a cue fails with a clear
    /// message.
    pub fn restore_players(&mut self, show: &ShowFile) {
        self.install_players(show);
        self.mode = show.mode;
    }

    fn install_players(&mut self, show: &ShowFile) {
        self.players = show
            .players
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    Player {
                        name: p.name.clone(),
                        cues: p.cues.clone(),
                        standby: p.standby.min(p.cues.len().saturating_sub(1)),
                        active: Vec::new(),
                    },
                )
            })
            .collect();
    }

    // ---- transport --------------------------------------------------------

    fn build_cue(&self, def: &CueDef) -> Result<(Cue, u64), Error> {
        let mut layers = Vec::new();
        for l in &def.layers {
            let clip = self
                .clips
                .get(&l.file)
                .ok_or_else(|| Error::Invalid(format!("{} is not loaded", l.file)))?;
            let slot = self
                .backend
                .slot(&l.output)
                .ok_or_else(|| Error::Invalid(format!("output {} does not exist", l.output)))?;
            let mut spec = LayerSpec::new(clip, slot);
            spec.gain = l.gain;
            spec.mute = l.mute;
            spec.in_frame = l.in_frame.unwrap_or(0);
            spec.out_frame = l.out_frame.unwrap_or(spec.out_frame);
            layers.push(spec);
        }
        let cue = Cue { layers };
        let len = cue.len() as u64;
        Ok((cue, len))
    }

    /// Start cue `index` (the standby cue when `None`). `advance` moves the
    /// standby cue to the next one (Go).
    pub fn start(&mut self, id: &str, index: Option<usize>, advance: bool) -> Result<u64, Error> {
        let p = self.player(id)?;
        let index = index.unwrap_or(p.standby);
        let def = p
            .cues
            .get(index)
            .ok_or_else(|| Error::NotFound(format!("cue {index}")))?
            .clone();
        let (cue, length) = self.build_cue(&def)?;
        let running = self
            .engine
            .shared()
            .voices
            .load(std::sync::atomic::Ordering::Relaxed) as usize;
        let known: usize = self.players.values().map(|p| p.active.len()).sum();
        if running.max(known) >= crate::engine::MAX_VOICES {
            return Err(Error::Conflict(format!(
                "{} cues are already running, the limit is reached",
                crate::engine::MAX_VOICES
            )));
        }
        let voice = self.next_voice;
        self.next_voice += 1;
        self.send(Command::Play {
            id: voice,
            cue: Box::new(cue),
            start_pos: 0,
        })?;
        let p = self.player_mut(id)?;
        p.active.push(Active {
            voice,
            cue: index,
            intent: Transport::Playing,
            since: Instant::now(),
            length,
        });
        p.standby = if advance {
            (index + 1).min(p.cues.len().saturating_sub(1))
        } else {
            index
        };
        Ok(voice)
    }

    pub fn select(&mut self, id: &str, index: usize) -> Result<(), Error> {
        let p = self.player_mut(id)?;
        if index >= p.cues.len() {
            return Err(Error::NotFound(format!("cue {index}")));
        }
        p.standby = index;
        Ok(())
    }

    /// Move the standby cue by `delta` (clamped to the list).
    pub fn step(&mut self, id: &str, delta: i64) -> Result<(), Error> {
        let p = self.player_mut(id)?;
        let last = p.cues.len().saturating_sub(1) as i64;
        p.standby = (p.standby as i64 + delta).clamp(0, last) as usize;
        Ok(())
    }

    pub fn pause(&mut self, id: &str) -> Result<(), Error> {
        let voices = self.voices_where(id, Transport::Playing)?;
        for v in &voices {
            self.send(Command::Pause { id: *v })?;
        }
        self.set_intent(id, &voices, Transport::Paused)
    }

    pub fn resume(&mut self, id: &str) -> Result<(), Error> {
        let voices = self.voices_where(id, Transport::Paused)?;
        for v in &voices {
            self.send(Command::Resume { id: *v })?;
        }
        self.set_intent(id, &voices, Transport::Playing)
    }

    pub fn stop(&mut self, id: &str) -> Result<(), Error> {
        let voices: Vec<u64> = self.player(id)?.active.iter().map(|a| a.voice).collect();
        for v in &voices {
            self.send(Command::FadeOut {
                id: *v,
                samples: STOP_FADE_SAMPLES,
            })?;
        }
        self.player_mut(id)?.active.clear();
        Ok(())
    }

    /// Move every running cue of the player to `position` frames.
    pub fn seek(&mut self, id: &str, position: u64) -> Result<(), Error> {
        let active: Vec<(u64, u64)> = self
            .player(id)?
            .active
            .iter()
            .map(|a| (a.voice, a.length))
            .collect();
        for (voice, length) in active {
            self.send(Command::Seek {
                id: voice,
                pos: position.min(length),
            })?;
        }
        Ok(())
    }

    /// Panic: every player stops with a short fade. The cue lists and the standby
    /// cues stay as they are.
    pub fn panic(&mut self) -> Result<(), Error> {
        self.send(Command::FadeAll {
            samples: PANIC_FADE_SAMPLES,
        })?;
        for p in self.players.values_mut() {
            p.active.clear();
        }
        Ok(())
    }

    /// Change a layer while it plays or not (level and mute are allowed in both
    /// modes).
    pub fn set_layer(
        &mut self,
        id: &str,
        cue: usize,
        layer: usize,
        gain: f32,
        mute: bool,
    ) -> Result<(), Error> {
        if !gain.is_finite() || !(0.0..=16.0).contains(&gain) {
            return Err(Error::Invalid("gain must be 0 to 16 (linear)".into()));
        }
        let p = self.player_mut(id)?;
        let l = p
            .cues
            .get_mut(cue)
            .and_then(|c| c.layers.get_mut(layer))
            .ok_or_else(|| Error::NotFound(format!("cue {cue} layer {layer}")))?;
        l.gain = gain;
        l.mute = mute;
        let voices: Vec<u64> = p
            .active
            .iter()
            .filter(|a| a.cue == cue)
            .map(|a| a.voice)
            .collect();
        for v in voices {
            self.send(Command::SetLayer {
                id: v,
                layer,
                gain,
                mute,
            })?;
        }
        Ok(())
    }

    fn voices_where(&self, id: &str, state: Transport) -> Result<Vec<u64>, Error> {
        Ok(self
            .player(id)?
            .active
            .iter()
            .filter(|a| a.intent == state)
            .map(|a| a.voice)
            .collect())
    }

    fn set_intent(&mut self, id: &str, voices: &[u64], state: Transport) -> Result<(), Error> {
        for a in &mut self.player_mut(id)?.active {
            if voices.contains(&a.voice) {
                a.intent = state;
                a.since = Instant::now();
            }
        }
        Ok(())
    }

    // ---- observation --------------------------------------------------------

    /// Forget cues the engine finished. Returns `true` when something changed.
    /// Call it regularly (the API does, ten times a second).
    pub fn poll(&mut self) -> bool {
        let shared = self.engine.shared().clone();
        let mut changed = false;
        for p in self.players.values_mut() {
            let before = p.active.len();
            p.active
                .retain(|a| shared.voice(a.voice).is_some() || a.since.elapsed() < SETTLE);
            changed |= p.active.len() != before;
        }
        self.engine.drain_garbage();
        changed
    }

    pub fn snapshot(&self) -> Snapshot {
        let shared = self.engine.shared();
        let players = self
            .players
            .iter()
            .map(|(id, p)| {
                let active: Vec<ActiveState> = p
                    .active
                    .iter()
                    .map(|a| {
                        let info = shared.voice(a.voice);
                        ActiveState {
                            voice: a.voice,
                            cue: a.cue,
                            // Right after a command the intended state counts; the
                            // engine needs a block to follow.
                            state: match info {
                                _ if a.since.elapsed() < SETTLE => a.intent,
                                Some(i) if i.paused => Transport::Paused,
                                Some(_) => Transport::Playing,
                                None => a.intent,
                            },
                            position: info.map_or(0, |i| i.pos),
                            length: a.length,
                        }
                    })
                    .collect();
                let state = if active.iter().any(|a| a.state == Transport::Playing) {
                    Transport::Playing
                } else if active.iter().any(|a| a.state == Transport::Paused) {
                    Transport::Paused
                } else {
                    Transport::Stopped
                };
                PlayerState {
                    id: id.clone(),
                    name: p.name.clone(),
                    cues: p.cues.clone(),
                    standby: p.standby,
                    state,
                    active,
                }
            })
            .collect();
        Snapshot {
            mode: self.mode,
            outputs: self.backend.defs(),
            players,
        }
    }

    /// Peak per output and channel since the last call, in dBFS (`-inf` is
    /// reported as -120). Only one caller (the ticker) may use this.
    pub fn meters(&self) -> BTreeMap<String, Vec<f32>> {
        let shared = self.engine.shared();
        self.backend
            .defs()
            .into_iter()
            .filter_map(|d| {
                let slot = self.backend.slot(&d.key)?;
                let peaks = (0..d.channels)
                    .map(|c| {
                        let p = shared.take_peak(slot, c);
                        if p > 1e-6 {
                            (20.0 * p.log10()).max(-120.0)
                        } else {
                            -120.0
                        }
                    })
                    .collect();
                Some((d.key, peaks))
            })
            .collect()
    }

    /// Stop everything and release the outputs (shutdown).
    pub fn shutdown(&mut self) {
        let _ = self.engine.send(Command::StopAll);
        self.backend.release_all(&mut self.engine);
        for p in self.players.values_mut() {
            p.active.clear();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::{EngineConfig, Output, Sink};
    use std::sync::atomic::Ordering;

    /// Collects what an output wrote.
    #[derive(Clone, Default)]
    pub struct Recorder(pub Arc<Mutex<Vec<f32>>>);

    impl Sink for Recorder {
        fn write(&mut self, _start: u64, count: usize, planar: &[f32]) -> Result<(), String> {
            // Channel 0 only, that is enough to see level and silence.
            self.0.lock().unwrap().extend_from_slice(&planar[..count]);
            Ok(())
        }
    }

    pub struct Fake {
        outs: Vec<(OutputDef, usize)>,
        pub rec: Recorder,
    }

    impl Fake {
        pub fn new() -> Self {
            Self {
                outs: Vec::new(),
                rec: Recorder::default(),
            }
        }
    }

    impl OutputBackend for Fake {
        fn defs(&self) -> Vec<OutputDef> {
            self.outs.iter().map(|(d, _)| d.clone()).collect()
        }
        fn slot(&self, key: &str) -> Option<usize> {
            self.outs
                .iter()
                .find(|(d, _)| d.key == key)
                .map(|(_, s)| *s)
        }
        fn apply(
            &mut self,
            engine: &mut Engine,
            wanted: &[OutputDef],
        ) -> Result<ApplyReport, String> {
            let mut report = ApplyReport::default();
            self.outs.retain(|(d, slot)| {
                let keep = wanted.iter().any(|w| w.key == d.key);
                if !keep {
                    let _ = engine.send(Command::SetOutput {
                        slot: *slot,
                        output: None,
                    });
                    report.removed.push(d.key.clone());
                }
                keep
            });
            for w in wanted {
                if self.outs.iter().any(|(d, _)| d.key == w.key) {
                    continue;
                }
                let slot = (0..128)
                    .find(|s| !self.outs.iter().any(|(_, o)| o == s))
                    .unwrap();
                let out = Output::new(Box::new(self.rec.clone()), w.channels, 240)?;
                engine.send(Command::SetOutput {
                    slot,
                    output: Some(Box::new(out)),
                })?;
                self.outs.push((w.clone(), slot));
                report.added.push(w.key.clone());
            }
            Ok(report)
        }
        fn release_all(&mut self, _engine: &mut Engine) {
            self.outs.clear();
        }
    }

    pub fn wav(dir: &Path, name: &str, channels: u16, frames: usize, value: f32) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for _ in 0..frames * usize::from(channels) {
            w.write_sample(value).unwrap();
        }
        w.finalize().unwrap();
    }

    pub fn out(key: &str, channels: usize) -> OutputDef {
        OutputDef {
            key: key.into(),
            label: key.into(),
            channels,
        }
    }

    pub fn session() -> (Session, tempfile::TempDir, Recorder) {
        let dir = tempfile::tempdir().unwrap();
        wav(dir.path(), "long.wav", 2, 48_000 * 5, 0.5);
        wav(dir.path(), "short.wav", 1, 480, 0.5);
        let engine = Engine::start(EngineConfig::default()).unwrap();
        let fake = Fake::new();
        let rec = fake.rec.clone();
        let clips = Arc::new(ClipCache::new(dir.path().to_path_buf()));
        let mut s = Session::new(engine, Box::new(fake), clips);
        s.apply_outputs(&[out("main", 2), out("aux", 1)]).unwrap();
        (s, dir, rec)
    }

    pub fn cue(name: &str, file: &str, output: &str) -> CueDef {
        CueDef {
            name: name.into(),
            layers: vec![LayerDef {
                file: file.into(),
                output: output.into(),
                gain: 1.0,
                mute: false,
                in_frame: None,
                out_frame: None,
            }],
        }
    }

    fn load(s: &Session, names: &[&str]) {
        for n in names {
            s.clips().load(n).unwrap();
        }
    }

    fn wait(mut f: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout");
    }

    #[test]
    fn go_plays_the_standby_cue_and_advances() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav", "short.wav"]);
        s.create_player("p1", "Player 1").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "short.wav", "aux")],
        )
        .unwrap();
        s.start("p1", None, true).unwrap();
        let snap = s.snapshot();
        assert_eq!(snap.players[0].standby, 1);
        assert_eq!(snap.players[0].state, Transport::Playing);
        wait(|| s.snapshot().players[0].active[0].position > 0);
        s.stop("p1").unwrap();
        assert_eq!(s.snapshot().players[0].state, Transport::Stopped);
    }

    #[test]
    fn a_cue_that_ends_leaves_the_active_list() {
        let (mut s, _d, _r) = session();
        load(&s, &["short.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "short.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| {
            s.poll();
            s.snapshot().players[0].active.is_empty()
        });
    }

    #[test]
    fn pause_resume_and_seek() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| s.snapshot().players[0].active[0].position > 0);
        s.pause("p1").unwrap();
        wait(|| s.snapshot().players[0].state == Transport::Paused);
        s.seek("p1", 100_000).unwrap();
        wait(|| s.snapshot().players[0].active[0].position == 100_000);
        s.resume("p1").unwrap();
        wait(|| s.snapshot().players[0].active[0].position > 100_000);
        assert_eq!(s.snapshot().players[0].state, Transport::Playing);
    }

    #[test]
    fn panic_fades_out_and_keeps_the_cue_list() {
        let (mut s, _d, rec) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.create_player("p2", "Q").unwrap();
        for p in ["p1", "p2"] {
            s.set_cues(
                p,
                vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")],
            )
            .unwrap();
            s.start(p, None, true).unwrap();
        }
        wait(|| rec.0.lock().unwrap().iter().any(|v| *v > 0.0));
        s.panic().unwrap();
        let snap = s.snapshot();
        assert!(snap.players.iter().all(|p| p.state == Transport::Stopped));
        assert!(snap
            .players
            .iter()
            .all(|p| p.standby == 1 && p.cues.len() == 2));
        // The fade lasts 100 ms; then the output is silent.
        std::thread::sleep(Duration::from_millis(400));
        let n = rec.0.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(100));
        let tail: Vec<f32> = rec.0.lock().unwrap()[n..].to_vec();
        assert!(!tail.is_empty() && tail.iter().all(|v| *v == 0.0));
        assert_eq!(s.engine.shared().voices.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn show_mode_locks_editing_but_not_playing() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.set_mode(Mode::Show);
        assert!(matches!(
            s.create_player("p2", "x"),
            Err(Error::Conflict(_))
        ));
        assert!(matches!(s.apply_outputs(&[]), Err(Error::Conflict(_))));
        assert!(matches!(s.set_cues("p1", vec![]), Err(Error::Conflict(_))));
        s.start("p1", None, false).unwrap();
        s.set_layer("p1", 0, 0, 0.5, false).unwrap();
        s.panic().unwrap();
    }

    #[test]
    fn cues_are_validated() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        // 2-channel file to a 1-channel output
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "long.wav", "aux")]),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "long.wav", "nope")]),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "../etc/passwd", "main")]),
            Err(Error::Invalid(_))
        ));
        let mut bad = cue("a", "long.wav", "main");
        bad.layers[0].out_frame = Some(999_999_999);
        assert!(matches!(
            s.set_cues("p1", vec![bad]),
            Err(Error::Invalid(_))
        ));
        // not loaded
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "short.wav", "main")]),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.start("p1", None, false),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn apply_refuses_to_drop_an_output_in_use() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        assert!(matches!(
            s.apply_outputs(&[out("aux", 1)]),
            Err(Error::Conflict(_))
        ));
        let r = s.apply_outputs(&[out("main", 2), out("extra", 8)]).unwrap();
        assert_eq!(r.added, ["extra"]);
        assert_eq!(r.removed, ["aux"]);
    }

    #[test]
    fn meters_report_dbfs_per_channel() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| s.meters()["main"][0] > -7.0);
        let m = s.meters();
        assert_eq!(m["aux"], vec![-120.0]);
    }

    #[test]
    fn a_fade_tail_blocks_apply_and_the_voice_limit_is_enforced() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| s.engine.shared().voices.load(Ordering::Relaxed) == 1);
        s.panic().unwrap();
        assert!(matches!(
            s.apply_outputs(&[out("main", 2)]),
            Err(Error::Conflict(_))
        ));
        wait(|| s.engine.shared().voices.load(Ordering::Relaxed) == 0);
        s.apply_outputs(&[out("main", 2), out("x", 2)]).unwrap();
        for _ in 0..crate::engine::MAX_VOICES {
            s.start("p1", None, false).unwrap();
        }
        assert!(matches!(
            s.start("p1", None, false),
            Err(Error::Conflict(_))
        ));
    }

    #[test]
    fn step_and_select_stay_inside_the_list() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")],
        )
        .unwrap();
        s.step("p1", 5).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 1);
        s.step("p1", -5).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 0);
        assert!(s.select("p1", 2).is_err());
    }
}

#[cfg(test)]
mod show_tests {
    use super::tests::*;
    use super::*;

    fn built() -> (Session, tempfile::TempDir) {
        let (mut s, d, _r) = session();
        for n in ["long.wav", "short.wav"] {
            s.clips().load(n).unwrap();
        }
        s.create_player("p1", "Player 1").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "short.wav", "aux")],
        )
        .unwrap();
        s.step("p1", 1).unwrap();
        (s, d)
    }

    #[test]
    fn a_show_round_trips_through_json() {
        let (s, _d) = built();
        let show = s.export_show();
        let json = serde_json::to_string(&show).unwrap();
        let back: ShowFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, show);
        assert_eq!(back.players[0].standby, 1);
        assert_eq!(back.files(), ["long.wav", "short.wav"]);
    }

    #[test]
    fn load_replaces_outputs_and_players() {
        let (mut s, _d) = built();
        let mut show = s.export_show();
        show.outputs = vec![out("main", 2), out("aux", 1), out("extra", 6)];
        show.players[0].name = "Renamed".into();
        show.players.push(ShowPlayer {
            id: "p2".into(),
            name: "Two".into(),
            cues: vec![],
            standby: 0,
        });
        let report = s.load_show(show).unwrap();
        assert_eq!(report.added, ["extra"]);
        let snap = s.snapshot();
        assert_eq!(snap.players.len(), 2);
        assert_eq!(snap.players[0].name, "Renamed");
        assert_eq!(snap.outputs.len(), 3);
    }

    #[test]
    fn a_bad_show_changes_nothing() {
        let (mut s, _d) = built();
        let before = s.export_show();
        // layer on an output the show does not have
        let mut bad = before.clone();
        bad.outputs = vec![out("main", 2)];
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        // wrong version
        let mut bad = before.clone();
        bad.version = 99;
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        // duplicate player
        let mut bad = before.clone();
        bad.players.push(bad.players[0].clone());
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        // file that is not loaded
        let mut bad = before.clone();
        bad.players[0].cues[0].layers[0].file = "missing.wav".into();
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        assert_eq!(s.export_show(), before);
        // not while something plays
        s.start("p1", None, false).unwrap();
        assert!(matches!(
            s.load_show(before.clone()),
            Err(Error::Conflict(_))
        ));
        assert_eq!(
            s.snapshot().players.len(),
            1,
            "players kept after the refusal"
        );
    }

    #[test]
    fn restore_keeps_cues_of_missing_files_and_play_says_why() {
        let (mut s, _d) = built();
        let mut show = s.export_show();
        show.players[0].cues[0].layers[0].file = "gone.wav".into();
        show.mode = Mode::Show;
        s.restore_players(&show);
        assert_eq!(s.mode(), Mode::Show);
        assert_eq!(
            s.export_show().players[0].cues[0].layers[0].file,
            "gone.wav"
        );
        assert!(matches!(
            s.start("p1", Some(0), false),
            Err(Error::Invalid(_))
        ));
        assert!(s.start("p1", Some(1), false).is_ok());
    }
}
