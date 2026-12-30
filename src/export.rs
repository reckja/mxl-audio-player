//! Render one layer of a cue to a WAV file (the export of the waveform editor).
//!
//! The layer is played offline: the played range `in_frame..out_frame`, its own fades with their
//! curve, the gain envelope and the layer level, with the same gain function as the audio thread
//! (`engine::shape_gain`). The channels are those of the layer (`channels`, else all of the
//! file). No routing, no pan: those belong to an output. The rate is that of the player,
//! 48 kHz (files with another rate were converted when they were loaded). Never runs on the audio
//! thread.

use std::path::Path;

use crate::model::{Clip, LayerSpec};

/// Largest WAV file the writer produces (the RIFF size field has 32 bits; RF64 is not written).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024 - 1024 * 1024;

/// Sample format of the exported file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// 24-bit integer PCM.
    #[default]
    Pcm24,
    /// 32-bit float.
    F32,
}

impl Format {
    pub fn bytes(self) -> u64 {
        match self {
            Self::Pcm24 => 3,
            Self::F32 => 4,
        }
    }
}

/// Size of the WAV data the layer would produce, in bytes.
pub fn data_bytes(layer: &LayerSpec, format: Format) -> u64 {
    layer.len() as u64 * layer.width() as u64 * format.bytes()
}

/// Refuse a result a WAV file cannot hold.
pub fn check_size(bytes: u64) -> Result<(), String> {
    if bytes > MAX_BYTES {
        Err("the result would be larger than 4 GiB, which a WAV file cannot hold: cut the range shorter".into())
    } else {
        Ok(())
    }
}

/// Write the layer as a WAV file at `path`.
pub fn write_wav(layer: &LayerSpec, format: Format, path: &Path) -> Result<(), String> {
    write_wav_from(layer, format, path, |sink| {
        sink(&layer.clip.data);
        Ok(())
    })
}

/// Like [`write_wav`], but the samples of the file come from `source` in pieces (whole frames,
/// from the start of the file; `false` = enough): the clip of the layer only says how many
/// channels and frames there are, so a file that is not in memory need not be loaded.
pub fn write_wav_from(
    layer: &LayerSpec,
    format: Format,
    path: &Path,
    source: impl FnOnce(&mut dyn FnMut(&[f32]) -> bool) -> Result<(), String>,
) -> Result<(), String> {
    let width = layer.width();
    if width == 0 || layer.is_empty() {
        return Err("nothing to export: the played range is empty".into());
    }
    check_size(data_bytes(layer, format))?;
    let spec = hound::WavSpec {
        channels: width as u16,
        sample_rate: 48_000,
        bits_per_sample: if format == Format::Pcm24 { 24 } else { 32 },
        sample_format: if format == Format::Pcm24 {
            hound::SampleFormat::Int
        } else {
            hound::SampleFormat::Float
        },
    };
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut w =
        hound::WavWriter::new(std::io::BufWriter::new(file), spec).map_err(|e| e.to_string())?;
    let len = layer.len() as i64;
    let file_channels = layer.clip.channels;
    let mut at = 0i64; // frame of the file
    let mut failed: Option<String> = None;
    let end = layer.in_frame as i64 + len;
    source(&mut |data: &[f32]| {
        let frames = (data.len() / file_channels) as i64;
        let first = (layer.in_frame as i64).clamp(at, at + frames);
        let last = end.clamp(at, at + frames);
        for f in first..last {
            let off = f - layer.in_frame as i64;
            let g = layer.gain * crate::engine::shape_gain(layer, len, off);
            let base = (f - at) as usize * file_channels;
            for k in 0..width {
                let ch = layer.channels.as_ref().map_or(k, |c| usize::from(c[k]));
                let v = data[base + ch] * g;
                let r = match format {
                    Format::F32 => w.write_sample(v),
                    Format::Pcm24 => {
                        w.write_sample((v.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32)
                    }
                };
                if let Err(e) = r {
                    failed = Some(e.to_string());
                    return false;
                }
            }
        }
        at += frames;
        at < end
    })?;
    if let Some(e) = failed {
        return Err(e);
    }
    w.finalize().map_err(|e| e.to_string())
}

/// A layer that plays the whole clip.
pub fn layer(clip: std::sync::Arc<Clip>) -> LayerSpec {
    LayerSpec::new(clip, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Curve;
    use std::sync::Arc;

    fn clip(ch: usize, frames: usize) -> Arc<Clip> {
        let mut d = Vec::new();
        for _ in 0..frames {
            for c in 0..ch {
                d.push(0.5 + 0.01 * c as f32);
            }
        }
        Arc::new(Clip::new(ch, d).unwrap())
    }

    fn read(path: &Path) -> (hound::WavSpec, Vec<f32>) {
        let mut r = hound::WavReader::open(path).unwrap();
        let spec = r.spec();
        let v = if spec.sample_format == hound::SampleFormat::Float {
            r.samples::<f32>().map(|s| s.unwrap()).collect()
        } else {
            r.samples::<i32>()
                .map(|s| s.unwrap() as f32 / 8_388_608.0)
                .collect()
        };
        (spec, v)
    }

    #[test]
    fn the_range_the_fades_and_the_level_are_rendered_like_the_engine_plays_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = layer(clip(1, 100));
        l.in_frame = 10;
        l.out_frame = 60;
        l.gain = 0.5;
        l.fade_in = 8;
        l.fade_out = 8;
        l.curve = Curve::Linear;
        let p = dir.path().join("a.wav");
        write_wav(&l, Format::F32, &p).unwrap();
        let (spec, v) = read(&p);
        assert_eq!(
            (spec.channels, spec.sample_rate, spec.bits_per_sample),
            (1, 48_000, 32)
        );
        assert_eq!(v.len(), 50);
        for (off, s) in v.iter().enumerate() {
            let want = 0.5 * 0.5 * crate::engine::shape_gain(&l, 50, off as i64);
            assert!((s - want).abs() < 1e-6, "{off}: {s} vs {want}");
        }
        assert!(v[0] < 0.1 && (v[25] - 0.25).abs() < 1e-6 && v[49] < 0.1);
    }

    #[test]
    fn a_gain_envelope_is_applied() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = layer(clip(1, 100));
        l.env = vec![(0, 0.0), (99, -100.0)];
        let p = dir.path().join("e.wav");
        write_wav(&l, Format::F32, &p).unwrap();
        let (_, v) = read(&p);
        assert!((v[0] - 0.5).abs() < 1e-6);
        assert!(v[99] < 1e-4, "{}", v[99]);
        assert!(v[50] < v[10]);
    }

    #[test]
    fn channels_are_chosen_and_may_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = layer(clip(3, 20));
        l.channels = Some(vec![2, 0, 0]);
        let p = dir.path().join("c.wav");
        write_wav(&l, Format::Pcm24, &p).unwrap();
        let (spec, v) = read(&p);
        assert_eq!((spec.channels, spec.bits_per_sample), (3, 24));
        assert_eq!(v.len(), 60);
        assert!(
            (v[0] - 0.52).abs() < 1e-6 && (v[1] - 0.5).abs() < 1e-6 && (v[2] - 0.5).abs() < 1e-6
        );
    }

    #[test]
    fn it_decodes_with_the_players_own_decoder_and_clips_at_full_scale() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = layer(clip(2, 48));
        l.gain = 4.0;
        let p = dir.path().join("d.wav");
        write_wav(&l, Format::Pcm24, &p).unwrap();
        let (ch, data) = crate::decode::decode(&p).unwrap();
        assert_eq!((ch, data.len()), (2, 96));
        assert!(data.iter().all(|s| (*s - 1.0).abs() < 1e-5));
    }

    #[test]
    fn an_empty_range_and_a_result_over_4_gib_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut l = layer(clip(1, 10));
        l.in_frame = 5;
        l.out_frame = 5;
        assert!(write_wav(&l, Format::F32, &dir.path().join("x.wav")).is_err());
        assert!(check_size(MAX_BYTES).is_ok());
        assert!(check_size(MAX_BYTES + 1).is_err());
        let l = layer(clip(2, 10));
        assert_eq!(data_bytes(&l, Format::F32), 10 * 2 * 4);
    }
}
