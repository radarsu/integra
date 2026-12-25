//! Values set from what the program holds, as it holds it ([`Values::write`]): a struct, a list,
//! a map, walked by serde and set leaf by leaf, no tree made of it first.

use std::fmt::Write as _;

use serde::ser::{self, Serialize};

use super::{Leaf, NAMES, Value, Values};

/// What one [`Values::write`] under a prefix met last time, in the order it met it: each leaf's
/// name, one after another in `leaves`, ending at its `ends`, and its place among the values. A
/// write under the same prefix meeting the same names in the same order, while the values hold
/// the names they held then (`names`, [`Values::names`]), sets each leaf at its place: no name
/// searched for.
#[derive(Clone, Debug, Default)]
pub(super) struct Recording {
    names: u64,
    leaves: String,
    ends: Vec<u32>,
    places: Vec<u32>,
}

impl Recording {
    fn name(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.leaves[start..self.ends[i] as usize]
    }

    /// Keep its first `n` leaves.
    fn truncate(&mut self, n: usize) {
        let end = if n == 0 { 0 } else { self.ends[n - 1] as usize };
        self.leaves.truncate(end);
        self.ends.truncate(n);
        self.places.truncate(n);
    }
}

impl Values {
    /// Set every leaf of `value` under `prefix` in place, as [`Values::set`] would, keeping every
    /// other name: a struct's fields and a map's entries under their names, a list's items (an
    /// array, a `Vec`, a tuple) under their indices, an enum's unit variant as its name (text),
    /// any other variant under its name; so `write("slot.lmb", &slot)` sets `slot.lmb.key`,
    /// `slot.lmb.cooldown`, … from a `#[derive(Serialize)]` struct, and `write("", &frame)` sets a
    /// whole frame's at the top. A `None`, a unit and a number that is not finite set nothing (as
    /// JSON's `null` sets nothing in [`Values::merge`]), so a part whose shape stays the same frame
    /// to frame (what it shows hidden being its default, not its absence) names the same names
    /// every frame.
    ///
    /// No tree is made of `value`: serde walks it, and each leaf is set where it goes. A write
    /// under a prefix meeting what the last one under it met (the same names, in the same order)
    /// finds nothing by name: each leaf goes where it went. Texts are written over the texts there.
    ///
    /// # Panics
    ///
    /// On a shape no value takes: bytes, or a map keyed by anything but a text, a number, a
    /// boolean or a unit variant. Those are the program's mistake, like a misspelt field.
    pub fn write<T: Serialize + ?Sized>(&mut self, prefix: &str, value: &T) {
        let Values { entries, names, written, .. } = self;
        let recording = match written.get_mut(prefix) {
            Some(recording) => recording,
            None => written.entry(prefix.to_owned()).or_default(),
        };
        let same = recording.names == *names && recording.names != 0;
        if !same {
            // Made in other names: its places may have moved, so it is made again.
            recording.truncate(0);
        }
        let mut writer = Writer {
            entries,
            names,
            same,
            recording,
            at: 0,
            made: false,
            name: String::with_capacity(prefix.len() + 32),
        };
        writer.name.push_str(prefix);
        value.serialize(&mut writer).unwrap_or_else(|e| panic!("writing `{prefix}`: {e}"));
        writer.finish();
    }
}

/// One [`Values::write`] under way.
struct Writer<'a> {
    entries: &'a mut Vec<(String, Value)>,
    names: &'a mut u64,
    recording: &'a mut Recording,
    /// Every leaf so far was the one recorded at its place, in values holding the names the
    /// recording was made in.
    same: bool,
    /// The leaves met so far.
    at: usize,
    /// A name was made (the values hold other names now: every place recorded may have moved).
    made: bool,
    /// The dotted name of what is being written.
    name: String,
}

impl Writer<'_> {
    /// The leaf named [`Writer::name`] is `leaf`.
    fn leaf(&mut self, leaf: Leaf<'_>) {
        if let Leaf::Number(n) = leaf
            && !n.is_finite()
        {
            return;
        }
        let at = self.at;
        self.at += 1;
        if self.same && at < self.recording.ends.len() && self.recording.name(at) == self.name {
            leaf.write(&mut self.entries[self.recording.places[at] as usize].1);
            return;
        }
        if self.same {
            // Something else from here on: what was met before this stands, the rest is made anew.
            self.same = false;
            self.recording.truncate(at);
        }
        let place = match self.entries.binary_search_by(|(k, _)| k.as_str().cmp(&self.name)) {
            Ok(place) => {
                leaf.write(&mut self.entries[place].1);
                place
            }
            Err(place) => {
                let mut value = Value::Bool(false);
                leaf.write(&mut value);
                self.entries.insert(place, (self.name.clone(), value));
                self.made = true;
                place
            }
        };
        self.recording.leaves.push_str(&self.name);
        self.recording.ends.push(self.recording.leaves.len() as u32);
        self.recording.places.push(place as u32);
    }

    /// The write is done: what it met is recorded for the next one under its prefix.
    fn finish(self) {
        if self.same {
            // Fewer leaves than last time: the rest were not met.
            if self.at < self.recording.ends.len() {
                self.recording.truncate(self.at);
            }
            return;
        }
        if self.made {
            *self.names = NAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            // Names made after a place was found moved it: every place found again.
            for i in 0..self.recording.ends.len() {
                let name = self.recording.name(i);
                let place = self.entries.binary_search_by(|(k, _)| k.as_str().cmp(name)).expect("written");
                self.recording.places[i] = place as u32;
            }
        }
        self.recording.names = *self.names;
    }

    /// Write `value` under `key` (dotted on to the name).
    fn under<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), Error> {
        let outer = self.name.len();
        if outer > 0 {
            self.name.push('.');
        }
        self.name.push_str(key);
        let done = value.serialize(&mut *self);
        self.name.truncate(outer);
        done
    }

    /// Write `value` under index `index`.
    fn item<T: Serialize + ?Sized>(&mut self, index: u32, value: &T) -> Result<(), Error> {
        let outer = self.name.len();
        if outer > 0 {
            self.name.push('.');
        }
        push_index(&mut self.name, index);
        let done = value.serialize(&mut *self);
        self.name.truncate(outer);
        done
    }
}

/// Write `index` at the end of `name`: a list names every item of it every frame, and formatting costs several times
/// what the leaf does.
fn push_index(name: &mut String, index: u32) {
    if index >= 10 {
        push_index(name, index / 10);
    }
    name.push((b'0' + (index % 10) as u8) as char);
}

/// Why a value could not be written: a shape no value takes.
#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: std::fmt::Display>(msg: T) -> Self {
        Error(msg.to_string())
    }
}

impl<'w, 'a> ser::Serializer for &'w mut Writer<'a> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Items<'w, 'a>;
    type SerializeTuple = Items<'w, 'a>;
    type SerializeTupleStruct = Items<'w, 'a>;
    type SerializeTupleVariant = Items<'w, 'a>;
    type SerializeMap = Fields<'w, 'a>;
    type SerializeStruct = Fields<'w, 'a>;
    type SerializeStructVariant = Fields<'w, 'a>;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        self.leaf(Leaf::Bool(v));
        Ok(())
    }

    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        self.serialize_i64(v.into())
    }

    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        self.serialize_i64(v.into())
    }

    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        self.serialize_i64(v.into())
    }

    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        self.leaf(Leaf::Integer(v));
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), Error> {
        self.serialize_f64(v as f64)
    }

    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.serialize_i64(v.into())
    }

    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.serialize_i64(v.into())
    }

    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.serialize_i64(v.into())
    }

    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.serialize_f64(v as f64)
    }

    fn serialize_u128(self, v: u128) -> Result<(), Error> {
        self.serialize_f64(v as f64)
    }

    fn serialize_f32(self, v: f32) -> Result<(), Error> {
        self.serialize_f64(v.into())
    }

    fn serialize_f64(self, v: f64) -> Result<(), Error> {
        self.leaf(Leaf::Number(v));
        Ok(())
    }

    fn serialize_char(self, v: char) -> Result<(), Error> {
        self.serialize_str(v.encode_utf8(&mut [0; 4]))
    }

    fn serialize_str(self, v: &str) -> Result<(), Error> {
        self.leaf(Leaf::Text(v));
        Ok(())
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<(), Error> {
        Err(Error(format!("`{}`: bytes are not values", self.name)))
    }

    fn serialize_none(self) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.under(variant, value)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Items<'w, 'a>, Error> {
        Ok(Items { writer: self, next: 0, outer: None })
    }

    fn serialize_tuple(self, _: usize) -> Result<Items<'w, 'a>, Error> {
        Ok(Items { writer: self, next: 0, outer: None })
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Items<'w, 'a>, Error> {
        Ok(Items { writer: self, next: 0, outer: None })
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Items<'w, 'a>, Error> {
        let outer = Some(self.enter(variant));
        Ok(Items { writer: self, next: 0, outer })
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Fields<'w, 'a>, Error> {
        Ok(Fields { writer: self, key: None, outer: None })
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Fields<'w, 'a>, Error> {
        Ok(Fields { writer: self, key: None, outer: None })
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Fields<'w, 'a>, Error> {
        let outer = Some(self.enter(variant));
        Ok(Fields { writer: self, key: None, outer })
    }
}

impl Writer<'_> {
    /// Go under `key` until [`Writer::leave`] (a variant holding fields or items): where the name
    /// was.
    fn enter(&mut self, key: &str) -> usize {
        let outer = self.name.len();
        if outer > 0 {
            self.name.push('.');
        }
        self.name.push_str(key);
        outer
    }

    fn leave(&mut self, outer: Option<usize>) {
        if let Some(outer) = outer {
            self.name.truncate(outer);
        }
    }
}

/// A list's items, each under its index.
pub struct Items<'w, 'a> {
    writer: &'w mut Writer<'a>,
    next: u32,
    /// Where the name was before a variant's own (none: not in a variant).
    outer: Option<usize>,
}

impl Items<'_, '_> {
    fn next<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let index = self.next;
        self.next += 1;
        self.writer.item(index, value)
    }
}

impl ser::SerializeSeq for Items<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.next(value)
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

impl ser::SerializeTuple for Items<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.next(value)
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

impl ser::SerializeTupleStruct for Items<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.next(value)
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

impl ser::SerializeTupleVariant for Items<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.next(value)
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

/// A struct's fields or a map's entries, each under its name.
pub struct Fields<'w, 'a> {
    writer: &'w mut Writer<'a>,
    /// A map's key, written on to the name, and where the name was before it.
    key: Option<usize>,
    outer: Option<usize>,
}

impl ser::SerializeStruct for Fields<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), Error> {
        self.writer.under(key, value)
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

impl ser::SerializeStructVariant for Fields<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), Error> {
        self.writer.under(key, value)
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

impl ser::SerializeMap for Fields<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        let outer = self.writer.name.len();
        if outer > 0 {
            self.writer.name.push('.');
        }
        key.serialize(Key(&mut self.writer.name))?;
        self.key = Some(outer);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let outer = self.key.take().expect("a key before its value");
        let done = value.serialize(&mut *self.writer);
        self.writer.name.truncate(outer);
        done
    }

    fn end(self) -> Result<(), Error> {
        self.writer.leave(self.outer);
        Ok(())
    }
}

/// A map's key, written on to a name.
struct Key<'n>(&'n mut String);

impl Key<'_> {
    fn text(self, text: impl std::fmt::Display) -> Result<(), Error> {
        write!(self.0, "{text}").expect("a string takes it");
        Ok(())
    }

    fn refused(self, what: &str) -> Result<(), Error> {
        Err(Error(format!("`{}`: a map keyed by {what}", self.0)))
    }
}

impl ser::Serializer for Key<'_> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = ser::Impossible<(), Error>;
    type SerializeTuple = ser::Impossible<(), Error>;
    type SerializeTupleStruct = ser::Impossible<(), Error>;
    type SerializeTupleVariant = ser::Impossible<(), Error>;
    type SerializeMap = ser::Impossible<(), Error>;
    type SerializeStruct = ser::Impossible<(), Error>;
    type SerializeStructVariant = ser::Impossible<(), Error>;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_f32(self, _: f32) -> Result<(), Error> {
        self.refused("numbers with fractions")
    }

    fn serialize_f64(self, _: f64) -> Result<(), Error> {
        self.refused("numbers with fractions")
    }

    fn serialize_char(self, v: char) -> Result<(), Error> {
        self.text(v)
    }

    fn serialize_str(self, v: &str) -> Result<(), Error> {
        self.0.push_str(v);
        Ok(())
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<(), Error> {
        self.refused("bytes")
    }

    fn serialize_none(self) -> Result<(), Error> {
        self.refused("nothing")
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Error> {
        self.refused("nothing")
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<(), Error> {
        self.refused("nothing")
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, variant: &'static str) -> Result<(), Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, value: &T) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), Error> {
        self.refused("variants holding values")
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        Err(Error("a map keyed by lists".into()))
    }

    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Error> {
        Err(Error("a map keyed by tuples".into()))
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeTupleStruct, Error> {
        Err(Error("a map keyed by tuples".into()))
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(Error("a map keyed by variants holding values".into()))
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Error> {
        Err(Error("a map keyed by maps".into()))
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeStruct, Error> {
        Err(Error("a map keyed by structs".into()))
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(Error("a map keyed by variants holding values".into()))
    }
}

impl Values {
    /// The values as one JSON object, each dotted name nested as [`Values::from_json`] reads it
    /// (`skill.q.cooldown` under `skill`, under `q`), a whole number as a JSON integer: what a
    /// frame holds, for reading it (a tool printing it, a test asking for a part of it). A name
    /// that is both a value and the start of others (`a` and `a.b`) is an object.
    pub fn tree(&self) -> serde_json::Value {
        let mut root = serde_json::Map::new();
        for (name, value) in self.iter() {
            let mut keys = name.split('.').peekable();
            let mut map = &mut root;
            while let Some(key) = keys.next() {
                if keys.peek().is_none() {
                    if !map.get(key).is_some_and(serde_json::Value::is_object) {
                        map.insert(key.to_owned(), json(value));
                    }
                    break;
                }
                let inner = map.entry(key).or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
                if !inner.is_object() {
                    *inner = serde_json::Value::Object(serde_json::Map::new());
                }
                map = inner.as_object_mut().expect("made an object");
            }
        }
        serde_json::Value::Object(root)
    }
}

/// A value as JSON: a whole number as an integer.
fn json(value: &Value) -> serde_json::Value {
    /// Whole numbers this far from zero are integers exactly as `f64`s.
    const EXACT: f64 = 9_007_199_254_740_992.0;
    match value {
        Value::Number(n) if n.fract() == 0.0 && n.abs() < EXACT => (*n as i64).into(),
        Value::Number(n) => (*n).into(),
        Value::Text(t) => t.as_str().into(),
        Value::Bool(b) => (*b).into(),
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde_json::json;

    use super::*;

    #[derive(Serialize, Default, Clone)]
    struct Pip {
        shown: bool,
        fill: f32,
    }

    #[derive(Serialize, Default, Clone)]
    #[serde(rename_all = "snake_case")]
    enum Tone {
        #[default]
        Calm,
        Hostile,
    }

    #[derive(Serialize, Default, Clone)]
    struct Slot {
        key: String,
        cooldown: f32,
        charges: u32,
        tone: Tone,
        pip: [Pip; 2],
        hint: Option<String>,
        nothing: (),
    }

    fn slot(n: f32, key: &str) -> Slot {
        Slot {
            key: key.into(),
            cooldown: n,
            charges: n as u32,
            tone: if n > 1.0 { Tone::Hostile } else { Tone::Calm },
            pip: [Pip { shown: true, fill: n }, Pip { shown: n > 2.0, fill: 0.0 }],
            hint: (n > 1.0).then(|| "hint".into()),
            nothing: (),
        }
    }

    /// What `slot` is as JSON, the way `write` sets it: a list an object of its items by index.
    fn as_json(slot: &Slot) -> serde_json::Value {
        fn indexed(json: serde_json::Value) -> serde_json::Value {
            match json {
                serde_json::Value::Array(items) => serde_json::Value::Object(
                    items.into_iter().enumerate().map(|(i, item)| (i.to_string(), indexed(item))).collect(),
                ),
                serde_json::Value::Object(map) => {
                    serde_json::Value::Object(map.into_iter().map(|(k, v)| (k, indexed(v))).collect())
                }
                other => other,
            }
        }
        let mut json = indexed(serde_json::to_value(slot).unwrap());
        json.as_object_mut().unwrap().remove("nothing");
        json
    }

    #[test]
    fn a_write_sets_what_merging_the_json_would_and_keeps_the_rest() {
        let mut written = Values::from_json(&json!({ "other": 1, "slot": { "lmb": { "key": "Z" } } })).unwrap();
        let mut merged = written.clone();
        for (k, n) in [0.5, 2.0, 3.0, 3.0, 0.25].into_iter().enumerate() {
            let names = written.names();
            let s = slot(n, ["Q", "E", "R", "R", "F"][k]);
            written.write("slot.lmb", &s);
            merged.merge(&json!({ "slot": { "lmb": as_json(&s) } })).unwrap();
            assert_eq!(written, merged, "frame {k}");
            if k == 3 {
                assert_eq!(written.names(), names, "the same names met again: none made");
            }
        }
        assert_eq!(written.get("slot.lmb.tone"), Some(&Value::Text("calm".into())), "a unit variant is its name");
        assert_eq!(written.get("slot.lmb.pip.1.shown"), Some(&Value::Bool(false)), "an array's items by index");
        assert_eq!(written.get("slot.lmb.hint"), Some(&Value::Text("hint".into())), "a `None` sets nothing");
        assert_eq!(written.get("other"), Some(&Value::Number(1.0)));
    }

    #[test]
    fn writes_under_prefixes_keep_their_places_while_others_make_names() {
        let mut values = Values::new();
        values.write("a", &slot(1.0, "Q"));
        values.write("b", &slot(1.0, "E"));
        // `c` makes names among the others' places: each write still sets its own.
        for n in 0..4 {
            values.write("a", &slot(n as f32, "Q"));
            values.write(&format!("c{n}"), &slot(2.0, "R"));
            values.write("b", &slot(n as f32 + 0.5, "E"));
        }
        let mut merged = Values::new();
        merged
            .merge(&json!({ "a": as_json(&slot(3.0, "Q")), "b": as_json(&slot(3.5, "E")) }))
            .unwrap();
        for n in 0..4 {
            merged.merge(&json!({ format!("c{n}"): as_json(&slot(2.0, "R")) })).unwrap();
        }
        assert_eq!(values, merged);
        // A whole frame at the top, a JSON value written as any other.
        let frame = json!({ "a": { "key": "W" }, "list": [1, { "x": true }], "gone": null });
        values.write("", &frame);
        assert_eq!(values.get("a.key"), Some(&Value::Text("W".into())));
        assert_eq!(values.get("list.1.x"), Some(&Value::Bool(true)));
        assert_eq!(values.get("gone"), None);
    }

    #[test]
    fn a_write_after_names_were_made_finds_its_places_again() {
        // Frame after frame: `a`, then `b`, which makes names among `a`'s the first time.
        let (mut values, mut merged) = (Values::new(), Values::new());
        for n in 0..4 {
            let (a, b) = (slot(n as f32, "Q"), slot(n as f32 + 0.5, "Ab"));
            values.write("a", &a);
            values.write("a0", &b);
            merged.merge(&json!({ "a": as_json(&a), "a0": as_json(&b) })).unwrap();
            assert_eq!(values, merged, "frame {n}");
        }
    }

    #[test]
    fn a_number_that_is_not_finite_sets_nothing() {
        let mut values = Values::new();
        values.write("p", &Pip { shown: true, fill: 0.5 });
        values.write("p", &Pip { shown: false, fill: f32::NAN });
        assert_eq!(values.get("p.fill"), Some(&Value::Number(0.5)));
        assert_eq!(values.get("p.shown"), Some(&Value::Bool(false)));
    }

    #[test]
    #[should_panic(expected = "bytes are not values")]
    fn bytes_are_refused() {
        Values::new().write("b", serde_bytes_like());
    }

    /// Something serde serializes as bytes.
    fn serde_bytes_like() -> &'static Bytes {
        &Bytes
    }

    struct Bytes;

    impl Serialize for Bytes {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_bytes(b"no")
        }
    }

    #[test]
    fn the_tree_is_what_the_values_were_made_from() {
        let json = json!({ "a": { "b": 1, "c": "one", "d": { "e": false } }, "f": 0.5, "g": -3 });
        let values = Values::from_json(&json).unwrap();
        assert_eq!(values.tree(), json);
        assert_eq!(Values::from_json(&values.tree()).unwrap(), values);
    }
}
