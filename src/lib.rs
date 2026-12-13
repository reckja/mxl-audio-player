//! MXL Audio Player: engine core (step 1 of SPECIFICATION.md).
#![recursion_limit = "256"]

pub mod analysis;
pub mod api;
pub mod config;
pub mod config_io;
pub mod decode;
pub mod downmix;
pub mod engine;
pub mod ltc;
pub mod model;
pub mod mxlio;
pub mod outputs;
pub mod ownership;
pub mod pages;
pub mod panner;
pub mod preload;
pub mod preview;
pub mod resample;
pub mod routing;
pub mod rt;
pub mod server;
pub mod session;
pub mod state;
pub mod stream;
pub mod timing;
pub mod widgets;
