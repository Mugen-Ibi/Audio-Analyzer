//! Local-only decoding. Decode a selected pair at the source rate, without
//! downmixing unrelated channels or using a shell / external media player.

mod edits;

use std::{fs::File, path::Path};

use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    common::Limit,
    formats::{
        FormatOptions, TrackType,
        probe::Hint,
        well_known::{
            FORMAT_ID_AIFF, FORMAT_ID_CAF, FORMAT_ID_FLAC, FORMAT_ID_ISOMP4, FORMAT_ID_WAVE,
        },
    },
    io::MediaSourceStream,
    meta::MetadataOptions,
};

use crate::{Clip, Error, Format, Frame, MAX_FRAMES, Result, Route};

pub const EXTENSIONS: &[&str] = &[
    "wav", "wave", "flac", "mp3", "ogg", "oga", "m4a", "mp4", "aif", "aiff", "aifc", "caf",
];

#[derive(Debug, Clone)]
pub struct Decoded {
    pub clip: Clip,
    pub source_channels: usize,
    pub route: Route,
}

/// The progress function receives a fraction (0 for an unknown length).
/// Return false to abandon the work at the next packet boundary.
pub fn open(
    path: &Path,
    route: Option<Route>,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Decoded> {
    if !progress(0.) {
        return Err(Error::Cancelled);
    }
    if !path.metadata()?.is_file() {
        return Err(Error::Decode("please choose a regular audio file".into()));
    }
    let file = File::open(path)?;
    // This clone shares the cursor. Read edits only after dropping the demuxer.
    let stream = MediaSourceStream::new(Box::new(file.try_clone()?), Default::default());
    let mut file = file;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    let meta = MetadataOptions::default()
        .limit_tag_bytes(Limit::Maximum(64 * 1024))
        .limit_visual_bytes(Limit::Maximum(0));
    let mut reader = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), meta)
        .map_err(decode_error)?;
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or_else(|| Error::Decode("no audio track found".into()))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| Error::Decode("missing audio codec information".into()))?;
    let track_id = track.id;
    let container = reader.format_info().format;
    let apply_edit =
        container == FORMAT_ID_ISOMP4 && track.delay.is_none() && track.padding.is_none();
    let expected = track.num_frames.filter(|n| *n > 0);
    // These headers declare a frame count, unlike a duration estimate
    // derived from an MP3 bitrate. Some readers end cleanly at a short
    // read; treating that prefix as a complete take alters every metric.
    let declared = expected.filter(|_| {
        matches!(
            container,
            FORMAT_ID_WAVE | FORMAT_ID_AIFF | FORMAT_ID_FLAC | FORMAT_ID_CAF
        )
    });
    if declared.is_some_and(|n| n > MAX_FRAMES as u64) {
        return Err(Error::TooLong);
    }
    if let Some(rate) = params.sample_rate {
        Format::new(rate, false)?;
    }
    let channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(1);
    // Some codecs allocate packet buffers from the container header.
    if channels > 128
        || params
            .max_frames_per_packet
            .is_some_and(|n| n.saturating_mul(channels as u64) > 4_194_304)
    {
        return Err(Error::Decode(
            "oversized audio packet or channel count".into(),
        ));
    }
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(decode_error)?;
    let mut format = None;
    let mut samples: Vec<f32> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    while let Some(packet) = reader.next_packet().map_err(decode_error)? {
        if !progress(expected.map_or(0., |n| (frames.len() as f32 / n as f32).min(1.))) {
            return Err(Error::Cancelled);
        }
        while !reader.metadata().is_latest() {
            reader.metadata().pop();
        }
        if packet.track_id != track_id {
            continue;
        }
        let buf = decoder.decode(&packet).map_err(decode_error)?;
        let channels = buf.spec().channels().count();
        let rate = buf.spec().rate();
        if channels > 128 || buf.samples_interleaved() > 4_194_304 {
            return Err(Error::Decode("oversized decoded packet".into()));
        }
        let pair = match route {
            Some(r) => r.validate(channels)?,
            None => Route::first(channels)?,
        };
        let spec = (pair.format(rate)?, channels, pair);
        if *format.get_or_insert(spec) != spec {
            return Err(Error::Decode("audio format changed mid-stream".into()));
        }
        if buf.frames() > MAX_FRAMES - frames.len() {
            return Err(Error::TooLong);
        }
        samples.resize(buf.samples_interleaved(), 0.);
        buf.copy_to_slice_interleaved(&mut samples);
        frames
            .try_reserve(buf.frames())
            .map_err(|_| Error::Memory)?;
        frames.extend(samples.chunks_exact(channels).map(|s| pair.pair(s)));
    }
    let (format, source_channels, route) = format.ok_or(Error::Empty)?;
    if let Some(n) = declared
        && frames.len() as u64 != n
    {
        return Err(Error::Decode(format!(
            "incomplete audio: expected {n} frames, decoded {}",
            frames.len()
        )));
    }
    drop(reader);
    if apply_edit
        && let Some(play) = edits::presentation(&mut file, track_id, format.rate(), frames.len())
    {
        frames.truncate(play.end);
        frames.drain(..play.start);
    }
    if !progress(1.) {
        return Err(Error::Cancelled);
    }
    Ok(Decoded {
        clip: Clip::new(format, frames)?,
        source_channels,
        route,
    })
}

fn decode_error(e: symphonia::core::errors::Error) -> Error {
    Error::Decode(e.to_string())
}
