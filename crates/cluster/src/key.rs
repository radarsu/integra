//! The **fleet key**: one secret every member of a fleet holds, and nothing else does.
//!
//! The operator generates it once for the fleet ([`FleetKey::generate`], or any 32 random bytes
//! as hex) and gives it to the control plane and every node (`--fleet-key-file`, or the
//! environment); every link between members opens with a handshake that proves both ends hold
//! it ([`crate::noise`]). Anyone with the key is a member: keep it as the secret it is, and
//! change it for the whole fleet at once when it leaks (a node with another key cannot talk to
//! the others).

use std::fmt;
use std::io;
use std::path::Path;
use std::str::FromStr;

/// 256 bits from the operating system's randomness.
fn random_bits() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    bytes
}

/// `bytes` as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A secret nobody can guess: 256 random bits, as lowercase hex (a session token, a ticket).
pub fn token() -> String {
    hex(&random_bits())
}

/// The shared secret of a fleet ([`crate::key`]).
#[derive(Clone, PartialEq, Eq)]
pub struct FleetKey([u8; FleetKey::LEN]);

impl FleetKey {
    /// How many bytes a key is: what Noise asks of a pre-shared key.
    pub const LEN: usize = 32;

    /// A fresh key from the operating system's randomness: what the operator runs once.
    pub fn generate() -> Self {
        Self(random_bits())
    }

    /// The key as the operator writes it down: lowercase hex.
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// The key from its hex text (either case; surrounding whitespace ignored).
    pub fn from_hex(text: &str) -> Result<Self, KeyError> {
        let text = text.trim();
        if text.len() != Self::LEN * 2 {
            return Err(KeyError::Length(text.len()));
        }
        // Digit by digit: a number parser takes signs, and a slice of text may cut a letter in two.
        let digit = |c: u8| char::from(c).to_digit(16).ok_or(KeyError::NotHex);
        let mut bytes = [0u8; Self::LEN];
        for (byte, [high, low]) in bytes.iter_mut().zip(text.as_bytes().as_chunks().0) {
            *byte = (digit(*high)? << 4 | digit(*low)?) as u8;
        }
        Ok(Self(bytes))
    }

    /// The key from a file holding its hex text (what `--fleet-key-file` names).
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, KeyError> {
        Self::from_hex(&std::fs::read_to_string(path)?)
    }

    pub(crate) fn bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }
}

impl FromStr for FleetKey {
    type Err = KeyError;

    fn from_str(text: &str) -> Result<Self, KeyError> {
        Self::from_hex(text)
    }
}

/// Never the key itself: it is a secret, and a log is not.
impl fmt::Debug for FleetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FleetKey(..)")
    }
}

/// Why a key could not be read.
#[derive(Debug)]
pub enum KeyError {
    /// The file could not be read.
    Io(io::Error),
    /// Not hex text.
    NotHex,
    /// Hex text of another length than a key's (the length found, in characters).
    Length(usize),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "reading the fleet key: {e}"),
            Self::NotHex => f.write_str("the fleet key is not hex text"),
            Self::Length(found) => {
                write!(f, "the fleet key is {found} hex characters, not {}", FleetKey::LEN * 2)
            }
        }
    }
}

impl std::error::Error for KeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for KeyError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip() {
        let key = FleetKey::generate();
        let text = key.to_hex();
        assert_eq!(text.len(), FleetKey::LEN * 2);
        assert_eq!(FleetKey::from_hex(&text).unwrap(), key);
        assert_eq!(FleetKey::from_hex(&format!("  {}\n", text.to_uppercase())).unwrap(), key);
        assert!(matches!(FleetKey::from_hex("abc"), Err(KeyError::Length(3))));
        assert!(matches!(FleetKey::from_hex(&"zz".repeat(FleetKey::LEN)), Err(KeyError::NotHex)));
    }

    #[test]
    fn a_sign_and_a_letter_of_several_bytes_are_no_hex() {
        // As many bytes as a key has digits, the letters each across two pairs of them.
        for text in ["+f".repeat(FleetKey::LEN), format!("a{}b", "é".repeat(FleetKey::LEN - 1))] {
            assert!(matches!(FleetKey::from_hex(&text), Err(KeyError::NotHex)), "{text}");
        }
    }

    #[test]
    fn from_file() {
        let key = FleetKey::generate();
        let dir = std::env::temp_dir().join(format!("integra-cluster-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fleet.key");
        std::fs::write(&path, format!("{}\n", key.to_hex())).unwrap();
        assert_eq!(FleetKey::from_file(&path).unwrap(), key);
        assert!(matches!(FleetKey::from_file(dir.join("missing")), Err(KeyError::Io(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
