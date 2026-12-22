//! What a type looks like to serde, without a value of it: the names of its variants or fields,
//! and a hash of them. Read off its `Deserialize`, which says them before it asks for any data.

use integra_math::hash::Fnv64;
use serde::de::{self, DeserializeOwned, Visitor};

/// The names of `T`'s variants (of an enum) or fields (of a struct), in order (none for anything
/// else), and a hash of them, of its name and of its size.
pub(super) fn of<T: DeserializeOwned>() -> (&'static [&'static str], u64) {
    let mut seen = Shape::default();
    // It never deserialises: the shape is had once it asked for something.
    let _ = T::deserialize(&mut seen);
    let mut hash = Fnv64::new();
    hash.write(seen.name.as_bytes());
    for name in seen.names {
        hash.write(name.as_bytes());
        hash.write(b",");
    }
    hash.write(&(size_of::<T>() as u64).to_le_bytes());
    (seen.names, hash.finish())
}

#[derive(Default)]
struct Shape {
    name: &'static str,
    names: &'static [&'static str],
}

/// Why nothing was deserialised: there is nothing to read.
#[derive(Debug)]
struct Seen;

impl std::fmt::Display for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a shape holds no data")
    }
}

impl std::error::Error for Seen {}

impl de::Error for Seen {
    fn custom<T: std::fmt::Display>(_: T) -> Seen {
        Seen
    }
}

macro_rules! seen {
    ($($method:ident)*) => {
        $(fn $method<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Seen> {
            Err(Seen)
        })*
    };
}

impl<'de> de::Deserializer<'de> for &mut Shape {
    type Error = Seen;

    seen! {
        deserialize_any deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64
        deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_f32 deserialize_f64
        deserialize_char deserialize_str deserialize_string deserialize_bytes deserialize_byte_buf
        deserialize_option deserialize_unit deserialize_seq deserialize_map deserialize_identifier
        deserialize_ignored_any
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(self, name: &'static str, _: V) -> Result<V::Value, Seen> {
        self.name = name;
        Err(Seen)
    }

    /// A wrapper is what it wraps.
    fn deserialize_newtype_struct<V: Visitor<'de>>(self, name: &'static str, visitor: V) -> Result<V::Value, Seen> {
        let inner = visitor.visit_newtype_struct(&mut *self);
        if self.name.is_empty() {
            self.name = name;
        }
        inner
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Seen> {
        Err(Seen)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, name: &'static str, _: usize, _: V) -> Result<V::Value, Seen> {
        self.name = name;
        Err(Seen)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Seen> {
        (self.name, self.names) = (name, fields);
        Err(Seen)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Seen> {
        (self.name, self.names) = (name, variants);
        Err(Seen)
    }
}
