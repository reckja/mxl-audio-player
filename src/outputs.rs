//! The outputs of the player: an MXL flow and an NMOS sender each (V2, V3).
//!
//! Apply (`Outputs::apply`) compares the wanted outputs with the published ones by
//! their stable key: new keys get a flow and a sender, missing keys lose them,
//! a changed label is re-registered. The channel count of a key never changes; a
//! different count needs a new key (V3, proposal).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mxl_nmos::{
    media_types, ActiveConnection, Channel, Device, Flow, Node, Rational, ResourceType, Role,
    Sender, Source, StagedConnection,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::engine::{Command, Engine, Output, MAX_OUTPUTS};
use crate::model::MAX_CHANNELS;
use crate::mxlio::{self, writer::WriterInstance};

pub const DEVICE_KEY: &str = "player";
pub const DEVICE_NAME: &str = "Audio Player";

/// One wanted output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputDef {
    /// Stable key, `a-z 0-9 -`, one or two parts separated by `/`
    /// (for example `player-1/out-a`). Never reused for something else.
    #[serde(default)]
    pub key: String,
    /// The sender label, for example `Main Playback`.
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub channels: usize,
    /// Set: this mono output carries the LTC of timecode generator `n` (one per
    /// player that has timecode) instead of cue audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ltc: Option<usize>,
    /// The player this output belongs to (every output has exactly one owner, D8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    /// mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4, ltc or `<n>ch`; sets the channel count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

struct Published {
    def: OutputDef,
    slot: usize,
    flow: Uuid,
}

/// What an Apply changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub relabelled: Vec<String>,
}

pub fn valid_key(key: &str) -> bool {
    let parts: Vec<&str> = key.split('/').collect();
    (1..=2).contains(&parts.len())
        && parts.iter().all(|p| {
            (1..=32).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub struct Outputs {
    instance: Arc<WriterInstance>,
    domain_id: Uuid,
    seed: String,
    commit: usize,
    published: BTreeMap<String, Published>,
    /// Every key that was ever published with its channel count (and LTC flag). The ids hang
    /// on the key, so a key must never come back as a different format (V3).
    used: BTreeMap<String, (usize, bool)>,
    used_file: Option<std::path::PathBuf>,
}

impl Outputs {
    pub fn new(instance: Arc<WriterInstance>, domain_id: Uuid, seed: &str, commit: usize) -> Self {
        Self {
            instance,
            domain_id,
            seed: seed.to_string(),
            commit,
            published: BTreeMap::new(),
            used: BTreeMap::new(),
            used_file: None,
        }
    }

    /// Remember the used keys in a file (read now, written at every change).
    pub fn remember_keys_in(&mut self, path: std::path::PathBuf) {
        if let Ok(bytes) = std::fs::read(&path) {
            match serde_json::from_slice(&bytes) {
                Ok(m) => self.used = m,
                Err(e) => {
                    tracing::warn!(file = %path.display(), "used output keys not readable: {e}")
                }
            }
        }
        self.used_file = Some(path);
    }

    fn save_used(&self) {
        if let Some(p) = &self.used_file {
            let json = serde_json::to_vec_pretty(&self.used).unwrap_or_default();
            if let Err(e) = crate::state::write_atomic(p, &json) {
                tracing::warn!("used output keys not saved: {e}");
            }
        }
    }

    /// The NMOS device every sender belongs to.
    pub fn insert_device(node: &Node) -> Result<(), mxl_nmos::Error> {
        node.insert_device(Device::new(DEVICE_KEY, DEVICE_NAME).description("MXL audio player"))
    }

    pub fn defs(&self) -> Vec<OutputDef> {
        self.published.values().map(|p| p.def.clone()).collect()
    }

    pub fn slot(&self, key: &str) -> Option<usize> {
        self.published.get(key).map(|p| p.slot)
    }

    pub fn len(&self) -> usize {
        self.published.len()
    }

    pub fn is_empty(&self) -> bool {
        self.published.is_empty()
    }

    /// Check a wanted list without changing anything.
    pub fn validate(&self, wanted: &[OutputDef]) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for def in wanted {
            if !valid_key(&def.key) {
                return Err(format!("output key {:?} is not valid", def.key));
            }
            if !seen.insert(def.key.as_str()) {
                return Err(format!("output key {:?} appears twice", def.key));
            }
            if def.label.trim().is_empty() {
                return Err(format!("output {:?} has no label", def.key));
            }
            if def.channels == 0 || def.channels > MAX_CHANNELS {
                return Err(format!(
                    "output {:?}: {} channels (1 to {MAX_CHANNELS})",
                    def.key, def.channels
                ));
            }
            if let Some(n) = def.ltc {
                if n >= crate::engine::MAX_TC || def.channels != 1 {
                    return Err(format!(
                        "output {:?}: LTC needs one channel and a generator below {}",
                        def.key,
                        crate::engine::MAX_TC
                    ));
                }
            }
            if !self.published.contains_key(&def.key) {
                if let Some((ch, ltc)) = self.used.get(&def.key) {
                    if *ch != def.channels || *ltc != def.ltc.is_some() {
                        return Err(format!(
                            "output key {:?} was used with {} channel{} before; the ids hang on the key, so use a new key",
                            def.key,
                            ch,
                            if *ch == 1 { "" } else { "s" }
                        ));
                    }
                }
            }
            if let Some(p) = self.published.get(&def.key) {
                if p.def.ltc != def.ltc {
                    return Err(format!(
                        "output {:?}: LTC cannot be switched on or off; use a new key",
                        def.key
                    ));
                }
                if p.def.channels != def.channels {
                    return Err(format!(
                        "output {:?} has {} channels; a different count needs a new key",
                        def.key, p.def.channels
                    ));
                }
            }
        }
        if wanted.len() > MAX_OUTPUTS {
            return Err(format!("more than {MAX_OUTPUTS} outputs"));
        }
        Ok(())
    }

    /// Make the published outputs equal `wanted`.
    pub fn apply(
        &mut self,
        engine: &mut Engine,
        node: &Node,
        wanted: &[OutputDef],
    ) -> Result<ApplyReport, String> {
        self.validate(wanted)?;
        let mut report = ApplyReport::default();
        let keep: std::collections::BTreeSet<&str> =
            wanted.iter().map(|d| d.key.as_str()).collect();
        let gone: Vec<String> = self
            .published
            .keys()
            .filter(|k| !keep.contains(k.as_str()))
            .cloned()
            .collect();
        for key in gone {
            self.unpublish(engine, node, &key)?;
            report.removed.push(key);
        }
        for def in wanted {
            match self.published.get(&def.key) {
                None => {
                    self.publish(engine, node, def)?;
                    report.added.push(def.key.clone());
                }
                Some(p) if p.def.label != def.label => {
                    let flow = p.flow;
                    self.nmos(node, def, flow, false)
                        .map_err(|e| format!("NMOS: {e}"))?;
                    if let Some(p) = self.published.get_mut(&def.key) {
                        p.def.label = def.label.clone();
                        p.def.player = def.player.clone();
                        p.def.kind = def.kind.clone();
                    }
                    report.relabelled.push(def.key.clone());
                }
                Some(_) => {
                    // owner and kind follow the wanted list (the key and format never change)
                    if let Some(p) = self.published.get_mut(&def.key) {
                        p.def.player = def.player.clone();
                        p.def.kind = def.kind.clone();
                    }
                }
            }
        }
        Ok(report)
    }

    fn publish(&mut self, engine: &mut Engine, node: &Node, def: &OutputDef) -> Result<(), String> {
        let used: Vec<usize> = self.published.values().map(|p| p.slot).collect();
        let slot = (0..MAX_OUTPUTS)
            .find(|s| !used.contains(s))
            .ok_or("no free output slot")?;
        let flow = mxlio::output_flow_id(&self.seed, &def.key);
        let flow_def = mxlio::audio_flow_def(
            flow,
            node.resource_id(ResourceType::Source, &def.key),
            node.resource_id(ResourceType::Device, DEVICE_KEY),
            &def.label,
            def.channels,
        );
        let writer = self
            .instance
            .create_samples_writer(&flow_def, self.commit as u32)?;
        if writer.channels != def.channels {
            return Err(format!(
                "flow {flow} exists with {} channels, not {}",
                writer.channels, def.channels
            ));
        }
        let output = match def.ltc {
            Some(tc) => Output::ltc(Box::new(writer), tc, self.commit)?,
            None => Output::new(Box::new(writer), def.channels, self.commit)?,
        };
        engine.send(Command::SetOutput {
            slot,
            output: Some(Box::new(output)),
        })?;
        self.nmos(node, def, flow, true)
            .map_err(|e| format!("NMOS: {e}"))?;
        tracing::info!(output = %def.key, %flow, channels = def.channels, "output published");
        self.published.insert(
            def.key.clone(),
            Published {
                def: def.clone(),
                slot,
                flow,
            },
        );
        let now = (def.channels, def.ltc.is_some());
        if self.used.insert(def.key.clone(), now) != Some(now) {
            self.save_used();
        }
        Ok(())
    }

    /// End the flow first, then take the sender out of the registry (V2).
    fn unpublish(&mut self, engine: &mut Engine, node: &Node, key: &str) -> Result<(), String> {
        let Some(p) = self.published.remove(key) else {
            return Ok(());
        };
        engine.send(Command::SetOutput {
            slot: p.slot,
            output: None,
        })?;
        reclaim(engine, 1);
        if let Err(e) = node.erase(ResourceType::Source, key) {
            tracing::warn!(output = key, "NMOS erase: {e}");
        }
        tracing::info!(output = key, flow = %p.flow, "output unpublished");
        Ok(())
    }

    /// End every flow (shutdown): the engine hands the writers back and they are
    /// released here, which removes the flows.
    pub fn release_all(&mut self, engine: &mut Engine) {
        let slots: Vec<usize> = self.published.values().map(|p| p.slot).collect();
        let mut sent = 0;
        for slot in slots {
            if engine
                .send(Command::SetOutput { slot, output: None })
                .is_ok()
            {
                sent += 1;
            }
        }
        reclaim(engine, sent);
        self.published.clear();
    }

    fn nmos(
        &self,
        node: &Node,
        def: &OutputDef,
        flow: Uuid,
        first: bool,
    ) -> Result<(), mxl_nmos::Error> {
        let key = def.key.as_str();
        let channels = (1..=def.channels)
            .map(|i| Channel::new(i.to_string()))
            .collect();
        let description = format!(
            "{} channel{}",
            def.channels,
            if def.channels == 1 { "" } else { "s" }
        );
        let mut source = Source::audio(key, DEVICE_KEY, channels);
        source.label = def.label.clone();
        source.description = description.clone();
        mxl_nmos::add_group_hint(&mut source.tags, &def.label, "Audio");
        node.insert_source(source)?;
        let mut f = Flow::audio(
            key,
            key,
            DEVICE_KEY,
            media_types::AUDIO_FLOAT32,
            Rational::new(48_000, 1),
            Some(32),
        );
        f.label = def.label.clone();
        f.description = description.clone();
        mxl_nmos::add_group_hint(&mut f.tags, &def.label, "Audio");
        node.insert_flow(f)?;
        let mut sender = Sender::mxl(key, key, DEVICE_KEY);
        sender.label = def.label.clone();
        sender.description = description;
        sender.mxl_domain_id = Some(self.domain_id);
        sender.mxl_flow_id = Some(flow);
        mxl_nmos::add_group_hint(&mut sender.tags, &def.label, "Audio");
        node.insert_sender(sender)?;
        if first {
            node.set_staged(
                Role::Sender,
                key,
                StagedConnection {
                    master_enable: true,
                    peer_id: None,
                    mxl_domain_id: Some(self.domain_id).into(),
                    mxl_flow_id: Some(flow).into(),
                },
            )?;
            node.set_active(
                Role::Sender,
                key,
                ActiveConnection {
                    master_enable: true,
                    peer_id: None,
                    mxl_domain_id: Some(self.domain_id),
                    mxl_flow_id: Some(flow),
                },
            )?;
        }
        Ok(())
    }
}

/// Wait until the audio thread has handed back `writers` outputs (at most 500 ms)
/// and release them.
fn reclaim(engine: &mut Engine, mut writers: usize) {
    let until = Instant::now() + Duration::from_millis(500);
    while writers > 0 && Instant::now() < until {
        let drained = engine.drain_garbage();
        writers = writers.saturating_sub(drained.outputs);
        if writers > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    if writers > 0 {
        tracing::warn!(
            writers,
            "the audio thread did not hand back all outputs in time"
        );
    }
}

/// The real output backend of the session: MXL flows plus NMOS senders.
pub struct NmosBackend {
    outputs: Outputs,
    node: Node,
}

impl NmosBackend {
    pub fn new(outputs: Outputs, node: Node) -> Self {
        Self { outputs, node }
    }
}

impl crate::session::OutputBackend for NmosBackend {
    fn defs(&self) -> Vec<OutputDef> {
        self.outputs.defs()
    }

    fn slot(&self, key: &str) -> Option<usize> {
        self.outputs.slot(key)
    }

    fn apply(&mut self, engine: &mut Engine, wanted: &[OutputDef]) -> Result<ApplyReport, String> {
        self.outputs.apply(engine, &self.node, wanted)
    }

    fn release_all(&mut self, engine: &mut Engine) {
        self.outputs.release_all(engine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        for ok in ["a", "player-1/out-a", "main/5-1", "x".repeat(32).as_str()] {
            assert!(valid_key(ok), "{ok}");
        }
        for bad in [
            "",
            "A",
            "a/b/c",
            "a b",
            "a_b",
            "/a",
            "a/",
            "ä",
            &"x".repeat(33),
        ] {
            assert!(!valid_key(bad), "{bad}");
        }
    }
}
