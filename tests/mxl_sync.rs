//! Engine against real MXL flows: layers of one cue start at the same sample index
//! in every flow. Needs libmxl (see scripts/build-mxl.sh):
//!
//! ```sh
//! LD_LIBRARY_PATH=/opt/mxl/lib cargo test --test mxl_sync -- --ignored
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use mxl_audio_player::engine::{Command, Engine, EngineConfig, Output};
use mxl_audio_player::model::{Clip, Cue, LayerSpec};
use mxl_audio_player::mxlio::{self, domain, writer::WriterInstance};
use mxl_audio_player::timing;
use uuid::Uuid;

const COMMIT: usize = 240;

struct Flow {
    id: Uuid,
    channels: usize,
}

fn read_f32(bytes: (&[u8], &[u8])) -> Vec<f32> {
    let all: Vec<u8> = bytes.0.iter().chain(bytes.1).copied().collect();
    all.as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

#[test]
#[ignore = "needs libmxl; run with --ignored"]
fn layers_start_at_the_same_index_in_every_flow() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("player-test");
    let domain_id = Uuid::new_v5(&Uuid::NAMESPACE_URL, b"test/domain");
    domain::ensure_output_domain(&dir, domain_id, "Test", 200_000_000).unwrap();

    let api = mxlio::load().expect("libmxl.so.1 must be loadable (LD_LIBRARY_PATH)");
    let instance = Arc::new(WriterInstance::new(api.clone(), &dir).unwrap());
    let mut engine = Engine::start(EngineConfig {
        commit_samples: COMMIT,
        rt_priority: None,
        audio_cpus: Vec::new(),
    })
    .unwrap();

    // Three outputs of different formats: 5.1, stereo, mono.
    let formats = [("playback", 6usize), ("backing", 2), ("click", 1)];
    let mut flows = Vec::new();
    for (slot, (key, channels)) in formats.iter().enumerate() {
        let id = mxlio::output_flow_id("test", key);
        let def = mxlio::audio_flow_def(id, Uuid::new_v4(), Uuid::new_v4(), key, *channels);
        let writer = instance.create_samples_writer(&def, COMMIT as u32).unwrap();
        let output = Output::new(Box::new(writer), *channels, COMMIT).unwrap();
        engine
            .send(Command::SetOutput {
                slot,
                output: Some(Box::new(output)),
            })
            .unwrap();
        flows.push(Flow {
            id,
            channels: *channels,
        });
    }

    // One click per clip, at frame 100, in every channel.
    let click = |channels: usize| {
        let mut data = vec![0.0f32; channels * 4800];
        for c in 0..channels {
            data[100 * channels + c] = 0.5;
        }
        Arc::new(Clip::new(channels, data).unwrap())
    };
    let cue = Cue {
        layers: vec![
            LayerSpec::new(click(6), 0),
            LayerSpec::new(click(2), 1),
            LayerSpec::new(click(1), 2),
        ],
    };
    std::thread::sleep(Duration::from_millis(100));
    engine
        .send(Command::Play {
            id: 1,
            cue: Box::new(cue),
            start_pos: 0,
            opts: Default::default(),
            quant: None,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));

    // Read the last 200 ms back from every flow and find the click.
    let reader_instance = mxl::MxlInstance::new(api, &dir.display().to_string(), "").unwrap();
    let head = timing::index_at(timing::tai_ns()) - 2 * COMMIT as u64;
    let count = 7200usize;
    let mut found = Vec::new();
    for flow in &flows {
        let reader = reader_instance
            .create_flow_reader(&flow.id.to_string())
            .unwrap()
            .to_samples_reader()
            .unwrap();
        let data = reader
            .get_samples(head, count, Duration::from_secs(1))
            .unwrap();
        assert_eq!(data.num_of_channels(), flow.channels);
        for c in 0..flow.channels {
            let samples = read_f32(data.channel_data(c).unwrap());
            let hits: Vec<u64> = samples
                .iter()
                .enumerate()
                .filter(|(_, s)| **s != 0.0)
                .map(|(i, _)| head - count as u64 + 1 + i as u64)
                .collect();
            assert_eq!(hits.len(), 1, "flow {} channel {c}: {hits:?}", flow.id);
            found.push(hits[0]);
        }
    }
    assert!(
        found.windows(2).all(|w| w[0] == w[1]),
        "click indices differ between flows: {found:?}"
    );
    let _ = Instant::now();
    engine.shutdown();
}
