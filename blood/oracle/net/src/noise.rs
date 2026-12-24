//! `snow`, as the engine's cluster sets it up: the same pattern, records and nonces.

use snow::{Builder, StatelessTransportState};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::Failure;

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"the link of the tests, 2";
const KEY: [u8; 32] = *b"the fleet key of the oracle test";

fn builder(key: &[u8; 32]) -> Result<Builder<'_>, Failure> {
    Ok(Builder::new(PATTERN.parse()?).psk(0, key)?.prologue(PROLOGUE)?)
}

/// A transport's records as a peer would send them: a length, then the sealed bytes.
fn seal(state: &StatelessTransportState, nonce: &mut u64, plain: &[u8]) -> Result<Vec<u8>, Failure> {
    let mut wire = Vec::new();
    for chunk in plain.chunks(65519) {
        let mut sealed = vec![0; chunk.len() + 16];
        let n = state.write_message(*nonce, chunk, &mut sealed)?;
        *nonce += 1;
        wire.extend_from_slice(&(n as u16).to_be_bytes());
        wire.extend_from_slice(&sealed[..n]);
    }
    Ok(wire)
}

/// A handshake with the ephemerals fixed, and a few records each way.
pub fn golden() -> Result<(), Failure> {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut one = builder(&KEY)?.fixed_ephemeral_key_for_testing_only(&[0x11; 32]).build_initiator()?;
    let mut two = builder(&KEY)?.fixed_ephemeral_key_for_testing_only(&[0x22; 32]).build_responder()?;
    let mut message = [0; 128];
    let n = one.write_message(&[], &mut message)?;
    println!("hello  {}", hex(&message[..n]));
    two.read_message(&message[..n], &mut [])?;
    let n = two.write_message(&[], &mut message)?;
    println!("answer {}", hex(&message[..n]));
    one.read_message(&message[..n], &mut [])?;
    let (one, two) = (one.into_stateless_transport_mode()?, two.into_stateless_transport_mode()?);
    let (mut a, mut b) = (0, 0);
    let long: Vec<u8> = (0..70_000u32).map(|i| (i * 7 + (i >> 8)) as u8).collect();
    println!("one 0  {}", hex(&seal(&one, &mut a, b"to the responder")?));
    println!("two 0  {}", hex(&seal(&two, &mut b, b"to the initiator")?));
    println!("one 1  fnv {:016x}", fnv(&seal(&one, &mut a, &long)?));
    println!("one 3  {}", hex(&seal(&one, &mut a, b"!")?));
    Ok(())
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// A handshake over the socket, then every record sent back sealed anew, until one does not open:
/// then the word `rejected`, in the clear.
pub async fn echo(mut stream: BufReader<TcpStream>, initiate: bool) -> Result<(), Failure> {
    let mut message = [0; 128];
    let mut handshake = if initiate { builder(&KEY)?.build_initiator()? } else { builder(&KEY)?.build_responder()? };
    if initiate {
        let n = handshake.write_message(&[], &mut message)?;
        stream.write_all(&message[..n]).await?;
    }
    stream.read_exact(&mut message[..48]).await?;
    if handshake.read_message(&message[..48], &mut []).is_err() {
        stream.write_all(b"rejected").await?;
        return Ok(());
    }
    if !initiate {
        let n = handshake.write_message(&[], &mut message)?;
        stream.write_all(&message[..n]).await?;
    }
    let state = handshake.into_stateless_transport_mode()?;
    let (mut sent, mut received) = (0, 0);
    while let Ok(length) = stream.read_u16().await {
        let mut record = vec![0; usize::from(length)];
        stream.read_exact(&mut record).await?;
        let mut plain = vec![0; record.len()];
        let Ok(n) = state.read_message(received, &record, &mut plain) else {
            stream.write_all(b"rejected").await?;
            return Ok(());
        };
        received += 1;
        let wire = seal(&state, &mut sent, &plain[..n])?;
        stream.write_all(&wire).await?;
    }
    Ok(())
}
