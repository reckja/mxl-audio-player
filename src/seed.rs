//! Players and outputs from the platform configuration (`PLAYERS_JSON`, deviation D13).
//!
//! The platform plans the connections before a show exists, so it needs the senders in advance.
//! `PLAYERS_JSON` (or the file named by `PLAYERS_FILE`, for example a ConfigMap) lists the
//! players and their outputs by kind:
//!
//! `[{"id":"p1","name":"Player 1","kind":"cuelist","outputs":["5.1","stereo"]}]`
//!
//! When the player starts with no stored show, it makes the players and outputs, with the same
//! keys, labels and NMOS ids as when somebody makes them in the web UI (`<player>/<kind>-<n>`,
//! ids from `NMOS_SEED` and the key). This is only the start of a production: afterwards
//! everything can be changed, added and removed like for any player, and the NMOS senders follow.
//! A stored show is never touched, so the list does not bring back what somebody removed.

use serde::Deserialize;

use crate::ownership::kind_channels;
use crate::session::{valid_id, PlayerKind, MAX_PLAYERS};

/// One player of the platform configuration.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerSeed {
    pub id: String,
    pub name: String,
    /// `cuelist` (default), `cartwall` or `stream`.
    #[serde(default)]
    pub kind: PlayerKind,
    /// Kinds of the outputs (`mono`, `stereo`, `3.0`, `5.1`, `7.1`, `5.1.4`, `7.1.4`, `<n>ch`);
    /// the same kind may be listed more than once.
    #[serde(default)]
    pub outputs: Vec<String>,
}

/// Reads and checks the list. An empty text gives an empty list.
pub fn parse(text: &str) -> Result<Vec<PlayerSeed>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let seeds: Vec<PlayerSeed> =
        serde_json::from_str(text).map_err(|e| format!("not a list of players: {e}"))?;
    if seeds.len() > MAX_PLAYERS {
        return Err(format!("more than {MAX_PLAYERS} players"));
    }
    for (i, s) in seeds.iter().enumerate() {
        if !valid_id(&s.id) {
            return Err(format!(
                "player id {:?}: a-z 0-9 -, 1 to 32 characters",
                s.id
            ));
        }
        if seeds[..i].iter().any(|o| o.id == s.id) {
            return Err(format!("player id {:?} is listed twice", s.id));
        }
        if s.name.trim().is_empty() || s.name.chars().count() > 64 {
            return Err(format!("player {:?}: the name is 1 to 64 characters", s.id));
        }
        for k in &s.outputs {
            if k == "ltc" || kind_channels(k).is_none() {
                return Err(format!(
                    "player {:?}: {k:?} is not an output kind (mono, stereo, 3.0, 5.1, 7.1, 5.1.4, 7.1.4 or <n>ch)",
                    s.id
                ));
            }
        }
    }
    Ok(seeds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_read_with_defaults() {
        let s = parse(
            r#"[{"id":"p1","name":"Player 1","kind":"cuelist","outputs":["5.1","stereo"]},
                {"id":"cw","name":"Cartwall","kind":"cartwall","outputs":["stereo","stereo"]},
                {"id":"x","name":"X"}]"#,
        )
        .unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].outputs, ["5.1", "stereo"]);
        assert_eq!(s[1].kind, PlayerKind::Cartwall);
        assert_eq!(s[2].kind, PlayerKind::Cuelist);
        assert!(s[2].outputs.is_empty());
        assert!(parse("  ").unwrap().is_empty());
        let st = parse(r#"[{"id":"radio","name":"Radio","kind":"stream","outputs":["stereo"]}]"#)
            .unwrap();
        assert_eq!(st[0].kind, PlayerKind::Stream);
    }

    #[test]
    fn a_bad_list_is_refused_with_the_reason() {
        for (text, why) in [
            ("{}", "not a list"),
            (r#"[{"id":"P 1","name":"a"}]"#, "player id"),
            (r#"[{"id":"a","name":"a"},{"id":"a","name":"b"}]"#, "twice"),
            (r#"[{"id":"a","name":" "}]"#, "name"),
            (r#"[{"id":"a","name":"a","kind":"tape"}]"#, "not a list"),
            (
                r#"[{"id":"a","name":"a","outputs":["9.9"]}]"#,
                "output kind",
            ),
            (
                r#"[{"id":"a","name":"a","outputs":["ltc"]}]"#,
                "output kind",
            ),
            (r#"[{"id":"a","name":"a","size":1}]"#, "not a list"),
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.contains(why), "{text}: {e}");
        }
    }
}
