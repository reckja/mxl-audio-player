//! Outputs belong to exactly one player (deviation D8).
//!
//! Every output has an owner (`player`) and a kind (`kind`: mono, stereo, 3.0, 5.1, 7.1, 5.1.4,
//! 7.1.4, `ltc` or `<n>ch`). The kind fixes the channel count. The label is made by the
//! player: `<player name> <kind>` with a number when the player has several of one kind
//! («Band Backing Stereo 2»). Nothing is mixed in the player; the audio mixer mixes the
//! streams. A layer, a pad, a stream or a timecode may only use an output of its own player.
//!
//! Old shows and configurations (before 0.2.0) have a global list of outputs that players
//! share: `migrate` gives every output to the first player that uses it, copies it for the
//! other players that use it (new key) and drops the outputs nobody uses.

use std::collections::BTreeSet;

use crate::outputs::{valid_key, OutputDef};
use crate::session::{ShowFile, ShowPlayer};

/// Key of the main LTC: the one LTC output that belongs to no player (deviation D9). Players
/// that choose it share its generator; the player that started last drives it.
pub const MAIN_LTC_KEY: &str = "main/ltc";

/// Label of the main LTC output.
pub const MAIN_LTC_LABEL: &str = "Main LTC";

pub const KINDS: &[&str] = &[
    "mono", "stereo", "3.0", "5.1", "7.1", "5.1.4", "7.1.4", "ltc",
];

/// Channels of a kind (`None`: not a kind).
pub fn kind_channels(kind: &str) -> Option<usize> {
    match kind {
        "mono" | "ltc" => Some(1),
        "stereo" => Some(2),
        "3.0" => Some(3),
        "5.1" => Some(6),
        "7.1" => Some(8),
        "5.1.4" => Some(10),
        "7.1.4" => Some(12),
        _ => kind
            .strip_suffix("ch")
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| (1..=crate::model::MAX_CHANNELS).contains(n)),
    }
}

/// The kind of an old output that has none.
pub fn kind_for(channels: usize, ltc: bool) -> String {
    if ltc {
        return "ltc".into();
    }
    KINDS
        .iter()
        .find(|k| **k != "ltc" && kind_channels(k) == Some(channels))
        .map_or_else(|| format!("{channels}ch"), |k| (*k).to_string())
}

/// The kind as shown in labels.
pub fn kind_name(kind: &str) -> String {
    match kind {
        "mono" => "Mono".into(),
        "stereo" => "Stereo".into(),
        "ltc" => "LTC".into(),
        k if k.ends_with("ch") => format!("{} ch", &k[..k.len() - 2]),
        k => k.into(),
    }
}

fn slug(kind: &str) -> String {
    kind.replace('.', "-")
}

/// Every output key a player uses (cue layers, pads, stream, timecode).
pub fn refs(p: &ShowPlayer) -> Vec<&str> {
    let mut v: Vec<&str> = Vec::new();
    for c in &p.cues {
        v.extend(c.layers.iter().flat_map(|l| l.output_keys()));
    }
    for b in &p.banks {
        for pad in &b.pads {
            v.extend(pad.cue.layers.iter().flat_map(|l| l.output_keys()));
        }
    }
    if !p.stream.output.is_empty() {
        v.push(&p.stream.output);
    }
    if let Some(t) = &p.timecode {
        v.push(&t.output);
    }
    v
}

fn each_layer_ref_mut(l: &mut crate::session::LayerDef, f: &mut impl FnMut(&mut String)) {
    f(&mut l.output);
    for c in l.routing.iter_mut().flatten() {
        f(&mut c.output);
    }
}

fn each_ref_mut(p: &mut ShowPlayer, f: &mut impl FnMut(&mut String)) {
    for c in &mut p.cues {
        c.layers.iter_mut().for_each(|l| each_layer_ref_mut(l, f));
    }
    for b in &mut p.banks {
        for pad in &mut b.pads {
            pad.cue
                .layers
                .iter_mut()
                .for_each(|l| each_layer_ref_mut(l, f));
        }
    }
    if !p.stream.output.is_empty() {
        f(&mut p.stream.output);
    }
    if let Some(t) = &mut p.timecode {
        f(&mut t.output);
    }
}

/// A new key for an output of `player`: `<player>/<kind>-<n>` with the smallest free `n`.
pub fn new_key(player: &str, kind: &str, taken: &BTreeSet<String>) -> String {
    (1..)
        .map(|n| format!("{player}/{}-{n}", slug(kind)))
        .find(|k| !taken.contains(k))
        .unwrap_or_default()
}

/// Labels of the outputs of every player: `<name> <kind>`, numbered when a kind repeats.
/// Needs the owner and kind of every output (call `fill` first).
pub fn relabel(outputs: &mut [OutputDef], players: &[(&str, &str)]) {
    for (id, name) in players {
        let mut mine: Vec<usize> = (0..outputs.len())
            .filter(|&i| outputs[i].player.as_deref() == Some(id))
            .collect();
        mine.sort_by(|&a, &b| outputs[a].key.cmp(&outputs[b].key));
        for &i in &mine {
            let kind = outputs[i].kind.clone().unwrap_or_default();
            let same: Vec<usize> = mine
                .iter()
                .copied()
                .filter(|&j| outputs[j].kind.as_deref() == Some(kind.as_str()))
                .collect();
            let label = if same.len() > 1 {
                let n = same.iter().position(|&j| j == i).unwrap_or(0) + 1;
                format!("{name} {} {n}", kind_name(&kind))
            } else {
                format!("{name} {}", kind_name(&kind))
            };
            outputs[i].label = label;
        }
    }
}

/// Complete the outputs of an Apply: a missing key is made, the kind sets the channel count,
/// then the labels follow from the names of the players. Fails for a missing or unknown owner
/// and for a kind that does not fit (`ltc` needs the generator, other kinds must not have one).
pub fn fill(outputs: &mut [OutputDef], players: &[(&str, &str)]) -> Result<(), String> {
    let mut taken: BTreeSet<String> = outputs
        .iter()
        .filter(|o| !o.key.is_empty())
        .map(|o| o.key.clone())
        .collect();
    for o in outputs.iter_mut() {
        if o.key == MAIN_LTC_KEY {
            if o.player.is_some() || o.ltc.is_none() {
                return Err(format!(
                    "output {MAIN_LTC_KEY:?} is the main LTC: no player, and it needs the generator"
                ));
            }
            o.channels = 1;
            o.kind = Some("ltc".into());
            o.label = MAIN_LTC_LABEL.into();
            continue;
        }
        let owner = o
            .player
            .clone()
            .ok_or_else(|| format!("output {:?} has no player", o.key))?;
        if !players.iter().any(|(id, _)| *id == owner) {
            return Err(format!(
                "output {:?}: player {owner:?} does not exist",
                o.key
            ));
        }
        let kind = match &o.kind {
            Some(k) => k.clone(),
            None => kind_for(o.channels, o.ltc.is_some()),
        };
        let channels = kind_channels(&kind)
            .ok_or_else(|| format!("output {:?}: unknown kind {kind:?}", o.key))?;
        if (kind == "ltc") != o.ltc.is_some() {
            return Err(format!(
                "output {:?}: only the kind ltc carries timecode (and it needs the generator)",
                o.key
            ));
        }
        o.channels = channels;
        o.kind = Some(kind.clone());
        if o.key.is_empty() {
            o.key = new_key(&owner, &kind, &taken);
            taken.insert(o.key.clone());
        }
        if !valid_key(&o.key) {
            return Err(format!("output key {:?} is not valid", o.key));
        }
    }
    relabel(outputs, players);
    Ok(())
}

/// Every reference of a player points to an output of that player.
pub fn check(show: &ShowFile) -> Result<(), String> {
    for p in &show.players {
        for key in refs(p) {
            let Some(o) = show.outputs.iter().find(|o| o.key == key) else {
                continue; // a missing output is reported by the usual checks
            };
            if o.key != MAIN_LTC_KEY && o.player.as_deref() != Some(p.id.as_str()) {
                return Err(format!(
                    "player {:?} uses the output {:?} of another player; every player has its own outputs",
                    p.name, o.label
                ));
            }
        }
    }
    Ok(())
}

/// Bring an old show to the rule (see the module text). Shows that follow the rule only get
/// their kinds and labels completed.
pub fn migrate(show: &mut ShowFile) -> Result<(), String> {
    let mut taken: BTreeSet<String> = show.outputs.iter().map(|o| o.key.clone()).collect();
    let mut extra: Vec<OutputDef> = Vec::new();
    let order: Vec<String> = show.players.iter().map(|p| p.id.clone()).collect();
    for o in &mut show.outputs {
        if o.player.is_some() || o.key == MAIN_LTC_KEY {
            continue;
        }
        // an LTC output belongs to the player whose timecode uses it
        let users: Vec<usize> = (0..show.players.len())
            .filter(|&i| refs(&show.players[i]).contains(&o.key.as_str()))
            .collect();
        let Some((&first, rest)) = users.split_first() else {
            o.player = None; // nobody uses it: dropped below
            continue;
        };
        o.player = Some(order[first].clone());
        let kind = kind_for(o.channels, o.ltc.is_some());
        for &i in rest {
            if o.ltc.is_some() {
                continue; // a generator belongs to one player
            }
            let key = new_key(&order[i], &kind, &taken);
            taken.insert(key.clone());
            let (old, new) = (o.key.clone(), key.clone());
            each_ref_mut(&mut show.players[i], &mut |r| {
                if *r == old {
                    *r = new.clone();
                }
            });
            extra.push(OutputDef {
                key,
                label: String::new(),
                channels: o.channels,
                ltc: None,
                player: Some(order[i].clone()),
                kind: Some(kind.clone()),
            });
        }
    }
    show.outputs
        .retain(|o| o.player.is_some() || o.key == MAIN_LTC_KEY);
    show.outputs.extend(extra);
    let names: Vec<(&str, &str)> = show
        .players
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();
    fill(&mut show.outputs, &names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Mode, SHOW_VERSION};

    fn out(key: &str, channels: usize) -> OutputDef {
        OutputDef {
            key: key.into(),
            label: key.into(),
            channels,
            ltc: None,
            player: None,
            kind: None,
        }
    }

    fn player(id: &str, name: &str, outputs: &[&str]) -> ShowPlayer {
        let cues: Vec<serde_json::Value> = outputs
            .iter()
            .map(|o| serde_json::json!({"name": "c", "layers": [{"file": "a.wav", "output": o}]}))
            .collect();
        serde_json::from_value(serde_json::json!({"id": id, "name": name, "cues": cues})).unwrap()
    }

    fn show(outputs: Vec<OutputDef>, players: Vec<ShowPlayer>) -> ShowFile {
        ShowFile {
            version: SHOW_VERSION,
            mode: Mode::Edit,
            outputs,
            players,
        }
    }

    #[test]
    fn kinds_fix_the_channels() {
        assert_eq!(kind_channels("5.1"), Some(6));
        assert_eq!(kind_channels("7.1.4"), Some(12));
        assert_eq!(kind_channels("ltc"), Some(1));
        assert_eq!(kind_channels("4ch"), Some(4));
        assert_eq!(kind_channels("65ch"), None);
        assert_eq!(kind_channels("quad"), None);
        assert_eq!(kind_for(2, false), "stereo");
        assert_eq!(kind_for(6, false), "5.1");
        assert_eq!(kind_for(4, false), "4ch");
        assert_eq!(kind_for(1, true), "ltc");
    }

    #[test]
    fn labels_have_the_player_name_the_kind_and_a_number_for_repeats() {
        let mut outs = vec![
            OutputDef {
                player: Some("band".into()),
                kind: Some("5.1".into()),
                ..out("band/5-1-1", 6)
            },
            OutputDef {
                player: Some("band".into()),
                kind: Some("stereo".into()),
                ..out("band/stereo-1", 2)
            },
            OutputDef {
                player: Some("band".into()),
                kind: Some("stereo".into()),
                ..out("band/stereo-2", 2)
            },
            OutputDef {
                player: Some("band".into()),
                kind: Some("ltc".into()),
                ltc: Some(0),
                ..out("band/ltc-1", 1)
            },
            OutputDef {
                player: Some("wall".into()),
                kind: Some("stereo".into()),
                ..out("wall/stereo-1", 2)
            },
        ];
        relabel(&mut outs, &[("band", "Band Backing"), ("wall", "Cartwall")]);
        let labels: Vec<&str> = outs.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Band Backing 5.1",
                "Band Backing Stereo 1",
                "Band Backing Stereo 2",
                "Band Backing LTC",
                "Cartwall Stereo"
            ]
        );
    }

    #[test]
    fn fill_makes_keys_sets_channels_and_refuses_bad_input() {
        let mut outs = vec![
            OutputDef {
                key: String::new(),
                player: Some("p".into()),
                kind: Some("5.1".into()),
                ..out("", 2)
            },
            OutputDef {
                key: String::new(),
                player: Some("p".into()),
                kind: Some("stereo".into()),
                ..out("", 9)
            },
            OutputDef {
                key: String::new(),
                player: Some("p".into()),
                kind: Some("stereo".into()),
                ..out("", 9)
            },
        ];
        fill(&mut outs, &[("p", "Pod")]).unwrap();
        assert_eq!(outs[0].key, "p/5-1-1");
        assert_eq!(outs[0].channels, 6);
        assert_eq!(outs[1].key, "p/stereo-1");
        assert_eq!(outs[2].key, "p/stereo-2");
        assert_eq!(outs[2].label, "Pod Stereo 2");

        let mut none = vec![out("a", 2)];
        assert!(fill(&mut none, &[("p", "P")])
            .unwrap_err()
            .contains("no player"));
        let mut ghost = vec![OutputDef {
            player: Some("x".into()),
            ..out("a", 2)
        }];
        assert!(fill(&mut ghost, &[("p", "P")])
            .unwrap_err()
            .contains("does not exist"));
        let mut bad = vec![OutputDef {
            player: Some("p".into()),
            kind: Some("quad".into()),
            ..out("a", 4)
        }];
        assert!(fill(&mut bad, &[("p", "P")])
            .unwrap_err()
            .contains("unknown kind"));
        let mut ltc = vec![OutputDef {
            player: Some("p".into()),
            kind: Some("ltc".into()),
            ..out("a", 1)
        }];
        assert!(fill(&mut ltc, &[("p", "P")])
            .unwrap_err()
            .contains("generator"));
    }

    #[test]
    fn migrate_gives_shared_outputs_to_the_first_player_and_copies_them_for_the_others() {
        let mut s = show(
            vec![out("stage", 2), out("click", 1), out("unused", 2)],
            vec![
                player("a", "Band", &["stage", "click"]),
                player("b", "Radio", &["stage"]),
            ],
        );
        migrate(&mut s).unwrap();
        // the first user keeps the key (and so the NMOS sender); nobody's output is gone only if used
        let keys: Vec<&str> = s.outputs.iter().map(|o| o.key.as_str()).collect();
        assert!(keys.contains(&"stage") && keys.contains(&"click"));
        assert!(!keys.contains(&"unused"));
        let copy = s
            .outputs
            .iter()
            .find(|o| o.player.as_deref() == Some("b"))
            .unwrap();
        assert_eq!(copy.key, "b/stereo-1");
        assert_eq!(copy.label, "Radio Stereo");
        assert_eq!(s.players[1].cues[0].layers[0].output, "b/stereo-1");
        assert_eq!(s.players[0].cues[0].layers[0].output, "stage");
        let band: Vec<&str> = s
            .outputs
            .iter()
            .filter(|o| o.player.as_deref() == Some("a"))
            .map(|o| o.label.as_str())
            .collect();
        assert_eq!(band, ["Band Stereo", "Band Mono"]);
        assert!(check(&s).is_ok());
        // a second run changes nothing
        let again = s.outputs.clone();
        migrate(&mut s).unwrap();
        assert_eq!(s.outputs, again);
    }

    #[test]
    fn check_refuses_the_output_of_another_player() {
        let mut s = show(
            vec![out("stage", 2)],
            vec![player("a", "Band", &["stage"]), player("b", "Radio", &[])],
        );
        migrate(&mut s).unwrap();
        s.players[1] = player("b", "Radio", &["stage"]);
        let e = check(&s).unwrap_err();
        assert!(e.contains("another player"), "{e}");
    }

    #[test]
    fn an_ltc_output_belongs_to_the_player_with_the_timecode() {
        let mut p = player("a", "Band", &[]);
        p.timecode = Some(
            serde_json::from_value(serde_json::json!({"generator": 2, "output": "p1-ltc"}))
                .unwrap(),
        );
        let mut o = out("p1-ltc", 1);
        o.ltc = Some(2);
        let mut s = show(vec![o], vec![p]);
        migrate(&mut s).unwrap();
        assert_eq!(s.outputs[0].player.as_deref(), Some("a"));
        assert_eq!(s.outputs[0].kind.as_deref(), Some("ltc"));
        assert_eq!(s.outputs[0].label, "Band LTC");
    }

    #[test]
    fn the_main_ltc_belongs_to_no_player_and_survives_migration() {
        let mut o = vec![OutputDef {
            ltc: Some(5),
            kind: None,
            label: "x".into(),
            player: None,
            ..out(MAIN_LTC_KEY, 1)
        }];
        fill(&mut o, &[]).unwrap();
        assert_eq!(o[0].label, MAIN_LTC_LABEL);
        assert_eq!(o[0].kind.as_deref(), Some("ltc"));
        // with a player it is refused, and without generator too
        let mut bad = vec![OutputDef {
            player: Some("p1".into()),
            ltc: Some(5),
            ..out(MAIN_LTC_KEY, 1)
        }];
        assert!(fill(&mut bad, &[("p1", "P")]).is_err());
        let mut none = vec![out(MAIN_LTC_KEY, 1)];
        assert!(fill(&mut none, &[]).is_err());
    }
}
