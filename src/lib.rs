//! Sonde's device-independent audio model, DSP and file I/O.
//!
//! Public APIs use **frames**, not interleaved samples. Regions are half-open
//! and relative to the beginning of the current clip. No operation plays sound
//! unless a caller explicitly starts an output stream in the devices module.
#![deny(unsafe_code, unsafe_op_in_unsafe_fn)]

pub mod analysis;
pub mod demo;
#[cfg(feature = "devices")]
pub mod device;
pub mod media;
pub mod report;
mod signal;

pub use signal::{Clip, Format, Frame, MAX_FRAMES, Route};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsupported sample rate {0} Hz (expected 8–384 kHz)")]
    Rate(u32),
    #[error("invalid channel selection for {0} channel(s)")]
    Channels(usize),
    #[error("this audio has no samples")]
    Empty,
    #[error("decoded audio exceeds the memory limit of 67,108,864 frames")]
    TooLong,
    #[error("cannot reserve memory for the decoded audio")]
    Memory,
    #[error("the selected range is empty or outside the clip")]
    Range,
    #[error("FFT size must be a power of two from 1024 to 32768")]
    FftSize,
    #[error("cancelled")]
    Cancelled,
    #[error("loudness meter: {0}")]
    Loudness(#[from] ebur128::Error),
    #[error("audio decoder: {0}")]
    Decode(String),
    #[error("audio device: {0}")]
    Device(String),
    #[error("invalid reference: {0}")]
    Reference(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
