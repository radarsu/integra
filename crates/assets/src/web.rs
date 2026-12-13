//! `web precompress`: gzip and brotli sidecars (`<file>.gz`, `<file>.br`) for static
//! files, which the server sends instead of the file to a browser that accepts them
//! (`integra-server`'s `files`). A sidecar already holding the file is kept as it is (its
//! validators with it), whichever setting wrote it; one that would not be smaller than the file is
//! not written (and an old one is removed).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Brotli's densest setting and window (log2 bytes): what ships is compressed once, served often.
const BROTLI_QUALITY: u32 = 11;
const BROTLI_WINDOW: u32 = 24;
/// Brotli's quality with `--quick`: most of the densest setting's saving in a small part of its
/// time, for a build remade on every edit.
const BROTLI_QUICK: u32 = 7;

/// Write `<file>.gz` and `<file>.br` beside each file (the densest gzip and brotli, unless
/// `--quick`), which the server sends a browser that accepts them; sidecars already up to date are
/// kept.
#[derive(clap::Args)]
pub struct Precompress {
    #[arg(required = true)]
    pub files: Vec<PathBuf>,
    /// Compress quickly rather than densely: for a development build, rebuilt after every edit.
    #[arg(long)]
    pub quick: bool,
}

pub fn precompress(job: Precompress) -> Result<Value, String> {
    let (gzip_level, brotli_quality) = if job.quick {
        (flate2::Compression::default(), BROTLI_QUICK)
    } else {
        (flate2::Compression::best(), BROTLI_QUALITY)
    };
    let (mut raw, mut gzip, mut brotli) = (0u64, 0u64, 0u64);
    for file in &job.files {
        let data = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        raw += data.len() as u64;
        gzip += sidecar(file, "gz", &data, gunzip, |data| {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), gzip_level);
            encoder.write_all(data).and_then(|()| encoder.finish()).map_err(|e| e.to_string())
        })?;
        brotli += sidecar(file, "br", &data, unbrotli, |data| {
            let mut out = Vec::new();
            let params = brotli::enc::BrotliEncoderParams {
                quality: brotli_quality as i32,
                lgwin: BROTLI_WINDOW as i32,
                size_hint: data.len(),
                ..Default::default()
            };
            brotli::BrotliCompress(&mut &data[..], &mut out, &params).map_err(|e| e.to_string())?;
            Ok(out)
        })?;
    }
    Ok(json!({ "files": job.files.len(), "bytes": raw, "gzip": gzip, "brotli": brotli }))
}

/// Write `<file>.<extension>` (unless it already holds `data`), atomically; the bytes a browser
/// accepting it is sent.
fn sidecar(
    file: &Path,
    extension: &str,
    data: &[u8],
    unpack: fn(&[u8]) -> Option<Vec<u8>>,
    pack: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<u64, String> {
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{extension}"));
    let path = PathBuf::from(name);
    if let Ok(existing) = std::fs::read(&path)
        && unpack(&existing).as_deref() == Some(data)
    {
        return Ok(existing.len() as u64);
    }
    let packed = pack(data)?;
    if packed.len() >= data.len() {
        let _ = std::fs::remove_file(&path);
        return Ok(data.len() as u64);
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    std::fs::write(&temporary, &packed).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::rename(&temporary, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(packed.len() as u64)
}

fn gunzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes).read_to_end(&mut out).ok().map(|_| out)
}

fn unbrotli(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    brotli::BrotliDecompress(&mut &bytes[..], &mut out).ok().map(|()| out)
}
