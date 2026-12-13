//! How a link is secured: a Noise handshake keyed by the [fleet key](crate::key), then every
//! byte in records the cipher seals.
//!
//! **The handshake** is [`PATTERN`]: `NN` (no static keys: a member is whoever holds the fleet
//! key, so there is nothing to distribute or revoke per node), `psk0` (the fleet key mixed in
//! before anything else, so the very first message is already authenticated by it: a responder
//! without the key fails on reading it and sends nothing back, and an initiator without the key
//! fails on the responder's answer, having learnt one fresh random public key and nothing else),
//! over X25519 ephemerals (`ee`: forward secrecy, a key leaked later opens no recorded link),
//! ChaCha20-Poly1305 and BLAKE2s. Both sides bind [`PROLOGUE`] into the handshake, so a link
//! of another version of this crate fails to open. The two handshake messages go on the wire as
//! a big-endian 16-bit length then the message, each at most [`HANDSHAKE_MESSAGE`] bytes (a
//! longer length is a stranger, and the link is dropped before the bytes are read), and the
//! whole handshake must finish within [`HANDSHAKE_TIMEOUT`].
//!
//! **Records.** After the handshake every direction is a sequence of *records*: a big-endian
//! 16-bit length, then one Noise transport message (the sealed bytes and their tag), each
//! carrying at most [`MAX_RECORD_PAYLOAD`] bytes of the plaintext stream, since a Noise message
//! is at most [`MAX_RECORD`] bytes. Records cut the plaintext stream wherever the writer's
//! buffer happens to be cut, so a frame larger than one record simply spans several; the frame
//! layer ([`crate::link`]) sees a byte stream and never a record. Each direction counts its own
//! nonces, so the two halves of a link never wait on each other.

use std::sync::Arc;
use std::time::Duration;

use snow::params::NoiseParams;
use snow::{Builder, StatelessTransportState};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::key::FleetKey;
use crate::link::LinkError;

/// The Noise pattern every link opens with ([`crate::noise`] says why this one).
pub const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";

/// Bound into every handshake: what this crate's links are, and which version of them.
pub const PROLOGUE: &[u8] = b"integra-cluster link 2";

/// The longest a handshake message may be on the wire: a longer length prefix is not a
/// member, and is dropped unread.
pub const HANDSHAKE_MESSAGE: usize = 128;

/// How long both handshake messages have to go through before the link is dropped: a
/// stranger holding a socket open costs nothing after it.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// The most bytes one Noise message (one record's sealed part) may be: what the Noise
/// specification fixes (`snow` refuses more).
pub const MAX_RECORD: usize = 65535;

/// The authentication tag each record ends with (ChaCha20-Poly1305's).
pub const TAG_LEN: usize = 16;

/// The most plaintext bytes one record carries.
pub const MAX_RECORD_PAYLOAD: usize = MAX_RECORD - TAG_LEN;

fn builder(key: &FleetKey) -> Result<Builder<'_>, LinkError> {
    let params: NoiseParams = PATTERN.parse()?;
    Ok(Builder::new(params).psk(0, key.bytes())?.prologue(PROLOGUE)?)
}

/// Open a link as the side that connected: the first message out, the answer in.
pub(crate) async fn initiate<S>(stream: &mut S, key: &FleetKey) -> Result<(Sealer, Opener), LinkError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut handshake = builder(key)?.build_initiator()?;
    let mut message = [0u8; HANDSHAKE_MESSAGE];
    let n = handshake.write_message(&[], &mut message)?;
    write_message(stream, &message[..n]).await?;
    let n = read_message(stream, &mut message).await?;
    handshake.read_message(&message[..n], &mut []).map_err(rejected)?;
    split(handshake.into_stateless_transport_mode()?)
}

/// Open a link as the side that accepted: the first message in (a stranger fails here, and
/// is answered nothing), the answer out.
pub(crate) async fn respond<S>(stream: &mut S, key: &FleetKey) -> Result<(Sealer, Opener), LinkError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut handshake = builder(key)?.build_responder()?;
    let mut message = [0u8; HANDSHAKE_MESSAGE];
    let n = read_message(stream, &mut message).await?;
    handshake.read_message(&message[..n], &mut []).map_err(rejected)?;
    let n = handshake.write_message(&[], &mut message)?;
    write_message(stream, &message[..n]).await?;
    split(handshake.into_stateless_transport_mode()?)
}

/// A handshake message that does not open is the other side not holding the key (or not
/// being a member at all); any other failure is the cipher's own.
fn rejected(e: snow::Error) -> LinkError {
    match e {
        snow::Error::Decrypt => LinkError::Rejected,
        e => LinkError::Noise(e),
    }
}

fn split(state: StatelessTransportState) -> Result<(Sealer, Opener), LinkError> {
    let state = Arc::new(state);
    Ok((Sealer { state: state.clone(), nonce: 0 }, Opener { state, nonce: 0 }))
}

async fn write_message<S: AsyncWrite + Unpin>(stream: &mut S, message: &[u8]) -> Result<(), LinkError> {
    let mut frame = [0u8; 2 + HANDSHAKE_MESSAGE];
    frame[..2].copy_from_slice(&(message.len() as u16).to_be_bytes());
    frame[2..2 + message.len()].copy_from_slice(message);
    stream.write_all(&frame[..2 + message.len()]).await?;
    stream.flush().await?;
    Ok(())
}

/// A handshake message, or [`LinkError::Rejected`] when what arrives is not one (the other side
/// closed, or sent a length no handshake message has).
async fn read_message<S: AsyncRead + Unpin>(stream: &mut S, message: &mut [u8; HANDSHAKE_MESSAGE]) -> Result<usize, LinkError> {
    let mut length = [0u8; 2];
    stream.read_exact(&mut length).await.map_err(unexpected_eof)?;
    let n = usize::from(u16::from_be_bytes(length));
    if n == 0 || n > HANDSHAKE_MESSAGE {
        return Err(LinkError::Rejected);
    }
    stream.read_exact(&mut message[..n]).await.map_err(unexpected_eof)?;
    Ok(n)
}

fn unexpected_eof(e: std::io::Error) -> LinkError {
    match e.kind() {
        std::io::ErrorKind::UnexpectedEof => LinkError::Rejected,
        _ => LinkError::Io(e),
    }
}

/// The sending half of a link's cipher: seals the plaintext stream into records.
pub(crate) struct Sealer {
    state: Arc<StatelessTransportState>,
    nonce: u64,
}

impl Sealer {
    /// Append `plain` to `wire` as records (as many as it takes).
    pub fn seal(&mut self, plain: &[u8], wire: &mut Vec<u8>) -> Result<(), LinkError> {
        for chunk in plain.chunks(MAX_RECORD_PAYLOAD) {
            let sealed = chunk.len() + TAG_LEN;
            let start = wire.len();
            wire.resize(start + 2 + sealed, 0);
            wire[start..start + 2].copy_from_slice(&(sealed as u16).to_be_bytes());
            let written = self.state.write_message(self.nonce, chunk, &mut wire[start + 2..])?;
            debug_assert_eq!(written, sealed);
            self.nonce += 1;
        }
        Ok(())
    }
}

/// The receiving half of a link's cipher: opens records back into the plaintext stream.
pub(crate) struct Opener {
    state: Arc<StatelessTransportState>,
    nonce: u64,
}

impl Opener {
    /// Open one record (its sealed part, without the length) into `plain`, which must hold
    /// `record.len()` bytes: how many it wrote. A record that does not open (tampered with,
    /// replayed, out of order) is [`LinkError::Rejected`], and the link is done.
    pub fn open(&mut self, record: &[u8], plain: &mut [u8]) -> Result<usize, LinkError> {
        let n = self.state.read_message(self.nonce, record, plain).map_err(rejected)?;
        self.nonce += 1;
        Ok(n)
    }
}
