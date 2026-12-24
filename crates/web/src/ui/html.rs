//! Markup written with what it says escaped by what it is: words a panel shows ([`Text`],
//! [`escape`]), a value given to an attribute ([`Tag::attr`]) and what a press does ([`Tag::act`],
//! written by [`super::act`]) are escaped as they are written, so nothing a player typed, a name
//! the rules gave or a key's label (`&` on a French keyboard) can break the markup round it. Markup
//! a panel already built is passed on as it is ([`Tag::markup`]): it was escaped as it was made.
//!
//! An element is written by a [`Tag`]: its name, then its attributes, then what it holds.
//!
//! ```
//! use integra_web::ui::html::Tag;
//! let mut o = String::new();
//! Tag::new(&mut o, "button").class("btn").attr("title", "Fish & chips").flag("disabled", true).text("<Sell>");
//! assert_eq!(o, r#"<button class="btn" title="Fish &amp; chips" disabled>&lt;Sell&gt;</button>"#);
//! ```

use std::borrow::Cow;
use std::fmt::{self, Display, Write};

use serde::Serialize;

/// Words escaped for the page: in an element's content or a quoted attribute alike (`&`, `<`,
/// `>`, `"` and `'`).
pub fn escape(words: &str) -> Cow<'_, str> {
    if !words.contains(['&', '<', '>', '"', '\'']) {
        return Cow::Borrowed(words);
    }
    let mut out = String::with_capacity(words.len() + 8);
    escape_into(&mut out, words);
    Cow::Owned(out)
}

/// [`escape`], written onto `out`.
pub fn escape_into(out: &mut String, words: &str) {
    for c in words.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// Words that write themselves escaped into a `format!`: `format!("<b>{}</b>", Text(name))`.
#[derive(Clone, Copy, Debug)]
pub struct Text<'a>(pub &'a str);

impl Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Escaping(f).write_str(self.0)
    }
}

/// What a press does, written escaped for its attribute (`data-act="{}"`): the act of
/// [`super::act::to_string`].
pub struct Act<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + ?Sized> Display for Act<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Escaping(f).write_str(&act(self.0))
    }
}

/// What a field that takes words does, written escaped for its attribute (`data-act="{}"`): the
/// act of [`super::act::field`], `press` holding any value as its last field.
pub struct Field<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + ?Sized> Display for Field<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Escaping(f).write_str(super::act::Written::field(self.0).as_str())
    }
}

/// `press` written as an act. An act is a panel's own enum: a type that cannot be one (a list, a
/// map) is the panel's mistake, found the first time it draws.
pub fn act<T: Serialize + ?Sized>(press: &T) -> String {
    super::act::Written::of(press).0
}

/// What it is given, escaped as it is written.
struct Escaping<W>(W);

impl<W: Write> Write for Escaping<W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut rest = s;
        while let Some(at) = rest.find(['&', '<', '>', '"', '\'']) {
            self.0.write_str(&rest[..at])?;
            self.0.write_str(match rest.as_bytes()[at] {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' => "&gt;",
                b'"' => "&quot;",
                _ => "&#39;",
            })?;
            rest = &rest[at + 1..];
        }
        self.0.write_str(rest)
    }
}

/// An element being written onto a panel's markup: opened by [`Tag::new`], given its attributes,
/// and closed by what it holds ([`Tag::text`], [`Tag::markup`], [`Tag::with`]), by nothing
/// ([`Tag::close`]), or as an element that holds nothing ([`Tag::void`]: `img`, `input`).
#[must_use = "an element is written once it is closed"]
pub struct Tag<'o> {
    out: &'o mut String,
    name: &'static str,
}

impl<'o> Tag<'o> {
    /// Open element `name` on `out`.
    pub fn new(out: &'o mut String, name: &'static str) -> Tag<'o> {
        out.push('<');
        out.push_str(name);
        Tag { out, name }
    }

    /// Attribute `name`, its value escaped.
    pub fn attr(self, name: &str, value: impl Display) -> Self {
        let _ = write!(self.out, r#" {name}=""#);
        let _ = write!(Escaping(&mut *self.out), "{value}");
        self.out.push('"');
        self
    }

    /// Attribute `name` when it has a value.
    pub fn attr_some(self, name: &str, value: Option<impl Display>) -> Self {
        match value {
            Some(value) => self.attr(name, value),
            None => self,
        }
    }

    /// Attribute `name` unless its value is empty.
    pub fn attr_nonempty(self, name: &str, value: &str) -> Self {
        if value.is_empty() { self } else { self.attr(name, value) }
    }

    /// Its classes (none: none written).
    pub fn class(self, classes: &str) -> Self {
        self.attr_nonempty("class", classes)
    }

    /// Attribute `name` without a value, while `on` (`disabled`, `hidden`).
    pub fn flag(self, name: &str, on: bool) -> Self {
        if on {
            self.out.push(' ');
            self.out.push_str(name);
        }
        self
    }

    /// `data-{name}`, its value escaped.
    pub fn data(self, name: &str, value: impl Display) -> Self {
        let _ = write!(self.out, r#" data-{name}=""#);
        let _ = write!(Escaping(&mut *self.out), "{value}");
        self.out.push('"');
        self
    }

    /// What pressing it does (`data-act`, `super::Presses`).
    pub fn act<T: Serialize + ?Sized>(self, press: &T) -> Self {
        self.attr("data-act", act(press))
    }

    /// What pressing it does, when it does anything.
    pub fn act_some<T: Serialize>(self, press: Option<&T>) -> Self {
        match press {
            Some(press) => self.act(press),
            None => self,
        }
    }

    /// What its other press does (a right click: `data-alt`, `super::Presses`).
    pub fn alt<T: Serialize + ?Sized>(self, press: &T) -> Self {
        self.attr("data-alt", act(press))
    }

    /// What pressing it does, as an act already written ([`super::act::Written`]).
    pub fn written(self, act: &super::act::Written) -> Self {
        self.attr("data-act", act.as_str())
    }

    /// What letting go of it does, for a field (`data-change`, `super::Presses`): `press`, holding any value as its
    /// last field, which is what the field then holds ([`super::act::field`]).
    pub fn change<T: Serialize + ?Sized>(self, press: &T) -> Self {
        self.attr("data-change", super::act::Written::field(press).as_str())
    }

    /// Markup of the panel's own written into the open tag (attributes a caller built).
    pub fn raw(self, attributes: &str) -> Self {
        self.out.push_str(attributes);
        self
    }

    /// Close it holding `words`, escaped.
    pub fn text(self, words: &str) {
        self.out.push('>');
        escape_into(self.out, words);
        self.end();
    }

    /// Close it holding `markup`, as it is.
    pub fn markup(self, markup: &str) {
        self.out.push('>');
        self.out.push_str(markup);
        self.end();
    }

    /// Close it holding what `inner` writes.
    pub fn with(self, inner: impl FnOnce(&mut String)) {
        self.out.push('>');
        inner(self.out);
        self.end();
    }

    /// Close it holding nothing.
    pub fn close(self) {
        self.out.push('>');
        self.end();
    }

    /// Close an element that holds nothing and has no end (`img`, `input`, `br`).
    pub fn void(self) {
        self.out.push('>');
    }

    fn end(self) {
        let _ = write!(self.out, "</{}>", self.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    #[serde(rename_all = "kebab-case")]
    enum Press {
        Find(String),
        Buy(u32),
    }

    #[test]
    fn a_field_let_go_of_leaves_its_value_to_what_it_holds() {
        let mut o = String::new();
        Tag::new(&mut o, "input").change(&Press::Find("any".into())).void();
        assert_eq!(o, r#"<input data-change="find">"#);
    }

    #[test]
    fn words_are_escaped_wherever_they_are_written() {
        assert_eq!(escape("plain"), Cow::Borrowed("plain"));
        assert_eq!(
            escape(r#"<a href="x">Tom & Jerry's</a>"#),
            "&lt;a href=&quot;x&quot;&gt;Tom &amp; Jerry&#39;s&lt;/a&gt;"
        );
        assert_eq!(format!("<kbd>{}</kbd>", Text("&")), "<kbd>&amp;</kbd>");
    }

    #[test]
    fn an_element_is_its_name_its_attributes_and_what_it_holds() {
        let mut o = String::new();
        Tag::new(&mut o, "button")
            .class("btn quiet")
            .act(&Press::Buy(3))
            .data("key", "a\"b")
            .attr_some("title", None::<&str>)
            .attr_nonempty("aria-label", "")
            .flag("disabled", false)
            .text("Buy <3>");
        assert_eq!(o, r#"<button class="btn quiet" data-act="buy/3" data-key="a&quot;b">Buy &lt;3&gt;</button>"#);
        let mut o = String::new();
        Tag::new(&mut o, "input").attr("value", 12).act(&Press::Find("a&b".into())).void();
        assert_eq!(o, r#"<input value="12" data-act="find/a&amp;b">"#);
        let mut o = String::new();
        Tag::new(&mut o, "span").class("price").with(|o| Tag::new(o, "b").text("1,200"));
        assert_eq!(o, r#"<span class="price"><b>1,200</b></span>"#);
    }
}
