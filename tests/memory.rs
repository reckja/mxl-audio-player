//! The memory that decoding and analysing a long file with many channels needs: a file that fits in
//! the container must not kill it when its waveform is opened.
//!
//! This file has its own allocator that counts, so it holds a single test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use mxl_audio_player::{analysis, bpm, channels, decode, export, model::Clip};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(n: usize) {
    let now = LIVE.fetch_add(n, SeqCst) + n;
    PEAK.fetch_max(now, SeqCst);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        add(l.size());
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), SeqCst);
        System.dealloc(p, l);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        // old and new block live side by side while the data is copied
        add(new);
        LIVE.fetch_sub(l.size(), SeqCst);
        System.realloc(p, l, new)
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Bytes that `f` needed at most, on top of what was there before.
fn peak_of<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = LIVE.load(SeqCst);
    PEAK.store(before, SeqCst);
    let r = f();
    (r, PEAK.load(SeqCst) - before)
}

const MB: usize = 1 << 20;

#[test]
fn a_long_eight_channel_file_costs_its_own_size_once_and_its_analysis_next_to_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eight.wav");
    let frames = 48_000 * 60;
    let spec = hound::WavSpec {
        channels: 8,
        sample_rate: 48_000,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for i in 0..i64::from(frames) * 8 {
        w.write_sample((i * 7919 % 2_000_003 - 1_000_000) as i32)
            .unwrap();
    }
    w.finalize().unwrap();
    let size = frames as usize * 8 * 4; // 88 MB decoded

    // from the disk: a fixed amount, whatever the length
    let info = decode::info(&path).unwrap();
    let ((stats, envelope), used) = peak_of(|| {
        let mut m = analysis::Meter::new(8);
        let mut e = analysis::EnvelopeStream::new(8, None, frames as usize, 0, usize::MAX, 1000);
        decode::stream(&path, &info, |s| {
            m.feed(s);
            e.feed(s);
            true
        })
        .unwrap();
        (m.finish(), e.finish())
    });
    assert!(used < 2 * MB, "waveform and loudness from the disk: {used}");
    let (_, used) = peak_of(|| {
        let mut o = bpm::Onsets::new(8);
        decode::stream(&path, &info, |s| o.feed(s)).unwrap();
        bpm::estimate_onsets(o)
    });
    assert!(used < 4 * MB, "tempo from the disk: {used}");
    let (r, used) = peak_of(|| {
        let mut s = channels::Scan::new(8, frames as usize);
        decode::stream(&path, &info, |x| {
            s.feed(x);
            true
        })
        .unwrap();
        s.finish()
    });
    println!("channel scan from the disk: {used} bytes");
    assert!(used < MB, "channel scan from the disk: {used}");
    assert_eq!(r.levels.len(), 8);

    // into memory: the samples once
    let (clip, used) = peak_of(|| Clip::from_file(&path).unwrap());
    assert!(used < size + 2 * MB, "decoding: {used} for {size}");

    // the loudness of a clip in memory needed four times the clip before
    let (same, used) = peak_of(|| analysis::analyze(&clip));
    assert!(used < MB, "loudness: {used}");
    assert_eq!(same, stats);
    assert_eq!(analysis::envelope(&clip, 0, usize::MAX, 1000), envelope);
    let layer = export::layer(std::sync::Arc::new(clip));
    let out = dir.path().join("out.wav");
    let (r, used) = peak_of(|| export::write_wav(&layer, export::Format::Pcm24, &out));
    r.unwrap();
    assert!(used < MB, "export: {used}");
}
