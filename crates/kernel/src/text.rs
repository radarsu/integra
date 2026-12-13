//! Text a component holds in a fixed number of bytes ([`Text`]): a name, a label, a message.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// Text kept in a fixed number of bytes, as plain data can: UTF-8, zero-padded, never containing
/// a zero byte itself. Written as a JSON string, so tools read and write it naturally.
#[derive(Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
#[repr(transparent)]
pub struct Text<const N: usize>(pub [u8; N]);

impl<const N: usize> Text<N> {
    /// `text` cut to fit (at a character boundary, never in the middle of one), up to its first
    /// zero byte if it has one.
    pub fn new(text: &str) -> Self {
        let text = text.split('\0').next().unwrap_or_default();
        let mut end = text.len().min(N);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0; N];
        bytes[..end].copy_from_slice(&text.as_bytes()[..end]);
        Text(bytes)
    }

    pub fn as_str(&self) -> &str {
        let len = self.0.iter().position(|&b| b == 0).unwrap_or(N);
        // Only `new` writes these bytes, but a world is also read from snapshots: show what
        // reads, never panic on what does not.
        match std::str::from_utf8(&self.0[..len]) {
            Ok(text) => text,
            Err(e) => std::str::from_utf8(&self.0[..e.valid_up_to()]).unwrap_or_default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.first().is_none_or(|&b| b == 0)
    }
}

impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Text([0; N])
    }
}

impl<const N: usize> std::fmt::Debug for Text<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl<const N: usize> Serialize for Text<N> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de, const N: usize> Deserialize<'de> for Text<N> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Text::new(&String::deserialize(d)?))
    }
}

#[cfg(test)]
mod tests {
    use super::Text;

    #[test]
    fn text_is_cut_at_a_character_boundary_and_reads_back_as_written() {
        assert_eq!(Text::<8>::new("Kaede").as_str(), "Kaede");
        assert_eq!(Text::<4>::new("Kaede").as_str(), "Kaed");
        assert_eq!(Text::<4>::new("ninjā").as_str(), "ninj", "ā takes two bytes: it does not fit");
        assert_eq!(Text::<5>::new("ab\0cd").as_str(), "ab", "up to its first zero byte");
        assert!(Text::<4>::default().is_empty() && !Text::<4>::new("a").is_empty());
        let json = serde_json::to_string(&Text::<8>::new("Aya")).unwrap();
        assert_eq!(json, "\"Aya\"");
        assert_eq!(serde_json::from_str::<Text<2>>(&json).unwrap().as_str(), "Ay");
        let broken = Text::<4>([b'a', 0xFF, b'b', 0]);
        assert_eq!(broken.as_str(), "a", "what does not read is not shown, never a panic");
    }
}
