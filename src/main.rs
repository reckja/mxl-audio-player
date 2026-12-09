//! MXL Audio Player: placeholder entry point.
//!
//! The real engine, NMOS node and web server follow in steps 1 to 4 of
//! SPECIFICATION.md. This stub only exists so that CI and the release
//! workflow have something to build.

fn main() {
    println!(
        "mxl-audio-player {} (scaffold, no functionality yet)",
        env!("CARGO_PKG_VERSION")
    );
}
