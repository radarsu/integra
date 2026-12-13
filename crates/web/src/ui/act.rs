//! What a press on the page does, written into its markup (`data-act`) as a value of the panel's
//! own type and read back from it: a serde format of its own, short enough to read in the markup.
//!
//! An act is a path of fields, `/` between them, in the order the type declares them:
//!
//! - a variant of an enum is its name (as serde names it: a panel's type is `kebab-case`), then
//!   its fields; a struct, a tuple and a newtype are their fields, in order (no names);
//! - a number is its figure, `true` and `false` are `1` and `0`;
//! - words are as they are, but for `%`, `/` and `~`, written `%25`, `%2F` and `%7E`;
//! - an `Option` is `~` when it is `None`, its value when it is `Some`; none is also what a path
//!   ending before it says (`select` is `Select(None)`).
//!
//! So `Press::Tab(Tab::Village)` is `tab/village`, `Press::Home(Home::Buy(3))` is
//! `home/buy/3`, and `Press::Equip { key: "e".into(), skill: 12 }` is `equip/e/12`. A list or a
//! map is no act: writing one is an error, as reading anything but what the type says is.
//!
//! A field of the page that takes words (an input) carries its act without its last field
//! ([`field`], [`Written::field`]), and what is typed in it is that field ([`with_value`]): `find`
//! typed "fire" is `find/fire`. A control built from parts carries an act written ahead
//! ([`Written`]), made only from a value of the panel's type.

use std::fmt::{self, Display};

use serde::de::{self, DeserializeSeed, IntoDeserializer, Visitor};
use serde::ser::{self, Serialize};

/// Why an act could not be written or read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
}

impl de::Error for Error {
    fn custom<T: Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
}

/// `value` written as an act.
pub fn to_string<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
    let mut writer = Writer { out: String::new(), fields: 0 };
    value.serialize(&mut writer)?;
    Ok(writer.out)
}

/// The value act `text` writes, of type `T`: all of it, and nothing past it.
pub fn from_str<T: de::DeserializeOwned>(text: &str) -> Result<T, Error> {
    let mut reader = Reader { fields: if text.is_empty() { Vec::new() } else { text.split('/').collect() }, at: 0 };
    let value = T::deserialize(&mut reader)?;
    match reader.fields.get(reader.at) {
        None => Ok(value),
        Some(_) => Err(Error(format!("`{text}` holds more than the act it starts with"))),
    }
}

/// The act of a field that takes words, `act` (all but its last field), with `value` typed in it
/// as that field.
pub fn with_value(act: &str, value: &str) -> String {
    let mut out = String::with_capacity(act.len() + value.len() + 1);
    out.push_str(act);
    out.push('/');
    escape_into(&mut out, value);
    out
}

/// The act of a field that takes words, written from `press` holding any value as its last field:
/// all of it but that field, which what is typed fills ([`with_value`]).
pub fn field<T: Serialize + ?Sized>(press: &T) -> Result<String, Error> {
    let written = to_string(press)?;
    let cut = written.rfind('/').ok_or_else(|| Error(format!("`{written}` has no field for a value")))?;
    Ok(written[..cut].to_owned())
}

/// An act written ([`to_string`]), kept to be put on a control later: made from a value of a
/// panel's type, never from words, so markup built from parts (a book's buttons) still says only
/// what the panel reads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Written(pub(super) String);

impl Written {
    /// `press` written. A press is a panel's own enum: a type that cannot be an act (a list, a
    /// map) is the panel's mistake, found the first time it draws.
    pub fn of<T: Serialize + ?Sized>(press: &T) -> Written {
        Written(to_string(press).unwrap_or_else(|e| panic!("a press that is no act: {e}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The act of a field that takes words ([`field`]), from `press` holding any value as its
    /// last field.
    pub fn field<T: Serialize + ?Sized>(press: &T) -> Written {
        Written(field(press).unwrap_or_else(|e| panic!("a field's press that is no act: {e}")))
    }

    /// Whether it is the act of no press (a control that does nothing).
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Display for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// `words` as a field: `%`, `/` and `~` escaped.
fn escape_into(out: &mut String, words: &str) {
    for c in words.chars() {
        match c {
            '%' => out.push_str("%25"),
            '/' => out.push_str("%2F"),
            '~' => out.push_str("%7E"),
            c => out.push(c),
        }
    }
}

/// A field's words, its escapes undone.
fn unescape(field: &str) -> Result<String, Error> {
    if !field.contains('%') {
        return Ok(field.to_owned());
    }
    let mut out = String::with_capacity(field.len());
    let mut rest = field;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3).ok_or_else(|| Error(format!("a broken escape in `{field}`")))?;
        out.push(match code {
            "25" => '%',
            "2F" | "2f" => '/',
            "7E" | "7e" => '~',
            _ => return Err(Error(format!("an unknown escape `%{code}` in `{field}`"))),
        });
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Writes a value as an act.
struct Writer {
    out: String,
    /// How many fields are written so far.
    fields: usize,
}

impl Writer {
    /// Start the next field.
    fn field(&mut self) -> &mut String {
        if self.fields > 0 {
            self.out.push('/');
        }
        self.fields += 1;
        &mut self.out
    }

    fn display(&mut self, v: impl Display) -> Result<(), Error> {
        use std::fmt::Write;
        let _ = write!(self.field(), "{v}");
        Ok(())
    }

    fn words(&mut self, v: &str) -> Result<(), Error> {
        escape_into(self.field(), v);
        Ok(())
    }

    fn name(&mut self, name: &str) -> Result<(), Error> {
        self.field().push_str(name);
        Ok(())
    }
}

/// What no act holds.
fn not_an_act(what: &str) -> Error {
    Error(format!("{what} is no act: an act is variants, structs, tuples, numbers, words and options"))
}

impl ser::Serializer for &mut Writer {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = ser::Impossible<(), Error>;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = ser::Impossible<(), Error>;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        self.name(if v { "1" } else { "0" })
    }
    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_f32(self, v: f32) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_f64(self, v: f64) -> Result<(), Error> {
        self.display(v)
    }
    fn serialize_char(self, v: char) -> Result<(), Error> {
        self.words(v.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(self, v: &str) -> Result<(), Error> {
        self.words(v)
    }
    fn serialize_bytes(self, _v: &[u8]) -> Result<(), Error> {
        Err(not_an_act("bytes"))
    }
    fn serialize_none(self) -> Result<(), Error> {
        self.name("~")
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), Error> {
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        Ok(())
    }
    fn serialize_unit_variant(self, _name: &'static str, _index: u32, variant: &'static str) -> Result<(), Error> {
        self.name(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _name: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.name(variant)?;
        value.serialize(self)
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        Err(not_an_act("a list"))
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self, Error> {
        self.name(variant)?;
        Ok(self)
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        Err(not_an_act("a map"))
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self, Error> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self, Error> {
        self.name(variant)?;
        Ok(self)
    }
}

impl ser::SerializeTuple for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeStruct for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, _key: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut Writer {
    type Ok = ();
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, _key: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

/// Reads a value from an act's fields.
struct Reader<'t> {
    fields: Vec<&'t str>,
    /// The next field to read.
    at: usize,
}

impl<'t> Reader<'t> {
    fn peek(&self) -> Option<&'t str> {
        self.fields.get(self.at).copied()
    }

    fn next(&mut self, what: &str) -> Result<&'t str, Error> {
        let field = self.peek().ok_or_else(|| Error(format!("the act ends where {what} was due")))?;
        self.at += 1;
        Ok(field)
    }

    fn parse<N: std::str::FromStr>(&mut self, what: &str) -> Result<N, Error> {
        let field = self.next(what)?;
        field.parse().map_err(|_| Error(format!("`{field}` is not {what}")))
    }
}

/// A run of `len` fields read in turn (a tuple's, a struct's, a variant's).
struct Fields<'r, 't> {
    reader: &'r mut Reader<'t>,
    left: usize,
}

impl<'de> de::SeqAccess<'de> for Fields<'_, '_> {
    type Error = Error;
    fn next_element_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<Option<S::Value>, Error> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(&mut *self.reader).map(Some)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

impl<'de> de::EnumAccess<'de> for &mut Reader<'_> {
    type Error = Error;
    type Variant = Self;
    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Self), Error> {
        let name = self.next("a variant")?;
        let value = seed.deserialize(name.into_deserializer())?;
        Ok((value, self))
    }
}

impl<'de> de::VariantAccess<'de> for &mut Reader<'_> {
    type Error = Error;
    fn unit_variant(self) -> Result<(), Error> {
        Ok(())
    }
    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, Error> {
        seed.deserialize(self)
    }
    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_seq(Fields { reader: self, left: len })
    }
    fn struct_variant<V: Visitor<'de>>(self, fields: &'static [&'static str], visitor: V) -> Result<V::Value, Error> {
        visitor.visit_seq(Fields { reader: self, left: fields.len() })
    }
}

impl<'de> de::Deserializer<'de> for &mut Reader<'_> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(Error("an act is read only as the type it is (it does not describe itself)".into()))
    }
    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.next("a truth")? {
            "1" | "true" => visitor.visit_bool(true),
            "0" | "false" => visitor.visit_bool(false),
            other => Err(Error(format!("`{other}` is not a truth (1 or 0)"))),
        }
    }
    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_i8(self.parse("a number")?)
    }
    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_i16(self.parse("a number")?)
    }
    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_i32(self.parse("a number")?)
    }
    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_i64(self.parse("a number")?)
    }
    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u8(self.parse("a number")?)
    }
    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u16(self.parse("a number")?)
    }
    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u32(self.parse("a number")?)
    }
    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u64(self.parse("a number")?)
    }
    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_f32(self.parse("a number")?)
    }
    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_f64(self.parse("a number")?)
    }
    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let words = unescape(self.next("a letter")?)?;
        let mut chars = words.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => visitor.visit_char(c),
            _ => Err(Error(format!("`{words}` is not one letter"))),
        }
    }
    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_string(unescape(self.next("words")?)?)
    }
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }
    fn deserialize_bytes<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(not_an_act("bytes"))
    }
    fn deserialize_byte_buf<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(not_an_act("bytes"))
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.peek() {
            None => visitor.visit_none(),
            Some("~") => {
                self.at += 1;
                visitor.visit_none()
            }
            Some(_) => visitor.visit_some(self),
        }
    }
    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }
    fn deserialize_unit_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _name: &'static str, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_seq<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(not_an_act("a list"))
    }
    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_seq(Fields { reader: self, left: len })
    }
    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_seq(Fields { reader: self, left: len })
    }
    fn deserialize_map<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(not_an_act("a map"))
    }
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_seq(Fields { reader: self, left: fields.len() })
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_enum(self)
    }
    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_str(self.next("a name")?)
    }
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.next("a field")?;
        visitor.visit_unit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum Tab {
        Village,
        Map,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    struct Entity(u64);

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum Home {
        Buy(u32),
        Craft { recipe: u32, grade: u32 },
        Crack,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    enum Press {
        Close,
        Tab(Tab),
        Select(Option<String>),
        Home(Home),
        Socket(String, bool),
        Equip { key: String, skill: usize },
        Pledge(Entity),
        Zoom(f64),
        Turn(i32),
        Find(String),
        Pick(Option<(u16, u32)>),
    }

    fn round(press: Press, written: &str) {
        assert_eq!(to_string(&press).unwrap(), written);
        assert_eq!(from_str::<Press>(written).unwrap(), press);
    }

    #[test]
    fn an_act_is_its_variants_and_fields_in_order() {
        round(Press::Close, "close");
        round(Press::Tab(Tab::Village), "tab/village");
        round(Press::Home(Home::Buy(3)), "home/buy/3");
        round(Press::Home(Home::Craft { recipe: 7, grade: 2 }), "home/craft/7/2");
        round(Press::Home(Home::Crack), "home/crack");
        round(Press::Socket("e".into(), true), "socket/e/1");
        round(Press::Equip { key: "q".into(), skill: 12 }, "equip/q/12");
        round(Press::Pledge(Entity(4_294_967_296)), "pledge/4294967296");
        round(Press::Zoom(1.4), "zoom/1.4");
        round(Press::Turn(-1), "turn/-1");
        round(Press::Pick(Some((3, 9))), "pick/3/9");
        round(Press::Pick(None), "pick/~");
    }

    #[test]
    fn none_is_a_tilde_or_the_path_ending_before_it() {
        round(Press::Select(None), "select/~");
        round(Press::Select(Some("lot-hall".into())), "select/lot-hall");
        assert_eq!(from_str::<Press>("select").unwrap(), Press::Select(None));
    }

    #[test]
    fn words_keep_every_letter_through_their_escapes() {
        round(Press::Find("a/b ~ 100% 火".into()), "find/a%2Fb %7E 100%25 火");
        round(Press::Find(String::new()), "find/");
        round(Press::Select(Some("~".into())), "select/%7E");
    }

    #[test]
    fn a_field_s_value_is_its_act_s_last_field() {
        assert_eq!(from_str::<Press>(&with_value("find", "fire/ice")).unwrap(), Press::Find("fire/ice".into()));
        assert_eq!(from_str::<Press>(&with_value("find", "")).unwrap(), Press::Find(String::new()));
    }

    #[test]
    fn a_field_s_act_is_all_but_its_last_field() {
        assert_eq!(field(&Press::Find("anything".into())).unwrap(), "find");
        assert_eq!(field(&Press::Socket("a/b".into(), true)).unwrap(), "socket/a%2Fb");
        assert!(field(&Press::Close).is_err(), "nothing to fill");
    }

    #[test]
    fn what_the_type_does_not_say_is_refused() {
        assert!(from_str::<Press>("").is_err());
        assert!(from_str::<Press>("open").is_err(), "no such variant");
        assert!(from_str::<Press>("home/buy").is_err(), "a field missing");
        assert!(from_str::<Press>("home/buy/x").is_err(), "not a number");
        assert!(from_str::<Press>("close/now").is_err(), "more than the act holds");
        assert!(from_str::<Press>("socket/e/yes").is_err(), "not a truth");
        assert!(from_str::<Press>("find/%zz").is_err(), "a broken escape");
        assert!(to_string(&vec![1, 2]).is_err(), "a list is no act");
    }
}
