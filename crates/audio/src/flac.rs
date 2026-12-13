//! FLAC recordings: how a game ships its recorded sounds (lossless, about half a WAV's size),
//! decoded in bounded steps ([`Decoding`]) so a game can spread the work over frames, and
//! (the `flac-encode` feature, for packing tools) encoded from 16-bit PCM ([`encode`]).
//!
//! Decoding gives exactly the samples a WAV of the same recording gives ([`crate::wav::decode`]):
//! each 16-bit sample over 32768.

use std::io::Cursor;

use claxon::frame::FrameReader;

use crate::mixer::Pcm;

/// A FLAC file being decoded, block by block.
pub struct Decoding {
    frames: FrameReader<Cursor<Vec<u8>>>,
    channels: u8,
    rate: f32,
    data: Vec<f32>,
    buffer: Vec<i32>,
    done: bool,
    error: Option<String>,
}

impl Decoding {
    /// Read the file's header (16-bit, mono or stereo); its samples come with [`Decoding::step`].
    pub fn new(bytes: Vec<u8>) -> Result<Decoding, String> {
        let info = claxon::FlacReader::new(Cursor::new(&bytes[..])).map_err(|e| format!("FLAC: {e}"))?.streaminfo();
        let start = frames_start(&bytes)?;
        if info.bits_per_sample != 16 || !(1..=2).contains(&info.channels) || info.sample_rate == 0 {
            return Err(format!(
                "FLAC: {}-bit, {} channels: only 16-bit, mono or stereo",
                info.bits_per_sample, info.channels
            ));
        }
        let frames = info.samples.unwrap_or(0) as usize;
        let channels = info.channels as u8;
        let mut input = Cursor::new(bytes);
        input.set_position(start as u64);
        Ok(Decoding {
            frames: FrameReader::new(input),
            channels,
            rate: info.sample_rate as f32,
            data: Vec::with_capacity(frames * channels as usize),
            buffer: Vec::new(),
            done: false,
            error: None,
        })
    }

    /// Decode at least `frames` more frames (whole blocks), unless the file ends first; whether
    /// it has.
    pub fn step(&mut self, frames: usize) -> bool {
        let mut made = 0;
        while !self.done && made <= frames {
            match self.frames.read_next_or_eof(std::mem::take(&mut self.buffer)) {
                Ok(Some(block)) => {
                    let (n, channels) = (block.duration(), block.channels());
                    for i in 0..n {
                        for c in 0..channels {
                            self.data.push(block.sample(c, i) as f32 / 32768.0);
                        }
                    }
                    made += n as usize;
                    self.buffer = block.into_buffer();
                }
                Ok(None) => self.done = true,
                // It ends there: `finish` says why.
                Err(e) => {
                    self.error = Some(format!("FLAC: {e}"));
                    self.done = true;
                }
            }
        }
        self.done
    }

    /// The whole sound (decoding what is left), or why the file is broken.
    pub fn finish(mut self) -> Result<Pcm, String> {
        if let Some(error) = self.error {
            return Err(error);
        }
        while !self.done {
            match self.frames.read_next_or_eof(std::mem::take(&mut self.buffer)) {
                Ok(Some(block)) => {
                    for i in 0..block.duration() {
                        for c in 0..block.channels() {
                            self.data.push(block.sample(c, i) as f32 / 32768.0);
                        }
                    }
                    self.buffer = block.into_buffer();
                }
                Ok(None) => self.done = true,
                Err(e) => return Err(format!("FLAC: {e}")),
            }
        }
        Ok(Pcm { channels: self.channels, rate: self.rate, data: self.data })
    }
}

/// Where a FLAC file's audio frames start: after its marker and metadata blocks.
fn frames_start(bytes: &[u8]) -> Result<usize, String> {
    if bytes.get(..4) != Some(b"fLaC") {
        return Err("not a FLAC file".into());
    }
    let mut at = 4;
    loop {
        let head = bytes.get(at..at + 4).ok_or("FLAC: its metadata runs past the end")?;
        at += 4 + (usize::from(head[1]) << 16 | usize::from(head[2]) << 8 | usize::from(head[3]));
        if head[0] & 0x80 != 0 {
            return Ok(at);
        }
    }
}

/// A whole FLAC file's sound.
pub fn decode(bytes: Vec<u8>) -> Result<Pcm, String> {
    Decoding::new(bytes)?.finish()
}

/// A FLAC file's 16-bit samples, interleaved, as they were encoded (for checking it is lossless).
pub fn samples(bytes: &[u8]) -> Result<(u8, u32, Vec<i16>), String> {
    let mut reader = claxon::FlacReader::new(Cursor::new(bytes)).map_err(|e| format!("FLAC: {e}"))?;
    let info = reader.streaminfo();
    let samples = reader
        .samples()
        .map(|s| s.map(|s| s as i16).map_err(|e| format!("FLAC: {e}")))
        .collect::<Result<Vec<i16>, String>>()?;
    Ok((info.channels as u8, info.sample_rate, samples))
}

/// 16-bit samples, `channels` interleaved, at `rate`, as a FLAC file (lossless).
#[cfg(feature = "flac-encode")]
pub fn encode(samples: &[i16], channels: u8, rate: u32) -> Result<Vec<u8>, String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("FLAC: {e:?}"))?;
    let wide: Vec<i32> = samples.iter().map(|&s| i32::from(s)).collect();
    let source = flacenc::source::MemSource::from_samples(&wide, channels as usize, 16, rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| format!("FLAC: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC: {e:?}"))?;
    Ok(sink.as_slice().to_vec())
}
