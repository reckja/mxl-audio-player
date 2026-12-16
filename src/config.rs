//! Settings from the environment and an optional JSON file (V1).
//!
//! Order: environment, then `PLAYER_CONFIG_FILE`, then the default. Unknown
//! variables are ignored. An invalid value is an error; the process then exits
//! with code 78. The table of all settings is in SPECIFICATION.md.

use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use uuid::Uuid;

use crate::mxlio::domain;

pub const DEFAULT_WEB_PORT: u16 = 8200;
pub const DEFAULT_NMOS_PORT: u16 = 3352;
/// Default of `PRELOAD_RESERVE_MB`: proposed, to be confirmed by the owner.
pub const DEFAULT_PRELOAD_RESERVE_MB: u64 = 512;
pub const MXL_REVISION: &str = "218ddaa0a08c12ffe75fc475ae65aa3d9eef16d7";

#[derive(Clone)]
pub struct Config {
    pub host_id: String,
    pub state_dir: PathBuf,
    pub library_dir: PathBuf,
    pub web_port: u16,
    pub nmos_port: u16,
    pub nmos_seed: String,
    pub nmos_label: String,
    pub nmos_tags: BTreeMap<String, Vec<String>>,
    pub nmos_host: Option<Ipv4Addr>,
    /// RTP-MIDI control port (data port is +1); `None`: off (`RTPMIDI_ENABLED`, `RTPMIDI_PORT`).
    pub rtpmidi_port: Option<u16>,
    /// OSC UDP port; `None`: off (`OSC_ENABLED`, `OSC_PORT`).
    pub osc_port: Option<u16>,
    /// Address the RTP-MIDI and OSC inputs listen on (`CONTROL_INPUT_BIND`).
    pub control_input_bind: Ipv4Addr,
    pub nmos_registry: Option<String>,
    pub nmos_query: Option<String>,
    pub nmos_dns_sd: bool,
    pub scan_path: PathBuf,
    pub output_domain_dir: PathBuf,
    pub output_domain_id: Uuid,
    pub history_ns: u64,
    pub cleanup_on_exit: bool,
    pub shutdown_timeout: Duration,
    pub rt_priority: Option<u8>,
    /// Memory in MiB the preload check leaves free (`PRELOAD_RESERVE_MB`, V12).
    pub preload_reserve_mb: u64,
    /// A secret: never logged, never exported (see the `Debug` impl).
    pub api_token: Option<String>,
    pub widget_frame_ancestors: String,
    /// RTSP base of a shared MediaMTX; `None`: the player runs its own.
    pub preview_publish_url: Option<String>,
    /// Path prefix of all preview streams on MediaMTX.
    pub preview_path_prefix: String,
    /// Public WHEP base for browsers; `None`: page host and `mediamtx_whep_port`.
    pub preview_whep_url: Option<String>,
    /// API of a shared MediaMTX (listener counts).
    pub mediamtx_api_url: Option<String>,
    pub mediamtx_rtsp_port: u16,
    pub mediamtx_whep_port: u16,
    pub mediamtx_ice_udp_port: u16,
    pub mediamtx_bin: String,
    /// Most preview streams at the same time.
    pub max_preview_streams: usize,
    /// Players and outputs of the platform (`PLAYERS_JSON` or `PLAYERS_FILE`): the start of a new production.
    pub players: Vec<crate::seed::PlayerSeed>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("host_id", &self.host_id)
            .field("state_dir", &self.state_dir)
            .field("library_dir", &self.library_dir)
            .field("web_port", &self.web_port)
            .field("nmos_port", &self.nmos_port)
            .field("nmos_seed", &self.nmos_seed)
            .field("nmos_label", &self.nmos_label)
            .field("scan_path", &self.scan_path)
            .field("output_domain_dir", &self.output_domain_dir)
            .field("output_domain_id", &self.output_domain_id)
            .field("rt_priority", &self.rt_priority)
            .field("preload_reserve_mb", &self.preload_reserve_mb)
            .field("api_token", &self.api_token.as_ref().map(|_| "<set>"))
            .finish_non_exhaustive()
    }
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its length.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    if ok {
        let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
        let name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    "player".to_string()
}

/// The file's values as text, so env and file share one parser. Objects and
/// arrays (`NMOS_TAGS`) become their JSON text.
fn read_file(path: &str) -> Result<HashMap<String, String>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("PLAYER_CONFIG_FILE {path}: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("PLAYER_CONFIG_FILE {path}: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| format!("PLAYER_CONFIG_FILE {path}: not a JSON object"))?;
    Ok(object
        .iter()
        .map(|(k, v)| {
            let text = match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            (k.clone(), text)
        })
        .collect())
}

impl Config {
    /// Read the process environment (and the file it names).
    pub fn load() -> Result<Self, String> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Settings from a lookup function (the environment, in tests a map).
    pub fn from_lookup(env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let nonblank = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
        let file = match nonblank(env("PLAYER_CONFIG_FILE")) {
            Some(path) => read_file(path.trim())?,
            None => HashMap::new(),
        };
        let get = |name: &str| nonblank(env(name)).or_else(|| nonblank(file.get(name).cloned()));

        let port = |name: &str, default: u16| -> Result<u16, String> {
            match get(name) {
                None => Ok(default),
                Some(v) => match v.trim().parse::<u16>() {
                    Ok(p) if p > 0 => Ok(p),
                    _ => Err(format!("{name}: {v:?} is not a port (1 to 65535)")),
                },
            }
        };
        let boolean = |name: &str, default: bool| -> Result<bool, String> {
            match get(name).map(|v| v.trim().to_ascii_lowercase()) {
                None => Ok(default),
                Some(v) if ["1", "true", "yes", "on"].contains(&v.as_str()) => Ok(true),
                Some(v) if ["0", "false", "no", "off"].contains(&v.as_str()) => Ok(false),
                Some(v) => Err(format!("{name}: {v:?} is not a boolean")),
            }
        };
        let number = |name: &str, default: u64| -> Result<u64, String> {
            match get(name) {
                None => Ok(default),
                Some(v) => v
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("{name}: {v:?} is not a positive number")),
            }
        };

        let host_id = get("HOST_ID")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(hostname);
        let nmos_seed =
            get("NMOS_SEED").map_or_else(|| format!("{host_id}-player"), |s| s.trim().to_string());
        let nmos_label = get("NMOS_LABEL").unwrap_or_else(|| host_id.clone());

        // The NMOS settings are checked by the NMOS crate with the same lookup.
        let mut nmos = mxl_nmos::Settings::new(nmos_label.clone(), DEFAULT_NMOS_PORT);
        nmos.apply_vars(|name| get(name))
            .map_err(|e| e.to_string())?;
        let nmos_port = port("NMOS_PORT", DEFAULT_NMOS_PORT)?;

        let scan_path =
            PathBuf::from(get("MXL_DOMAIN_SCAN_PATH").unwrap_or_else(|| "/Volumes/mxl".into()));
        let output_domain_id = match get("MXL_OUTPUT_DOMAIN_ID") {
            Some(v) => Uuid::parse_str(v.trim())
                .map_err(|_| format!("MXL_OUTPUT_DOMAIN_ID: {v:?} is not a UUID"))?,
            None => mxl_nmos::ids::derive_id(&nmos_seed, "mxl-output-domain"),
        };
        let output_domain_dir = match get("MXL_OUTPUT_DOMAIN_DIR") {
            Some(v) => PathBuf::from(v.trim()),
            None => scan_path.join(format!(
                "player-{}",
                &output_domain_id.simple().to_string()[..8]
            )),
        };
        if !domain::is_child_of(&output_domain_dir, &scan_path) {
            return Err(format!(
                "MXL_OUTPUT_DOMAIN_DIR {} must be a directory directly below MXL_DOMAIN_SCAN_PATH {}",
                output_domain_dir.display(),
                scan_path.display()
            ));
        }
        let rt_priority = match get("PLAYER_RT_PRIORITY") {
            None => None,
            Some(v) => match v.trim().parse::<u8>() {
                Ok(p) if (1..=49).contains(&p) => Some(p),
                _ => return Err(format!("PLAYER_RT_PRIORITY: {v:?} is not 1 to 49")),
            },
        };
        // Name and default are proposed (the specification says `TODO_`): see the plan, open decision O1.
        let preload_reserve_mb = match get("PRELOAD_RESERVE_MB") {
            None => DEFAULT_PRELOAD_RESERVE_MB,
            Some(v) => v.trim().parse::<u64>().map_err(|_| {
                format!("PRELOAD_RESERVE_MB: {v:?} is not a number of MiB (0 or more)")
            })?,
        };
        let players = match (get("PLAYERS_JSON"), get("PLAYERS_FILE")) {
            (Some(json), _) => {
                crate::seed::parse(&json).map_err(|e| format!("PLAYERS_JSON: {e}"))?
            }
            (None, Some(path)) => {
                let text = std::fs::read_to_string(path.trim())
                    .map_err(|e| format!("PLAYERS_FILE {}: {e}", path.trim()))?;
                crate::seed::parse(&text).map_err(|e| format!("PLAYERS_FILE: {e}"))?
            }
            (None, None) => Vec::new(),
        };
        let widget_frame_ancestors = get("WIDGET_FRAME_ANCESTORS")
            .map_or_else(|| "'self'".to_string(), |s| s.trim().to_string());
        if widget_frame_ancestors
            .chars()
            .any(|c| c == ';' || c == ',' || c.is_control())
        {
            return Err("WIDGET_FRAME_ANCESTORS: only space-separated origins are allowed".into());
        }

        let preview_publish_url =
            get("PREVIEW_PUBLISH_URL").map(|s| s.trim().trim_end_matches('/').to_string());
        if preview_publish_url
            .as_ref()
            .is_some_and(|u| !u.starts_with("rtsp://"))
        {
            return Err("PREVIEW_PUBLISH_URL: must start with rtsp://".into());
        }
        let preview_whep_url =
            get("PREVIEW_WHEP_URL").map(|s| s.trim().trim_end_matches('/').to_string());
        if preview_whep_url
            .as_ref()
            .is_some_and(|u| !(u.starts_with("http://") || u.starts_with("https://")))
        {
            return Err("PREVIEW_WHEP_URL: must start with http:// or https://".into());
        }
        let preview_path_prefix = get("PREVIEW_PATH_PREFIX").map_or_else(
            || "mxl-audio-player".to_string(),
            |s| s.trim().trim_matches('/').to_string(),
        );
        if preview_path_prefix.is_empty()
            || !preview_path_prefix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-./_".contains(&b))
        {
            return Err("PREVIEW_PATH_PREFIX: use a-z 0-9 - . _ /".into());
        }
        let max_preview_streams = number("MAX_PREVIEW_STREAMS", 8)? as usize;
        let config = Self {
            preview_publish_url,
            preview_path_prefix,
            preview_whep_url,
            mediamtx_api_url: get("MEDIAMTX_API_URL")
                .map(|s| s.trim().trim_end_matches('/').to_string()),
            mediamtx_rtsp_port: port("MEDIAMTX_RTSP_PORT", 8964)?,
            mediamtx_whep_port: port("MEDIAMTX_WHEP_PORT", 8609)?,
            mediamtx_ice_udp_port: port("MEDIAMTX_ICE_UDP_PORT", 8209)?,
            mediamtx_bin: get("MEDIAMTX_BIN").unwrap_or_else(|| "mediamtx".into()),
            max_preview_streams,
            players,
            state_dir: PathBuf::from(get("STATE_DIR").unwrap_or_else(|| "/config".into())),
            library_dir: PathBuf::from(
                get("LIBRARY_DIR").unwrap_or_else(|| "/data/library".into()),
            ),
            web_port: port("WEB_PORT", DEFAULT_WEB_PORT)?,
            nmos_port,
            nmos_label,
            nmos_tags: nmos.tags.clone(),
            nmos_host: nmos.host,
            rtpmidi_port: if boolean("RTPMIDI_ENABLED", false)? {
                let p = port("RTPMIDI_PORT", 5004)?;
                if p == u16::MAX {
                    return Err("RTPMIDI_PORT: the data port (port + 1) must exist".into());
                }
                Some(p)
            } else {
                None
            },
            osc_port: if boolean("OSC_ENABLED", false)? {
                Some(port("OSC_PORT", 8000)?)
            } else {
                None
            },
            control_input_bind: match get("CONTROL_INPUT_BIND") {
                None => Ipv4Addr::UNSPECIFIED,
                Some(v) => v
                    .trim()
                    .parse()
                    .map_err(|_| format!("CONTROL_INPUT_BIND: {v:?} is not an IPv4 address"))?,
            },
            nmos_registry: nmos.registry.clone(),
            nmos_query: nmos.query.clone(),
            nmos_dns_sd: nmos.dns_sd,
            scan_path,
            output_domain_dir,
            output_domain_id,
            history_ns: number("MXL_HISTORY_DURATION_NS", 200_000_000)?,
            cleanup_on_exit: boolean("MXL_CLEANUP_ON_EXIT", false)?,
            shutdown_timeout: Duration::from_secs(number("SHUTDOWN_TIMEOUT_S", 10)?),
            rt_priority,
            preload_reserve_mb,
            api_token: get("API_TOKEN").map(|s| s.trim().to_string()),
            widget_frame_ancestors,
            nmos_seed,
            host_id,
        };
        Ok(config)
    }

    /// The settings of the NMOS node.
    pub fn nmos_settings(&self) -> mxl_nmos::Settings {
        let mut s = mxl_nmos::Settings::new(self.nmos_label.clone(), self.nmos_port);
        s.description = "MXL audio player".into();
        s.seed = Some(self.nmos_seed.clone());
        s.tags = self.nmos_tags.clone();
        s.host = self.nmos_host;
        s.registry = self.nmos_registry.clone();
        s.query = self.nmos_query.clone();
        s.dns_sd = self.nmos_dns_sd;
        s.service_name_prefix = "mxl-audio-player".into();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config, String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(move |n| map.get(n).cloned())
    }

    #[test]
    fn defaults() {
        let c = cfg(&[("HOST_ID", "box")]).unwrap();
        assert_eq!(c.web_port, 8200);
        assert_eq!(c.nmos_port, 3352);
        assert_eq!(c.nmos_seed, "box-player");
        assert_eq!(c.nmos_label, "box");
        assert_eq!(c.state_dir, PathBuf::from("/config"));
        assert_eq!(c.library_dir, PathBuf::from("/data/library"));
        assert_eq!(c.history_ns, 200_000_000);
        assert_eq!(c.shutdown_timeout, Duration::from_secs(10));
        assert!(c.rt_priority.is_none() && c.api_token.is_none() && !c.cleanup_on_exit);
        assert_eq!(c.widget_frame_ancestors, "'self'");
        assert_eq!(c.preload_reserve_mb, 512);
        let name = c
            .output_domain_dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert!(name.starts_with("player-") && name.len() == "player-".len() + 8);
        assert_eq!(c.output_domain_dir.parent().unwrap(), c.scan_path);
    }

    #[test]
    fn the_control_inputs_are_off_by_default_and_configurable() {
        let c = cfg(&[]).unwrap();
        assert_eq!((c.rtpmidi_port, c.osc_port), (None, None));
        assert_eq!(c.control_input_bind, Ipv4Addr::UNSPECIFIED);
        let c = cfg(&[("RTPMIDI_ENABLED", "true"), ("OSC_ENABLED", "1")]).unwrap();
        assert_eq!((c.rtpmidi_port, c.osc_port), (Some(5004), Some(8000)));
        let c = cfg(&[
            ("RTPMIDI_ENABLED", "yes"),
            ("RTPMIDI_PORT", "6000"),
            ("OSC_PORT", "9000"),
            ("CONTROL_INPUT_BIND", "192.0.2.10"),
        ])
        .unwrap();
        // a port alone does not switch the input on
        assert_eq!((c.rtpmidi_port, c.osc_port), (Some(6000), None));
        assert_eq!(c.control_input_bind, Ipv4Addr::new(192, 0, 2, 10));
        assert!(cfg(&[("CONTROL_INPUT_BIND", "nonsense")]).is_err());
        assert!(cfg(&[("RTPMIDI_ENABLED", "true"), ("RTPMIDI_PORT", "65535")]).is_err());
        assert!(cfg(&[("OSC_ENABLED", "maybe")]).is_err());
    }

    #[test]
    fn invalid_values_are_errors() {
        for (k, v) in [
            ("WEB_PORT", "0"),
            ("WEB_PORT", "70000"),
            ("NMOS_PORT", "abc"),
            ("PLAYER_RT_PRIORITY", "50"),
            ("PLAYER_RT_PRIORITY", "0"),
            ("MXL_CLEANUP_ON_EXIT", "maybe"),
            ("MXL_HISTORY_DURATION_NS", "0"),
            ("MXL_OUTPUT_DOMAIN_ID", "not-a-uuid"),
            ("WIDGET_FRAME_ANCESTORS", "https://a.example; script-src *"),
            ("NMOS_HOST_ADDRESS", "127.0.0.1"),
            ("NMOS_TAGS", "[1]"),
            ("PRELOAD_RESERVE_MB", "-1"),
            ("PRELOAD_RESERVE_MB", "lots"),
        ] {
            assert!(cfg(&[(k, v)]).is_err(), "{k}={v} must be rejected");
        }
    }

    #[test]
    fn output_domain_must_be_below_the_scan_path() {
        let e = cfg(&[
            ("MXL_DOMAIN_SCAN_PATH", "/Volumes/mxl"),
            ("MXL_OUTPUT_DOMAIN_DIR", "/tmp/x"),
        ])
        .unwrap_err();
        assert!(e.contains("directly below"));
        assert!(cfg(&[
            ("MXL_DOMAIN_SCAN_PATH", "/Volumes/mxl"),
            ("MXL_OUTPUT_DOMAIN_DIR", "/Volumes/mxl/own")
        ])
        .is_ok());
    }

    #[test]
    fn file_is_below_the_environment_and_above_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.json");
        std::fs::write(
            &file,
            r#"{"WEB_PORT": 9000, "NMOS_PORT": 9100, "NMOS_TAGS": {"production": ["a"]}, "MXL_CLEANUP_ON_EXIT": true}"#,
        )
        .unwrap();
        let c = cfg(&[
            ("PLAYER_CONFIG_FILE", file.to_str().unwrap()),
            ("NMOS_PORT", "9200"),
        ])
        .unwrap();
        assert_eq!(c.web_port, 9000);
        assert_eq!(c.nmos_port, 9200);
        assert!(c.cleanup_on_exit);
        assert_eq!(c.nmos_tags["production"], vec!["a".to_string()]);
        assert!(cfg(&[("PLAYER_CONFIG_FILE", "/nonexistent/x.json")]).is_err());
    }

    #[test]
    fn the_platform_players_come_from_env_a_players_file_or_the_config_file() {
        assert!(cfg(&[]).unwrap().players.is_empty());
        let json = r#"[{"id":"p1","name":"Player 1","kind":"cuelist","outputs":["5.1","stereo"]}]"#;
        let c = cfg(&[("PLAYERS_JSON", json)]).unwrap();
        assert_eq!(c.players.len(), 1);
        assert_eq!(c.players[0].outputs, ["5.1", "stereo"]);
        let e = cfg(&[("PLAYERS_JSON", r#"[{"id":"P","name":"x"}]"#)]).unwrap_err();
        assert!(
            e.starts_with("PLAYERS_JSON:") && e.contains("player id"),
            "{e}"
        );
        // a file, for example a ConfigMap
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("players.json");
        std::fs::write(&file, json).unwrap();
        let f = file.to_str().unwrap();
        assert_eq!(cfg(&[("PLAYERS_FILE", f)]).unwrap().players.len(), 1);
        assert!(cfg(&[("PLAYERS_FILE", "/nonexistent/p.json")]).is_err());
        // the variable wins over the file
        let c = cfg(&[("PLAYERS_FILE", f), ("PLAYERS_JSON", "[]")]).unwrap();
        assert!(c.players.is_empty());
        // the settings file may carry it as a list
        let conf = dir.path().join("c.json");
        std::fs::write(
            &conf,
            r#"{"PLAYERS_JSON":[{"id":"cw","name":"Cartwall","kind":"cartwall"}]}"#,
        )
        .unwrap();
        let c = cfg(&[("PLAYER_CONFIG_FILE", conf.to_str().unwrap())]).unwrap();
        assert_eq!(c.players[0].kind, crate::session::PlayerKind::Cartwall);
    }

    #[test]
    fn the_preload_reserve_comes_from_env_or_file() {
        assert_eq!(
            cfg(&[("PRELOAD_RESERVE_MB", "0")])
                .unwrap()
                .preload_reserve_mb,
            0
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("c.json");
        std::fs::write(&file, r#"{"PRELOAD_RESERVE_MB": 1024}"#).unwrap();
        let f = file.to_str().unwrap();
        assert_eq!(
            cfg(&[("PLAYER_CONFIG_FILE", f)])
                .unwrap()
                .preload_reserve_mb,
            1024
        );
        let c = cfg(&[("PLAYER_CONFIG_FILE", f), ("PRELOAD_RESERVE_MB", "256")]).unwrap();
        assert_eq!(c.preload_reserve_mb, 256);
    }

    #[test]
    fn the_token_is_never_printed() {
        let c = cfg(&[("API_TOKEN", "s3cret-value")]).unwrap();
        assert_eq!(c.api_token.as_deref(), Some("s3cret-value"));
        assert!(!format!("{c:?}").contains("s3cret-value"));
    }
}
