//! WAV files (16-bit PCM): stereo written ([`encode`]: what a headless client heard, for whoever
//! drives it to listen to or measure) and recordings read ([`decode`]: a game's recorded sounds).

use crate::mixer::Pcm;

/// `left` and `right` (the same length, -1..1) at `rate` frames a second, as a WAV file's bytes.
pub fn encode(left: &[f32], right: &[f32], rate: u32) -> Vec<u8> {
    let frames = left.len().min(right.len());
    let mut out = header(frames as u32, rate);
    out.extend_from_slice(&frames_of(&left[..frames], &right[..frames]));
    out
}

/// The 44 bytes a WAV file of `frames` stereo 16-bit frames at `rate` starts with (written again
/// with the final count when a file is written as it plays).
pub fn header(frames: u32, rate: u32) -> Vec<u8> {
    let data = frames.saturating_mul(4);
    let mut out = Vec::with_capacity(44);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&data.saturating_add(36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // channels
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes()); // bytes a second
    out.extend_from_slice(&4u16.to_le_bytes()); // bytes a frame
    out.extend_from_slice(&16u16.to_le_bytes()); // bits a sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    out
}

/// Stereo frames as 16-bit samples, interleaved.
pub fn frames_of(left: &[f32], right: &[f32]) -> Vec<u8> {
    let pcm = |s: f32| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes();
    let mut out = Vec::with_capacity(left.len() * 4);
    for (l, r) in left.iter().zip(right) {
        out.extend_from_slice(&pcm(*l));
        out.extend_from_slice(&pcm(*r));
    }
    out
}

/// A WAV file's sound: 16-bit PCM, one or two channels, at its own rate (chunks it does not need
/// are skipped).
pub fn decode(bytes: &[u8]) -> Result<Pcm, String> {
    let (channels, rate, samples) = samples(bytes)?;
    let data = samples.iter().map(|&s| s as f32 / 32768.0).collect();
    Ok(Pcm { channels, rate: rate as f32, data })
}

/// A WAV file's 16-bit samples as stored, interleaved: (channels, rate, samples).
pub fn samples(bytes: &[u8]) -> Result<(u8, u32, Vec<i16>), String> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut format: Option<(u16, u32)> = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let (id, size) = (&bytes[at..at + 4], u32_at(at + 4) as usize);
        let body = at + 8;
        let end = body.checked_add(size).filter(|e| *e <= bytes.len()).ok_or("a chunk runs past the end")?;
        match id {
            b"fmt " if size >= 16 => {
                let (kind, channels, rate, bits) =
                    (u16_at(body), u16_at(body + 2), u32_at(body + 4), u16_at(body + 14));
                if kind != 1 || bits != 16 || !(1..=2).contains(&channels) || rate == 0 {
                    return Err(format!(
                        "{bits}-bit, {channels} channels, format {kind}: only 16-bit PCM, mono or stereo"
                    ));
                }
                format = Some((channels, rate));
            }
            b"data" => {
                let (channels, rate) = format.ok_or("its data comes before its format")?;
                let data = bytes[body..end].chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])).collect();
                return Ok((channels as u8, rate, data));
            }
            _ => {}
        }
        at = end + (size & 1);
    }
    Err("no sound in it".into())
}
