//! The expressions a recipe is written in, for shapes and surfaces alike: arithmetic, functions and
//! names over earlier lines, compiled once into a straight line of operations.
//!
//! ```text
//! bare = smooth(0.65 * wear + 0.5 * noise(16, 8, 0.65), 0.78, 0.84)
//! dirty(c) = mix(0.4 * dust, c, [0.16, 0.13, 0.1])
//! mix(bare, ramp(tone('ph:rust_coarse_01/diff', 0.9), 0, [0.01, 0.009, 0.008], 1, [0.024, 0.02, 0.017]), 0.4 * wood)
//! ```
//!
//! A value is three numbers, a plain one the same three times over: every function works a component at a
//! time, so a mask multiplies a colour as it does a number and nothing has a type to get wrong.

use crate::maps::{Library, Placed};
use crate::noise;

/// What every name and result is: a colour (linear), a point, or a number three times over.
pub type Value = [f32; 3];

/// A number as a [`Value`].
pub const fn plain(v: f32) -> Value {
    [v; 3]
}

#[derive(Clone, Debug)]
enum Op {
    Is(Value),
    /// One of the names the caller fills in.
    Given(usize),
    Each1(fn(f32) -> f32, usize),
    Each2(fn(f32, f32) -> f32, usize, usize),
    Mix(usize, usize, usize),
    /// `[value, from, to, onto from, onto to]`, held inside, eased or not.
    Remap([usize; 5], bool),
    /// The value, then (place, colour) after (place, colour).
    /// Whether it goes round from one to the next (`curve`) or straight.
    Ramp(usize, Vec<(usize, usize)>, bool),
    Join(usize, usize, usize),
    Part(usize, usize),
    Tone(usize),
    /// Colour, hue shift, saturation, value.
    Graded([usize; 4]),
    /// A photograph laid on the surface ([`Placed`]), as it is or as how light it is within its own range; by
    /// a value's first two instead of the surface's metres where one is told.
    Image(Placed, Option<usize>),
    /// Scale, octaves, how strong each next, where.
    Noise([usize; 4]),
    /// Scale, where.
    Cells(usize, usize),
}

/// Lines compiled over the names they were given.
#[derive(Clone, Debug)]
pub struct Program {
    ops: Vec<Op>,
    asked: Vec<bool>,
}

/// What a program is worked out with besides its names: the photographs, where on them a surface is and
/// how much of them a texel covers.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub library: &'a Library,
    /// Metres along the surface.
    pub at: [f32; 2],
    /// Metres of surface a texel spans.
    pub texel: f32,
    /// How `x y z` change by the metre along the surface, and up it.
    pub ways: [Value; 2],
}

/// An expression over numbers alone (a shape's, a joint's), with no photograph.
pub struct Told(Program, usize);

impl Told {
    /// `text` over the names `given` and what `lines` make of them.
    pub fn new<'a>(given: &[&str], lines: impl IntoIterator<Item = &'a String>, text: &str) -> Result<Told, String> {
        let mut none = Library::new(std::path::Path::new("."));
        let mut all = Lines::new(&mut none, given);
        lines.into_iter().try_for_each(|l| all.line(l))?;
        let at = all.expression(text)?;
        Ok(Told(all.done(), at))
    }

    /// Its value where each name is as `given`, in their order.
    pub fn at(&self, given: &[f32]) -> Value {
        let mut out = Vec::new();
        self.0.run(&given.iter().map(|v| plain(*v)).collect::<Vec<_>>(), None, &mut out);
        out[self.1]
    }
}

/// Lines being compiled: the names given, and those the lines so far have made.
pub struct Lines<'a> {
    library: &'a mut Library,
    names: Vec<(String, usize)>,
    /// The functions the lines have made: a name, what it takes, and its expression.
    made: Vec<(String, Vec<String>, String)>,
    /// How many of them are being worked out, one within another.
    within: usize,
    ops: Vec<Op>,
    /// Of the names given, those a line has asked for.
    asked: Vec<bool>,
}

impl<'a> Lines<'a> {
    pub fn new(library: &'a mut Library, given: &[&str]) -> Lines<'a> {
        let names = given.iter().enumerate().map(|(i, name)| (name.to_string(), i)).collect();
        Lines { library, names, made: Vec::new(), within: 0, ops: (0..given.len()).map(Op::Given).collect(), asked: vec![false; given.len()] }
    }

    /// A line `name = expression`, or `name(a, b) = expression`: a function of the lines after it.
    pub fn line(&mut self, text: &str) -> Result<(), String> {
        let (name, of) = text.split_once('=').ok_or_else(|| format!("`{text}`: a line is `name = expression`"))?;
        let plain = |name: &str| match name.trim() {
            name if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') => Err(format!("`{name}` is no name")),
            name => Ok(name.to_string()),
        };
        if let Some((name, takes)) = name.trim().strip_suffix(')').and_then(|n| n.split_once('(')) {
            let takes = takes.split(',').map(plain).collect::<Result<_, String>>()?;
            self.made.push((plain(name)?, takes, of.to_string()));
            return Ok(());
        }
        let name = plain(name)?;
        let at = self.expression(of)?;
        self.names.push((name, at));
        Ok(())
    }

    /// The `i`th function made, of values already worked out.
    fn made(&mut self, i: usize, of: &[usize]) -> Result<usize, String> {
        let (name, takes, expression) = self.made[i].clone();
        if takes.len() != of.len() {
            return Err(format!("`{name}` takes {} values, not {}", takes.len(), of.len()));
        }
        if self.within > 40 {
            return Err(format!("`{name}` is made of itself"));
        }
        let before = self.names.len();
        self.names.extend(takes.into_iter().zip(of.iter().copied()));
        self.within += 1;
        let at = self.expression(&expression);
        self.within -= 1;
        self.names.truncate(before);
        at
    }

    /// An expression, and where its value will be.
    pub fn expression(&mut self, text: &str) -> Result<usize, String> {
        let mut parser = Parser { lines: self, tokens: tokens(text)?, at: 0 };
        let value = parser.sum().and_then(|v| match parser.peek() {
            None => Ok(v),
            Some(t) => Err(format!("{t:?} after the end")),
        });
        value.map_err(|why| format!("`{text}`: {why}"))
    }

    /// A photograph for something other than an expression (a relief).
    pub fn laid(&mut self, map: &str, scale: [f32; 2], turn: f32) -> Result<Placed, String> {
        self.library.placed(map, scale, turn, [0.0; 2], false)
    }

    pub fn done(self) -> Program {
        Program { ops: self.ops, asked: self.asked }
    }

    fn push(&mut self, op: Op) -> usize {
        // What stands on constants alone is one.
        let known = |i: &usize| match self.ops[*i] {
            Op::Is(v) => Some(v),
            _ => None,
        };
        let op = match &op {
            Op::Each1(f, a) => known(a).map(|a| Op::Is(a.map(f))),
            Op::Each2(f, a, b) => known(a).zip(known(b)).map(|(a, b)| Op::Is(std::array::from_fn(|k| f(a[k], b[k])))),
            Op::Join(a, b, c) => match (known(a), known(b), known(c)) {
                (Some(a), Some(b), Some(c)) => Some(Op::Is([a[0], b[0], c[0]])),
                _ => None,
            },
            _ => None,
        }
        .unwrap_or(op);
        self.ops.push(op);
        self.ops.len() - 1
    }

    fn constant(&self, at: usize) -> Result<Value, String> {
        match self.ops[at] {
            Op::Is(v) => Ok(v),
            _ => Err("only a number that does not change can stand here".into()),
        }
    }
}

impl Program {
    /// Whether any line asks for the `i`th name given.
    pub fn asks(&self, i: usize) -> bool {
        self.asked[i]
    }

    /// Every line worked out over `given`, into `out`.
    pub fn run(&self, given: &[Value], place: Option<Place>, out: &mut Vec<Value>) {
        out.clear();
        for op in &self.ops {
            let v = |i: &usize| out[*i];
            let n = |i: &usize| out[*i][0];
            let value = match op {
                Op::Is(v) => *v,
                Op::Given(i) => given[*i],
                Op::Each1(f, a) => v(a).map(f),
                Op::Each2(f, a, b) => {
                    let (a, b) = (v(a), v(b));
                    std::array::from_fn(|k| f(a[k], b[k]))
                }
                Op::Mix(f, a, b) => {
                    let (f, a, b) = (v(f), v(a), v(b));
                    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * f[k].clamp(0.0, 1.0))
                }
                Op::Remap(of, eased) => {
                    let [x, a, b, onto, to] = of.each_ref().map(v);
                    std::array::from_fn(|k| {
                        let t = ((x[k] - a[k]) / (b[k] - a[k])).clamp(0.0, 1.0);
                        let t = if *eased { t * t * (3.0 - 2.0 * t) } else { t };
                        onto[k] + (to[k] - onto[k]) * t
                    })
                }
                Op::Ramp(x, stops, round) => {
                    let x = n(x);
                    let after = stops.iter().position(|(at, _)| n(at) > x).unwrap_or(stops.len());
                    if after == 0 {
                        v(&stops[0].1)
                    } else if after == stops.len() {
                        v(&stops[after - 1].1)
                    } else {
                        let ((a, from), (b, to)) = (stops[after - 1], stops[after]);
                        let t = (x - n(&a)) / (n(&b) - n(&a)).max(1e-9);
                        let (from_value, to_value) = (v(&from), v(&to));
                        if *round {
                            let wide = n(&b) - n(&a);
                            let (leaves, comes) = (slope(stops, after - 1, &v), slope(stops, after, &v));
                            std::array::from_fn(|k| hermite([from_value[k], to_value[k]], [leaves[k] * wide, comes[k] * wide], t))
                        } else {
                            std::array::from_fn(|k| from_value[k] + (to_value[k] - from_value[k]) * t)
                        }
                    }
                }
                Op::Join(a, b, c) => [n(a), n(b), n(c)],
                Op::Part(of, k) => plain(v(of)[*k]),
                Op::Tone(of) => plain(lightness(v(of))),
                Op::Graded(of) => {
                    let [c, hue, saturation, value] = of.each_ref().map(v);
                    graded(c, hue[0], saturation[0], value[0])
                }
                Op::Image(placed, on) => place.map_or(plain(0.0), |p| p.library.look(placed, on.map_or(p.at, |i| [out[i][0], out[i][1]]), p.texel)),
                Op::Noise([scale, octaves, rough, at]) => {
                    let (at, s) = (v(at), n(scale));
                    plain(noise::fractal(at.map(|c| c * s), n(octaves), n(rough)))
                }
                Op::Cells(scale, at) => {
                    let (s, at) = (v(scale), v(at));
                    noise::cells(std::array::from_fn(|k| at[k] * s[k]))
                }
            };
            out.push(value);
        }
    }
}

/// How light a linear colour is.
pub fn lightness(c: Value) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `c` with its hue turned by `hue` (of a whole turn), its saturation and its value multiplied.
fn graded(c: Value, hue: f32, saturation: f32, value: f32) -> Value {
    let (most, least) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let spread = most - least;
    let h = if spread < 1e-9 {
        0.0
    } else if most == c[0] {
        ((c[1] - c[2]) / spread).rem_euclid(6.0)
    } else if most == c[1] {
        (c[2] - c[0]) / spread + 2.0
    } else {
        (c[0] - c[1]) / spread + 4.0
    };
    let (h, s) = ((h + hue * 6.0).rem_euclid(6.0), (if most > 0.0 { spread / most } else { 0.0 } * saturation).min(1.0));
    let v = most * value;
    [5.0f32, 3.0, 1.0].map(|n| {
        let k = (n + h).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f32),
    Name(String),
    Text(String),
    Sign(char),
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let until = |more: fn(char) -> bool| rest.find(|c| !more(c)).unwrap_or(rest.len());
        let taken = if first.is_ascii_digit() || (first == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
            let mut end = until(|c| c.is_ascii_digit() || c == '.');
            // An exponent, its sign included.
            if rest[end..].starts_with('e') {
                let sign = usize::from(rest[end + 1..].starts_with(['-', '+']));
                let digits = rest[end + 1 + sign..].find(|c: char| !c.is_ascii_digit()).unwrap_or(rest[end + 1 + sign..].len());
                end += if digits > 0 { 1 + sign + digits } else { 0 };
            }
            out.push(Token::Number(rest[..end].parse().map_err(|_| format!("`{}` is no number", &rest[..end]))?));
            end
        } else if first.is_alphabetic() || first == '_' {
            let end = until(|c| c.is_alphanumeric() || c == '_');
            out.push(Token::Name(rest[..end].to_string()));
            end
        } else if first == '\'' {
            let end = rest[1..].find('\'').ok_or("a map's name is not closed")?;
            out.push(Token::Text(rest[1..=end].to_string()));
            end + 2
        } else if "+-*/(),[].".contains(first) {
            out.push(Token::Sign(first));
            1
        } else {
            return Err(format!("`{first}` means nothing here"));
        };
        rest = rest[taken..].trim_start();
    }
    Ok(out)
}

struct Parser<'a, 'b> {
    lines: &'a mut Lines<'b>,
    tokens: Vec<Token>,
    at: usize,
}

impl Parser<'_, '_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn sign(&mut self, c: char) -> bool {
        let there = self.peek() == Some(&Token::Sign(c));
        self.at += usize::from(there);
        there
    }

    fn must(&mut self, c: char) -> Result<(), String> {
        if self.sign(c) { Ok(()) } else { Err(format!("`{c}` is missing before {:?}", self.peek())) }
    }

    fn sum(&mut self) -> Result<usize, String> {
        let mut a = self.product()?;
        loop {
            let f: fn(f32, f32) -> f32 = match self.peek() {
                Some(Token::Sign('+')) => |a, b| a + b,
                Some(Token::Sign('-')) => |a, b| a - b,
                _ => return Ok(a),
            };
            self.at += 1;
            let b = self.product()?;
            a = self.lines.push(Op::Each2(f, a, b));
        }
    }

    fn product(&mut self) -> Result<usize, String> {
        let mut a = self.single()?;
        loop {
            let f: fn(f32, f32) -> f32 = match self.peek() {
                Some(Token::Sign('*')) => |a, b| a * b,
                Some(Token::Sign('/')) => |a, b| a / b,
                _ => return Ok(a),
            };
            self.at += 1;
            let b = self.single()?;
            a = self.lines.push(Op::Each2(f, a, b));
        }
    }

    fn single(&mut self) -> Result<usize, String> {
        if self.sign('-') {
            let of = self.single()?;
            return Ok(self.lines.push(Op::Each1(|v| -v, of)));
        }
        let mut value = if self.sign('(') {
            let of = self.sum()?;
            self.must(')')?;
            of
        } else if self.sign('[') {
            let a = self.sum()?;
            self.must(',')?;
            let b = self.sum()?;
            // Two are a place on a surface: nothing in the third.
            let c = if self.sign(',') { self.sum()? } else { self.lines.push(Op::Is(plain(0.0))) };
            self.must(']')?;
            self.lines.push(Op::Join(a, b, c))
        } else {
            let token = self.peek().cloned();
            self.at += 1;
            match token {
                Some(Token::Number(v)) => self.lines.push(Op::Is(plain(v))),
                Some(Token::Name(name)) if self.sign('(') => self.call(&name)?,
                Some(Token::Name(name)) if name == "pi" => self.lines.push(Op::Is(plain(std::f32::consts::PI))),
                Some(Token::Name(name)) => {
                    let found = self.lines.names.iter().rev().find(|(n, _)| *n == name);
                    let at = found.ok_or_else(|| format!("nothing is called `{name}` here"))?.1;
                    if let Some(asked) = self.lines.asked.get_mut(at) {
                        *asked = true;
                    }
                    at
                }
                other => return Err(format!("a value is missing where {other:?} stands")),
            }
        };
        // `.x`, `.y`, `.z`: one of the three.
        while self.sign('.') {
            let Some(Token::Name(part)) = self.peek().cloned() else { return Err("`.` names a part: x, y or z".into()) };
            let k = ["x", "y", "z"].iter().position(|p| *p == part).ok_or_else(|| format!("`.{part}`: a part is x, y or z"))?;
            self.at += 1;
            value = self.lines.push(Op::Part(value, k));
        }
        Ok(value)
    }

    fn call(&mut self, name: &str) -> Result<usize, String> {
        let map = match self.peek().cloned() {
            Some(Token::Text(map)) => {
                self.at += 1;
                if !self.sign(',') && self.peek() != Some(&Token::Sign(')')) {
                    return Err(format!("`,` is missing after '{map}'"));
                }
                Some(map)
            }
            _ => None,
        };
        let mut of = Vec::new();
        while !self.sign(')') {
            of.push(self.sum()?);
            if !self.sign(',') {
                self.must(')')?;
                break;
            }
        }
        if let Some(map) = map {
            return self.image(name, &map, &of);
        }
        if let Some(i) = self.lines.made.iter().rposition(|(n, ..)| n == name) {
            return self.lines.made(i, &of);
        }
        let mut or = |i: usize, v: f32| of.get(i).copied().unwrap_or_else(|| self.lines.push(Op::Is(plain(v))));
        let (counts, op) = match name {
            "abs" => (1..=1, Op::Each1(f32::abs, or(0, 0.0))),
            "floor" => (1..=1, Op::Each1(f32::floor, or(0, 0.0))),
            "fract" => (1..=1, Op::Each1(|v| v - v.floor(), or(0, 0.0))),
            "sqrt" => (1..=1, Op::Each1(|v| v.max(0.0).sqrt(), or(0, 0.0))),
            "sin" => (1..=1, Op::Each1(f32::sin, or(0, 0.0))),
            "cos" => (1..=1, Op::Each1(f32::cos, or(0, 0.0))),
            "exp" => (1..=1, Op::Each1(f32::exp, or(0, 0.0))),
            "pow" => (2..=2, Op::Each2(|a, b| a.max(0.0).powf(b), or(0, 0.0), or(1, 1.0))),
            "min" => (2..=2, Op::Each2(f32::min, or(0, 0.0), or(1, 0.0))),
            "max" => (2..=2, Op::Each2(f32::max, or(0, 0.0), or(1, 0.0))),
            "mod" => (2..=2, Op::Each2(f32::rem_euclid, or(0, 0.0), or(1, 1.0))),
            // 1 from `edge` on, else 0.
            "from" => (2..=2, Op::Each2(|v, edge| if v >= edge { 1.0 } else { 0.0 }, or(0, 0.0), or(1, 0.0))),
            // A round rise to 1 at `at`, gone `wide` or two from it.
            "bell" => {
                let [x, at, wide] = [or(0, 0.0), or(1, 0.0), or(2, 1.0)];
                let off = self.lines.push(Op::Each2(|x, at| x - at, x, at));
                (3..=3, Op::Each2(|off, wide| (-(off / wide) * (off / wide)).exp(), off, wide))
            }
            "mix" => (3..=3, Op::Mix(or(0, 0.0), or(1, 0.0), or(2, 0.0))),
            "remap" => (3..=5, Op::Remap([or(0, 0.0), or(1, 0.0), or(2, 1.0), or(3, 0.0), or(4, 1.0)], false)),
            "smooth" => (3..=5, Op::Remap([or(0, 0.0), or(1, 0.0), or(2, 1.0), or(3, 0.0), or(4, 1.0)], true)),
            "light" => (1..=1, Op::Tone(or(0, 0.0))),
            "grade" => (4..=4, Op::Graded([or(0, 0.0), or(1, 0.0), or(2, 1.0), or(3, 1.0)])),
            "noise" | "cells" => {
                let told = if name == "noise" { 3 } else { 1 };
                let there = match of.get(told) {
                    Some(at) => *at,
                    None => {
                        let along = |name: &str| self.lines.names.iter().rev().find(|(n, _)| n == name).map(|(_, at)| *at);
                        let (u, v) = along("u").zip(along("v")).ok_or_else(|| format!("`{name}` off a surface is told where: the last of its values"))?;
                        let flat = self.lines.push(Op::Is(plain(0.0)));
                        self.lines.push(Op::Join(u, v, flat))
                    }
                };
                let mut or = |i: usize, v: f32| of.get(i).copied().unwrap_or_else(|| self.lines.push(Op::Is(plain(v))));
                let scale = or(0, 1.0);
                (1..=told + 1, if name == "noise" { Op::Noise([scale, or(1, 6.0), or(2, 0.6), there]) } else { Op::Cells(scale, there) })
            }
            "ramp" | "curve" => {
                let round = name == "curve";
                if of.len() < if round { 7 } else { 5 } || of.len().is_multiple_of(2) {
                    return Err(format!("`{name}` is {name}(value, place, value, place, value, …)"));
                }
                (5..=99, Op::Ramp(of[0], of[1..].as_chunks::<2>().0.iter().map(|[at, c]| (*at, *c)).collect(), round))
            }
            _ => return Err(format!("there is no function `{name}`")),
        };
        if !counts.contains(&of.len()) {
            return Err(format!("`{name}` takes {counts:?} values, not {}", of.len()));
        }
        Ok(self.lines.push(op))
    }

    /// `image('map', scale, turn, offset, at)`: the photograph as it is; `tone('map', …)`: how light it is
    /// within its own range (0 its darkest fiftieth, 1 its lightest).
    fn image(&mut self, name: &str, map: &str, of: &[usize]) -> Result<usize, String> {
        let toned = match name {
            "image" => false,
            "tone" => true,
            _ => return Err(format!("`{name}` takes no map")),
        };
        if of.len() > 4 {
            return Err(format!("`{name}` takes a map, its scale, its turn, its offset and where on it"));
        }
        let value = |i: usize, or: f32| of.get(i).map_or(Ok(plain(or)), |at| self.lines.constant(*at));
        let (scale, turn, offset) = (value(0, 1.0)?, value(1, 0.0)?[0], value(2, 0.0)?);
        let placed = self.lines.library.placed(map, [scale[0], scale[1]], turn, [offset[0], offset[1]], toned)?;
        Ok(self.lines.push(Op::Image(placed, of.get(3).copied())))
    }
}

/// Which way the curve through `stops` goes at the `at`th: that of the parabola through it and its neighbours.
fn slope(stops: &[(usize, usize)], at: usize, v: &impl Fn(&usize) -> Value) -> Value {
    let middle = at.clamp(1, stops.len() - 2);
    let [a, b, c] = [middle - 1, middle, middle + 1].map(|i| (v(&stops[i].0)[0], v(&stops[i].1)));
    let (before, after) = ((b.0 - a.0).max(1e-9), (c.0 - b.0).max(1e-9));
    std::array::from_fn(|k| {
        let (up, on) = ((b.1[k] - a.1[k]) / before, (c.1[k] - b.1[k]) / after);
        let bend = (on - up) / (before + after);
        up + bend * (before + 2.0 * (v(&stops[at].0)[0] - b.0))
    })
}

/// Between two values that are left and come to at these slopes.
fn hermite([a, b]: [f32; 2], [leaves, comes]: [f32; 2], t: f32) -> f32 {
    let (t2, t3) = (t * t, t * t * t);
    a * (2.0 * t3 - 3.0 * t2 + 1.0) + leaves * (t3 - 2.0 * t2 + t) + b * (3.0 * t2 - 2.0 * t3) + comes * (t3 - t2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worth(lines: &[&str], of: &str, given: &[(&str, f32)]) -> Result<Value, String> {
        let mut library = Library::new(std::path::Path::new("."));
        let names: Vec<&str> = given.iter().map(|(n, _)| *n).collect();
        let mut all = Lines::new(&mut library, &names);
        lines.iter().try_for_each(|l| all.line(l))?;
        let at = all.expression(of)?;
        let mut out = Vec::new();
        all.done().run(&given.iter().map(|(_, v)| plain(*v)).collect::<Vec<_>>(), None, &mut out);
        Ok(out[at])
    }

    #[test]
    fn arithmetic_binds_as_it_is_written() {
        assert_eq!(worth(&[], "1 + 2 * 3 - 4 / 2", &[]).unwrap(), plain(5.0));
        assert_eq!(worth(&[], "-(1 + 2) * 1e-1", &[]).unwrap(), plain(-0.3));
        assert_eq!(worth(&["a = t * 2", "a = a + 1"], "a * [1, 2, 3]", &[("t", 2.0)]).unwrap(), [5.0, 10.0, 15.0]);
        assert_eq!(worth(&[], "[1, 2, 3].y + max(t, 1)", &[("t", 2.0)]).unwrap(), plain(4.0));
    }

    #[test]
    fn a_line_makes_a_function_of_the_lines_after_it() {
        let lines = ["k = 2", "twice(a) = k * a", "wide(a, b) = twice(a) + b", "k = 100"];
        assert_eq!(worth(&lines, "wide(t, 1) + twice(0)", &[("t", 3.0)]).unwrap(), plain(301.0));
        assert!(worth(&["f(a) = f(a)"], "f(1)", &[]).unwrap_err().contains("made of itself"));
        assert!(worth(&["f(a) = a"], "f(1, 2)", &[]).unwrap_err().contains("takes 1 values"));
    }

    #[test]
    fn a_mask_is_held_inside_and_eased() {
        assert_eq!(worth(&[], "remap(t, 1, 3, 10, 20)", &[("t", 2.0)]).unwrap(), plain(15.0));
        assert_eq!(worth(&[], "smooth(t, 0, 1)", &[("t", 4.0)]).unwrap(), plain(1.0));
        assert_eq!(worth(&[], "bell(t, 4, 1) + bell(1, 1, 3)", &[("t", 4.0)]).unwrap(), plain(2.0));
        // Runs down as well as up.
        assert_eq!(worth(&[], "remap(t, 1, 0)", &[("t", 0.25)]).unwrap(), plain(0.75));
        assert_eq!(worth(&[], "ramp(t, 0, 0, 0.5, 1, 1, [3, 1, 1])", &[("t", 0.75)]).unwrap(), [2.0, 1.0, 1.0]);
    }

    #[test]
    fn a_curve_goes_round_through_what_was_measured() {
        let at = |x: f32| worth(&[], "curve(x, 0, 0, 1, 1, 3, 9, 4, 16)", &[("x", x)]).expect("a curve")[0];
        for x in [0.0, 0.4, 1.0, 1.7, 2.5, 3.0, 3.9, 4.0] {
            assert!((at(x) - x * x).abs() < 1e-4, "{x}: {}", at(x));
        }
        assert_eq!((at(-1.0), at(9.0)), (0.0, 16.0));
    }

    #[test]
    fn a_hue_turns_all_the_way_round() {
        let c = [0.4, 0.2, 0.1];
        for turn in [0.0, 1.0] {
            let back = graded(c, turn, 1.0, 1.0);
            assert!(back.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-6), "{back:?}");
        }
        let green = graded([1.0, 0.0, 0.0], 1.0 / 3.0, 1.0, 1.0);
        assert!(green[1] > 0.99 && green[0] < 0.01 && green[2] < 0.01, "{green:?}");
    }

    #[test]
    fn what_is_wrong_is_said_with_the_line_it_is_in() {
        for (text, why) in [("a + 1", "nothing is called `a`"), ("noise(3)", "told where"), ("smooth(1)", "takes"), ("(1 + 2", "missing"), ("1 2", "after the end")] {
            let error = worth(&[], text, &[]).unwrap_err();
            assert!(error.contains(why) && error.contains(text), "{error}");
        }
    }
}
