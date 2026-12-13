//! Content nodes on disk (`integra_kernel::content`), beside the snapshots that name them: a
//! recording's and a stored world's `content/` directory, one file per node.
//!
//! ```text
//! content/<32 hex>.bin   magic "INTC", format (u32 LE), children count (u32 LE),
//!                        each child (two u64 LE), then the node's bytes to the end
//! ```
//!
//! A node is named by its hash, so a file is written once and never changes; reading one back
//! checks that its bytes are what its name says, and bounds it as the wire does: at most
//! `integra_protocol::MAX_CONTENT_CHILDREN` children and `MAX_CONTENT_NODE` bytes (a node a
//! client could not be sent is no node).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use integra_kernel::content::{self, ContentHash, Node};
use integra_protocol::{MAX_CONTENT_CHILDREN, MAX_CONTENT_NODE};

/// The directory content nodes are kept in, under a run's or a store's directory.
pub const CONTENT_DIR: &str = "content";
const MAGIC: &[u8; 4] = b"INTC";
const FORMAT: u32 = 1;

/// Where node `hash` is kept under `dir` (a `content/` directory).
pub fn node_path(dir: &Path, hash: ContentHash) -> PathBuf {
    dir.join(format!("{}.bin", hash.hex()))
}

/// The node as its file holds it.
pub fn encode_node(node: &Node) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + node.children.len() * 16 + node.bytes.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&(node.children.len() as u32).to_le_bytes());
    for child in node.children.iter() {
        out.extend_from_slice(&child.0[0].to_le_bytes());
        out.extend_from_slice(&child.0[1].to_le_bytes());
    }
    out.extend_from_slice(&node.bytes);
    out
}

/// The most bytes a node file may hold: its header, the most children and the largest node.
const MAX_FILE: usize = 12 + MAX_CONTENT_CHILDREN * 16 + MAX_CONTENT_NODE;

/// The children and bytes a node file holds.
pub fn decode_node(file: &[u8]) -> Result<(Vec<ContentHash>, Vec<u8>), String> {
    let word = |at: usize| file.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")));
    if file.get(..4) != Some(MAGIC) {
        return Err("not a content node".into());
    }
    if word(4) != Some(FORMAT) {
        return Err(format!("content node format {:?}, this build reads {FORMAT}", word(4)));
    }
    let count = word(8).ok_or("truncated")? as usize;
    if count > MAX_CONTENT_CHILDREN {
        return Err(format!("{count} children, more than a node may name ({MAX_CONTENT_CHILDREN})"));
    }
    let start = 12 + count * 16;
    let children = file.get(12..start).ok_or("truncated")?;
    if file.len() - start > MAX_CONTENT_NODE {
        return Err(format!("{} bytes, more than a node may hold ({MAX_CONTENT_NODE})", file.len() - start));
    }
    let children = children
        .as_chunks::<16>()
        .0
        .iter()
        .map(|c| {
            ContentHash([
                u64::from_le_bytes(c[..8].try_into().expect("eight bytes")),
                u64::from_le_bytes(c[8..].try_into().expect("eight bytes")),
            ])
        })
        .collect();
    Ok((children, file[start..].to_vec()))
}

/// Write each of `nodes` into `dir` that is not there yet (each whole, under a temporary name
/// first). Returns how many were written.
pub fn write_nodes<'a>(dir: &Path, nodes: impl IntoIterator<Item = &'a (ContentHash, Node)>) -> io::Result<usize> {
    let mut written = 0;
    let mut made = false;
    for (hash, node) in nodes {
        let path = node_path(dir, *hash);
        if path.exists() {
            continue;
        }
        if !made {
            fs::create_dir_all(dir)?;
            made = true;
        }
        crate::backend::write_whole(&path, &encode_node(node))?;
        written += 1;
    }
    Ok(written)
}

/// Keep every node in `dir` in this process's content store (none if there is no such
/// directory). A file that does not read, or whose bytes are not what its name says, is an
/// error. Returns how many nodes were read.
pub fn load_nodes(dir: &Path) -> io::Result<usize> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut count = 0;
    for entry in entries {
        let path = entry?.path();
        let Some(hash) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".bin"))
            .and_then(ContentHash::from_hex)
        else {
            continue; // a temporary a crash left, or something else
        };
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {why}", path.display()));
        if content::contains(hash) {
            count += 1;
            continue;
        }
        let size = fs::metadata(&path)?.len();
        if size > MAX_FILE as u64 {
            return Err(bad(format!("{size} bytes, more than a node's file may hold ({MAX_FILE})")));
        }
        let (children, bytes) = decode_node(&fs::read(&path)?).map_err(bad)?;
        content::receive(hash, &children, bytes).map_err(bad)?;
        count += 1;
    }
    Ok(count)
}

/// Remove every node file in `dir` that `keep` does not name (and temporaries left behind).
pub fn remove_others(dir: &Path, keep: &BTreeSet<ContentHash>) -> io::Result<usize> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut removed = 0;
    for entry in entries {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let stale = match name.strip_suffix(".bin").and_then(ContentHash::from_hex) {
            Some(hash) => !keep.contains(&hash),
            None => name.ends_with(".tmp"),
        };
        if stale {
            fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}
