//! Content nodes on the wire ([`ServerMsg::Content`]): the immutable, hash-named byte nodes a
//! world refers to (`integra_kernel::content`), sent to a client before the first state that
//! names them. Each node's bytes are LZ4-compressed when that is smaller, as state payloads are,
//! and a batch is split so that no message is larger than [`MAX_CONTENT_MESSAGE`] (a single
//! node larger than that goes alone): small frames, so a slow link shows progress frame by frame
//! and a joining client is never judged on one long write.
//!
//! A node is compressed and encoded once for every client that needs it ([`ContentFrames`]): a
//! server keeps one cache, and every session's frames are put together from it.
use hashbrown::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use integra_kernel::content::{self, ContentHash, Node};
use serde::{Deserialize, Serialize};

use crate::replication::{pack, unpack};
use crate::{DecodeError, MAX_SNAPSHOT_BYTES, ServerMsg, StateCompression, encode};

/// The size a content message is kept under, in bytes (unless one node alone is larger).
pub const MAX_CONTENT_MESSAGE: usize = 16 * 1024;
/// The largest node a client takes, in bytes (decompressed).
pub const MAX_CONTENT_NODE: usize = MAX_SNAPSHOT_BYTES;
/// The most children a node may name.
pub const MAX_CONTENT_CHILDREN: usize = 1 << 16;

/// One content node as sent: its name, the nodes it names, and its bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContentNode {
    pub hash: ContentHash,
    pub children: Vec<ContentHash>,
    pub compression: StateCompression,
    #[serde(with = "integra_kernel::bytes")]
    pub bytes: Vec<u8>,
}

impl ContentNode {
    /// `node`, its bytes compressed with `compression` when that makes them smaller.
    pub fn of(hash: ContentHash, node: &Node, compression: StateCompression) -> ContentNode {
        let (bytes, compression) = pack(node.bytes.to_vec(), compression);
        ContentNode { hash, children: node.children.to_vec(), compression, bytes }
    }

    /// The node's bytes as it was made (bounded by [`MAX_CONTENT_NODE`], and its children by
    /// [`MAX_CONTENT_CHILDREN`]).
    pub fn decompressed(&self) -> Result<Vec<u8>, DecodeError> {
        if self.children.len() > MAX_CONTENT_CHILDREN {
            return Err(DecodeError("content node names too many children".into()));
        }
        unpack(self.bytes.clone(), self.compression, MAX_CONTENT_NODE, "content node")
    }

    /// The node as it was made, if it is what its name says: what a node that only passes content
    /// on (to its own clients, a watcher's node) takes it as.
    pub fn node(&self) -> Result<Node, DecodeError> {
        let bytes = self.decompressed()?;
        if content::hash_of(&self.children, &bytes) != self.hash {
            return Err(DecodeError(format!("content node {} is not what its name says", self.hash.hex())));
        }
        Ok(Node { bytes: bytes.into(), children: self.children.as_slice().into() })
    }
}

/// `nodes` (in the order given: children before the nodes naming them, as
/// `content::missing` lists them) as encoded [`ServerMsg::Content`] messages, in order, each
/// under [`MAX_CONTENT_MESSAGE`] bytes unless a single node is larger. Nothing is kept for the
/// next call: a server sending the same nodes to many clients uses one [`ContentFrames`].
pub fn content_messages<'a>(
    nodes: impl IntoIterator<Item = &'a (ContentHash, Node)>,
    compression: StateCompression,
) -> Vec<Vec<u8>> {
    ContentFrames::default().messages(nodes, compression)
}

/// Content nodes as they go on the wire (compressed, encoded), each made once and shared by every
/// message that carries it: a server keeps one for all its sessions, so a node a hundred clients
/// need is compressed once. Kept until [`ContentFrames::retain`] lets it go (a server does when it
/// collects its store).
#[derive(Default)]
pub struct ContentFrames {
    encoded: Mutex<HashMap<Encoded, Arc<[u8]>>>,
}

/// A node as encoded: its name, and whether it was compressed.
type Encoded = (ContentHash, bool);

/// The bytes a [`ServerMsg::Content`] message starts with: its variant's tag. The rest is a
/// postcard sequence, its length then its nodes, each encoded on its own.
static CONTENT_TAG: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut empty = encode(&ServerMsg::Content(Vec::new()));
    assert_eq!(empty.pop(), Some(0), "an empty sequence is encoded as its length, 0");
    empty
});

impl ContentFrames {
    /// What [`content_messages`] makes, from the nodes encoded already where it can.
    pub fn messages<'a>(
        &self,
        nodes: impl IntoIterator<Item = &'a (ContentHash, Node)>,
        compression: StateCompression,
    ) -> Vec<Vec<u8>> {
        let mut messages = Vec::new();
        let mut batch: Vec<Arc<[u8]>> = Vec::new();
        let mut size = 0;
        for (hash, node) in nodes {
            let encoded = self.encoded(*hash, node, compression);
            // The tag and a length varint of at most 5 bytes come on top.
            if !batch.is_empty() && size + encoded.len() + CONTENT_TAG.len() + 5 > MAX_CONTENT_MESSAGE {
                messages.push(frame(&batch));
                batch.clear();
                size = 0;
            }
            size += encoded.len();
            batch.push(encoded);
        }
        if !batch.is_empty() {
            messages.push(frame(&batch));
        }
        messages
    }

    /// Forget every node `keep` says no: those no world names any more.
    pub fn retain(&self, mut keep: impl FnMut(ContentHash) -> bool) {
        self.encoded.lock().unwrap().retain(|(hash, _), _| keep(*hash));
    }

    /// How many encoded nodes are kept.
    pub fn len(&self) -> usize {
        self.encoded.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn encoded(&self, hash: ContentHash, node: &Node, compression: StateCompression) -> Arc<[u8]> {
        let key = (hash, compression == StateCompression::Lz4);
        if let Some(encoded) = self.encoded.lock().unwrap().get(&key) {
            return encoded.clone();
        }
        // Made outside the lock: two sessions needing a node at once may both make it, the same.
        let encoded: Arc<[u8]> = encode(&ContentNode::of(hash, node, compression)).into();
        self.encoded.lock().unwrap().entry(key).or_insert(encoded).clone()
    }
}

/// One [`ServerMsg::Content`] message of nodes encoded each on its own.
fn frame(nodes: &[Arc<[u8]>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(CONTENT_TAG.len() + 5 + nodes.iter().map(|n| n.len()).sum::<usize>());
    out.extend_from_slice(&CONTENT_TAG);
    let mut len = nodes.len();
    loop {
        let byte = (len & 0x7f) as u8;
        len >>= 7;
        if len == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
    for node in nodes {
        out.extend_from_slice(node);
    }
    out
}

/// Keep every node of a content message in this process's store (`content::receive`), so that
/// the states after it can be restored. A node whose bytes are not what its name says, or that
/// does not decode, is refused; the others are kept. Returns how many were kept, or the first
/// refusal.
pub fn receive_content(nodes: &[ContentNode]) -> Result<usize, DecodeError> {
    let mut kept = 0;
    let mut refused = None;
    for node in nodes {
        let result = node
            .decompressed()
            .and_then(|bytes| content::receive(node.hash, &node.children, bytes).map_err(DecodeError));
        match result {
            Ok(()) => kept += 1,
            Err(e) => {
                refused.get_or_insert(e);
            }
        }
    }
    match refused {
        Some(e) => Err(e),
        None => Ok(kept),
    }
}
