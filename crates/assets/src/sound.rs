//! `sound pack`: a game's recorded sounds (16-bit WAV masters) encoded losslessly into
//! FLAC files for clients that fetch them, with the manifest naming them
//! (`integra_audio::pack`). A master whose hash matches the manifest's entry, its file still
//! there, is not encoded again, and files no entry names any more are removed.

use std::collections::BTreeMap;
use std::path::PathBuf;

use integra_audio::pack::{self, Packed};
use integra_math::hash::fnv64;
use serde_json::{Value, json};

/// Encode every WAV master under a directory (16-bit PCM) losslessly into content-hashed FLAC
/// files plus a manifest.json (`integra_audio::pack`); masters already packed are skipped.
#[derive(clap::Args)]
pub struct Pack {
    /// The masters; each is named by its path relative to this, without `.wav`.
    pub masters: PathBuf,
    /// Where the FLAC files and manifest.json go.
    #[arg(long)]
    pub out: PathBuf,
}

pub fn pack(job: Pack) -> Result<Value, String> {
    let (masters, out) = (job.masters.as_path(), job.out.as_path());
    let manifest_path = out.join("manifest.json");
    let old: pack::Pack = std::fs::read(&manifest_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<pack::Pack>(&bytes).ok())
        .filter(|p| p.version == pack::VERSION)
        .unwrap_or_default();
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut recordings = BTreeMap::new();
    let (mut encoded, mut wav_bytes) = (0, 0u64);
    for (name, path) in pack::masters(masters)? {
        let master = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        wav_bytes += master.len() as u64;
        let source = format!("{:016x}", fnv64(&master));
        if let Some(entry) = old.recordings.get(&name).filter(|e| e.source == source && out.join(&e.file).is_file()) {
            recordings.insert(name, entry.clone());
            continue;
        }
        let (channels, rate, samples) =
            integra_audio::wav::samples(&master).map_err(|e| format!("{}: {e}", path.display()))?;
        let flac = integra_audio::flac::encode(&samples, channels, rate).map_err(|e| format!("{name}: {e}"))?;
        let file = format!("{}.{:016x}.flac", name.replace('/', "-"), fnv64(&flac));
        std::fs::write(out.join(&file), &flac).map_err(|e| format!("{file}: {e}"))?;
        encoded += 1;
        let frames = samples.len() / channels as usize;
        let recorded = integra_audio::Recorded { channels, rate: rate as f32, frames };
        recordings.insert(name, Packed { file, bytes: flac.len() as u64, source, recorded });
    }
    let kept: std::collections::BTreeSet<&str> = recordings.values().map(|p| p.file.as_str()).collect();
    for entry in std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".flac") && !kept.contains(name.as_str()) {
            std::fs::remove_file(entry.path()).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    let pack = pack::Pack { version: pack::VERSION, recordings };
    let flac_bytes: u64 = pack.recordings.values().map(|p| p.bytes).sum();
    let text = serde_json::to_string_pretty(&pack).map_err(|e| e.to_string())?;
    std::fs::write(&manifest_path, text + "\n").map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    Ok(json!({
        "manifest": manifest_path.display().to_string(),
        "recordings": pack.recordings.len(),
        "encoded": encoded,
        "wav_bytes": wav_bytes,
        "flac_bytes": flac_bytes,
    }))
}
