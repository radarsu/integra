//! Bytes in a message: written and read as serde does a `Vec<u8>`, but all of them at once and not one by one.
//!
//! `#[serde(with = "integra_kernel::bytes")]` on every field of bytes that crosses a wire or a file.

use std::fmt;

use serde::de::{Error, SeqAccess, Visitor};
use serde::{Deserializer, Serializer};

pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bytes(bytes)
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    struct Bytes;
    impl<'de> Visitor<'de> for Bytes {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bytes")
        }

        fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
            Ok(bytes.to_vec())
        }

        fn visit_byte_buf<E: Error>(self, bytes: Vec<u8>) -> Result<Vec<u8>, E> {
            Ok(bytes)
        }

        /// Text has them as an array of numbers.
        fn visit_seq<A: SeqAccess<'de>>(self, mut numbers: A) -> Result<Vec<u8>, A::Error> {
            let mut bytes = Vec::new();
            while let Some(byte) = numbers.next_element()? {
                bytes.push(byte);
            }
            Ok(bytes)
        }
    }
    deserializer.deserialize_byte_buf(Bytes)
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Whole {
        before: u32,
        #[serde(with = "crate::bytes")]
        bytes: Vec<u8>,
        after: u8,
    }

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Counted {
        before: u32,
        bytes: Vec<u8>,
        after: u8,
    }

    /// Whatever wrote them, whatever reads them: the wire's bytes and a document's text are those of a `Vec<u8>`.
    #[test]
    fn bytes_go_as_a_list_of_them_does() {
        for n in [0, 1, 2, 127, 128, 200, 300, 70_000] {
            let bytes: Vec<u8> = (0..n).map(|i| (i * 7 + i / 256) as u8).collect();
            let (whole, counted) =
                (Whole { before: 300, bytes: bytes.clone(), after: 9 }, Counted { before: 300, bytes, after: 9 });
            let wire = postcard::to_allocvec(&whole).unwrap();
            assert_eq!(wire, postcard::to_allocvec(&counted).unwrap());
            assert_eq!(postcard::from_bytes::<Whole>(&wire).unwrap(), whole);
            assert!(postcard::from_bytes::<Whole>(&wire[..wire.len() - 1]).is_err());
            let text = serde_json::to_string(&whole).unwrap();
            assert_eq!(text, serde_json::to_string(&counted).unwrap());
            assert_eq!(serde_json::from_str::<Whole>(&text).unwrap(), whole);
            let value = serde_json::to_value(&whole).unwrap();
            assert_eq!(value, serde_json::to_value(&counted).unwrap());
            assert_eq!(serde_json::from_value::<Whole>(value).unwrap(), whole);
        }
        // More bytes said than there are: refused, and nothing reserved for them.
        assert!(postcard::from_bytes::<Whole>(&[1, 0xff, 0xff, 0xff, 0xff, 0x0f, 1, 2]).is_err());
    }
}
