//! Messages on a byte stream (a WebTransport stream, which, unlike a WebSocket, has no frames of
//! its own): each message is its length, four bytes little-endian, then its bytes.

use crate::DecodeError;

/// `message` framed: its length, then itself.
pub fn frame(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + message.len());
    out.extend_from_slice(&(message.len() as u32).to_le_bytes());
    out.extend_from_slice(message);
    out
}

/// The messages a stream's bytes hold, as they arrive in pieces of any size: none longer than
/// its limit.
pub struct Frames {
    buffer: Vec<u8>,
    /// Where the next message starts in `buffer`.
    start: usize,
    limit: usize,
}

impl Frames {
    /// Messages of at most `limit` bytes.
    pub fn new(limit: usize) -> Frames {
        Frames { buffer: Vec::new(), start: 0, limit }
    }

    /// More of the stream.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.start > 0 && self.start == self.buffer.len() {
            self.buffer.clear();
            self.start = 0;
        }
        self.buffer.extend_from_slice(bytes);
    }

    /// The next whole message, if the stream holds one yet; an error for one past the limit
    /// (the stream is no use after that).
    pub fn message(&mut self) -> Result<Option<Vec<u8>>, DecodeError> {
        let rest = &self.buffer[self.start..];
        let Some(head) = rest.get(..4) else { return Ok(None) };
        let len = u32::from_le_bytes(head.try_into().expect("4 bytes")) as usize;
        if len + usize::from(integra_kernel::fault!("protocol.frame_at_limit_refused")) > self.limit {
            return Err(DecodeError(format!("a framed message of {len} bytes, more than {}", self.limit)));
        }
        let Some(message) = rest.get(4..4 + len) else { return Ok(None) };
        let message = message.to_vec();
        self.start += 4 + len;
        if self.start > self.buffer.len() / 2 {
            self.buffer.drain(..self.start);
            self.start = 0;
        }
        Ok(Some(message))
    }
}
