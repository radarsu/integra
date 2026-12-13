//! The arithmetic an effect file may write in place of a number (`"=heat * 2 + 0.5"`): numbers,
//! names (the effect's params, `size`, `duration`, `pi`, and its inputs), `+ - * / ^`, brackets,
//! and `min max clamp mix pow sqrt abs floor ceil round sin cos` (angles in degrees).
//!
//! An expression of params alone is worked out once, when the library is read: nothing of it
//! reaches a frame. One naming an **input** (`crate::Inputs`: a number its player hands over as it
//! plays, a channel's progress) is kept as a [`Formula`], its params put in and its inputs named
//! by their place among the effect's ([`Expr::bind`], [`Expr::slots`]), and worked out as each
//! instance is played: a tree of a few nodes, walked once a layer a frame.

/// The functions an `"=..."` may call, each as it is written and what it gives: what an unknown
/// one is held against, and what a tool lists.
pub const FUNCTIONS: [(&str, &str); 12] = [
    ("min(a, b, ...)", "the least of them"),
    ("max(a, b, ...)", "the most of them"),
    ("clamp(v, lo, hi)", "v, no less than lo and no more than hi"),
    ("mix(a, b, t)", "from a (t = 0) to b (t = 1)"),
    ("pow(a, b)", "a to the power b (as a ^ b)"),
    ("sqrt(a)", "its square root"),
    ("abs(a)", "without its sign"),
    ("floor(a)", "the whole number at or under it"),
    ("ceil(a)", "the whole number at or over it (a count worked out from a param)"),
    ("round(a)", "the nearest whole number"),
    ("sin(a)", "the sine of a degrees"),
    ("cos(a)", "the cosine of a degrees"),
];

/// A function's name, from how it is written.
fn function_name(written: &str) -> &str {
    written.split('(').next().unwrap_or(written)
}

/// How many values function `name` takes (`None`: any number, one at least).
fn arity(name: &str) -> Option<Option<usize>> {
    Some(match name {
        "min" | "max" => None,
        "clamp" | "mix" => Some(3),
        "pow" => Some(2),
        "sqrt" | "abs" | "floor" | "ceil" | "round" | "sin" | "cos" => Some(1),
        _ => return None,
    })
}

/// An expression as it was written, parsed ([`parse`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    /// A param, `size`, `duration` or an input, by name.
    Name(String),
    /// An input by its place among the effect's inputs ([`Expr::slots`]).
    Slot(u8),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Pow(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

/// `source` worked out, its names looked up by `name`.
pub fn eval(source: &str, name: &dyn Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
    let value = parse(source)?.value(name)?;
    if !value.is_finite() {
        return Err(format!("`{source}` is not a number ({value})"));
    }
    Ok(value)
}

/// `source` parsed: its functions known and given as many values as they take.
pub fn parse(source: &str) -> Result<Expr, String> {
    let mut parser = Parser { text: source.as_bytes(), at: 0 };
    let expr = parser.sum()?;
    parser.space();
    if parser.at < parser.text.len() {
        return Err(format!("`{source}`: what is `{}`?", &source[parser.at..]));
    }
    Ok(expr)
}

impl Expr {
    /// Worked out, its names looked up by `name` (a slot is none of them: an error).
    pub fn value(&self, name: &dyn Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
        let two = |a: &Expr, b: &Expr| Ok::<_, String>((a.value(name)?, b.value(name)?));
        Ok(match self {
            Expr::Number(n) => *n,
            Expr::Name(n) => name(n)?,
            Expr::Slot(slot) => return Err(format!("input {slot} is had only as it plays")),
            Expr::Neg(a) => -a.value(name)?,
            Expr::Add(a, b) => two(a, b).map(|(a, b)| a + b)?,
            Expr::Sub(a, b) => two(a, b).map(|(a, b)| a - b)?,
            Expr::Mul(a, b) => two(a, b).map(|(a, b)| a * b)?,
            Expr::Div(a, b) => two(a, b).map(|(a, b)| a / b)?,
            Expr::Pow(a, b) => two(a, b).map(|(a, b)| a.powf(b))?,
            Expr::Call(f, args) => call(f, &args.iter().map(|a| a.value(name)).collect::<Result<Vec<f64>, String>>()?)?,
        })
    }

    /// Worked out with its inputs at `slots` (an input past them is 0; what is not a number is 0).
    pub fn at(&self, slots: &[f32]) -> f32 {
        let v = self.run(slots);
        if v.is_finite() { v as f32 } else { 0.0 }
    }

    fn run(&self, slots: &[f32]) -> f64 {
        match self {
            Expr::Number(n) => *n,
            Expr::Name(_) => 0.0,
            Expr::Slot(slot) => slots.get(*slot as usize).copied().unwrap_or(0.0) as f64,
            Expr::Neg(a) => -a.run(slots),
            Expr::Add(a, b) => a.run(slots) + b.run(slots),
            Expr::Sub(a, b) => a.run(slots) - b.run(slots),
            Expr::Mul(a, b) => a.run(slots) * b.run(slots),
            Expr::Div(a, b) => a.run(slots) / b.run(slots),
            Expr::Pow(a, b) => a.run(slots).powf(b.run(slots)),
            Expr::Call(f, args) => call(f, &args.iter().map(|a| a.run(slots)).collect::<Vec<f64>>()).unwrap_or(f64::NAN),
        }
    }

    /// Every name it says, each once, in the order it says them.
    pub fn names(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        self.visit(&mut |e| {
            if let Expr::Name(n) = e
                && !out.contains(&n.as_str())
            {
                out.push(n);
            }
        });
        out
    }

    fn visit<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        f(self);
        match self {
            Expr::Neg(a) => a.visit(f),
            Expr::Add(a, b) | Expr::Sub(a, b) | Expr::Mul(a, b) | Expr::Div(a, b) | Expr::Pow(a, b) => {
                a.visit(f);
                b.visit(f);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.visit(f)),
            _ => {}
        }
    }

    fn map(self, f: &mut dyn FnMut(Expr) -> Result<Expr, String>) -> Result<Expr, String> {
        let mut inner = |e: Box<Expr>| e.map(f).map(Box::new);
        let mapped = match self {
            Expr::Neg(a) => Expr::Neg(inner(a)?),
            Expr::Add(a, b) => Expr::Add(inner(a)?, inner(b)?),
            Expr::Sub(a, b) => Expr::Sub(inner(a)?, inner(b)?),
            Expr::Mul(a, b) => Expr::Mul(inner(a)?, inner(b)?),
            Expr::Div(a, b) => Expr::Div(inner(a)?, inner(b)?),
            Expr::Pow(a, b) => Expr::Pow(inner(a)?, inner(b)?),
            Expr::Call(name, args) => Expr::Call(name, args.into_iter().map(|a| a.map(f)).collect::<Result<_, _>>()?),
            other => other,
        };
        f(mapped)
    }

    /// With every name `known` has a number for put in as that number (a param), the rest (its
    /// inputs) left as names.
    pub fn bind(self, known: &dyn Fn(&str) -> Result<Option<f64>, String>) -> Result<Expr, String> {
        self.map(&mut |e| match e {
            Expr::Name(n) => Ok(known(&n)?.map_or(Expr::Name(n), Expr::Number)),
            other => Ok(other),
        })
    }

    /// With every name put as its place among `inputs` (a name that is none of them: an error).
    pub fn slots(self, inputs: &[&str]) -> Result<Expr, String> {
        self.map(&mut |e| match e {
            Expr::Name(n) => match inputs.iter().position(|i| *i == n) {
                Some(slot) => Ok(Expr::Slot(slot as u8)),
                None => Err(crate::expand::unknown("input", &n, inputs.iter().copied())),
            },
            other => Ok(other),
        })
    }
}

/// Written back as an author would (brackets round every operation: what it says, not how it
/// looked).
impl std::fmt::Display for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Expr::Number(n) => {
                let tidy = (n * 1e9).round() / 1e9;
                if tidy < 0.0 { write!(f, "(0 - {})", -tidy) } else { write!(f, "{tidy}") }
            }
            Expr::Name(n) => write!(f, "{n}"),
            Expr::Slot(s) => write!(f, "${s}"),
            Expr::Neg(a) => write!(f, "(0 - {a})"),
            Expr::Add(a, b) => write!(f, "({a} + {b})"),
            Expr::Sub(a, b) => write!(f, "({a} - {b})"),
            Expr::Mul(a, b) => write!(f, "({a} * {b})"),
            Expr::Div(a, b) => write!(f, "({a} / {b})"),
            Expr::Pow(a, b) => write!(f, "({a} ^ {b})"),
            Expr::Call(name, args) => {
                write!(f, "{name}(")?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{a}")?;
                }
                write!(f, ")")
            }
        }
    }
}

fn call(word: &str, args: &[f64]) -> Result<f64, String> {
    Ok(match (word, args) {
        ("min", [a, rest @ ..]) => rest.iter().fold(*a, |m, v| m.min(*v)),
        ("max", [a, rest @ ..]) => rest.iter().fold(*a, |m, v| m.max(*v)),
        ("clamp", [v, lo, hi]) => v.max(*lo).min(*hi),
        ("mix", [a, b, t]) => a + (b - a) * t,
        ("pow", [a, b]) => a.powf(*b),
        ("sqrt", [a]) => a.sqrt(),
        ("abs", [a]) => a.abs(),
        ("floor", [a]) => a.floor(),
        ("ceil", [a]) => a.ceil(),
        ("round", [a]) => a.round(),
        ("sin", [a]) => a.to_radians().sin(),
        ("cos", [a]) => a.to_radians().cos(),
        _ => return Err(format!("`{word}` does not take {} values", args.len())),
    })
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.text.get(self.at).is_some_and(|c| c.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let hit = self.text.get(self.at) == Some(&c);
        if hit {
            self.at += 1;
        }
        hit
    }

    fn sum(&mut self) -> Result<Expr, String> {
        let mut value = self.product()?;
        loop {
            if self.eat(b'+') {
                value = Expr::Add(Box::new(value), Box::new(self.product()?));
            } else if self.eat(b'-') {
                value = Expr::Sub(Box::new(value), Box::new(self.product()?));
            } else {
                return Ok(value);
            }
        }
    }

    fn product(&mut self) -> Result<Expr, String> {
        let mut value = self.signed()?;
        loop {
            if self.eat(b'*') {
                value = Expr::Mul(Box::new(value), Box::new(self.signed()?));
            } else if self.eat(b'/') {
                value = Expr::Div(Box::new(value), Box::new(self.signed()?));
            } else {
                return Ok(value);
            }
        }
    }

    fn signed(&mut self) -> Result<Expr, String> {
        if self.eat(b'-') {
            return Ok(Expr::Neg(Box::new(self.signed()?)));
        }
        let base = self.atom()?;
        if self.eat(b'^') { Ok(Expr::Pow(Box::new(base), Box::new(self.signed()?))) } else { Ok(base) }
    }

    fn atom(&mut self) -> Result<Expr, String> {
        self.space();
        let rest = std::str::from_utf8(&self.text[self.at..]).map_err(|e| e.to_string())?;
        if self.eat(b'(') {
            let value = self.sum()?;
            return if self.eat(b')') { Ok(value) } else { Err("a `(` is not closed".into()) };
        }
        let digits = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
        if digits > 0 {
            self.at += digits;
            return rest[..digits].parse().map(Expr::Number).map_err(|_| format!("`{}` is not a number", &rest[..digits]));
        }
        let letters = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
        if letters == 0 {
            return Err(if rest.is_empty() { "it ends where a value should be".into() } else { format!("what is `{rest}`?") });
        }
        let word = &rest[..letters];
        self.at += letters;
        if !self.eat(b'(') {
            return Ok(if word == "pi" { Expr::Number(std::f64::consts::PI) } else { Expr::Name(word.to_string()) });
        }
        let mut args = Vec::new();
        if !self.eat(b')') {
            loop {
                args.push(self.sum()?);
                if self.eat(b')') {
                    break;
                }
                if !self.eat(b',') {
                    return Err(format!("`{word}(`: a `,` or `)` is missing"));
                }
            }
        }
        match arity(word) {
            None => {
                let names: Vec<&str> = FUNCTIONS.iter().map(|f| function_name(f.0)).collect();
                Err(format!("no function `{word}` ({})", names.join(", ")))
            }
            Some(Some(n)) if args.len() != n => Err(format!("`{word}` does not take {} values", args.len())),
            Some(None) if args.is_empty() => Err(format!("`{word}` does not take 0 values")),
            Some(_) => Ok(Expr::Call(word.to_string(), args)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{eval, parse};

    fn names(name: &str) -> Result<f64, String> {
        match name {
            "heat" => Ok(2.0),
            "size" => Ok(1.5),
            other => Err(format!("no `{other}`")),
        }
    }

    #[test]
    fn arithmetic_names_and_functions_work_out() {
        for (source, value) in [
            ("1 + 2 * 3", 7.0),
            ("(1 + 2) * 3", 9.0),
            ("-heat ^ 2", -4.0),
            ("heat * size - 0.5", 2.5),
            ("mix(1, 3, 0.25)", 1.5),
            ("clamp(heat, 0, 1) + max(1, 2, 3) + min(4, size)", 5.5),
            ("round(2.4) + sqrt(16) / 2", 4.0),
            ("sin(90) + cos(180)", 0.0),
            ("2 * pi", std::f64::consts::TAU),
        ] {
            let got = eval(source, &names).unwrap();
            assert!((got - value).abs() < 1e-9, "{source} = {got}, not {value}");
        }
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (source, says) in [("heat +", "ends"), ("hot * 2", "no `hot`"), ("2 $ 3", "what is"), ("pow(2)", "does not take"), ("(1 + 2", "not closed"), ("1 / 0", "not a number"), ("frob(1)", "no function")] {
            let error = eval(source, &names).err().unwrap_or_else(|| panic!("{source} worked out"));
            assert!(error.contains(says), "{source}: {error}");
        }
    }

    /// An expression naming an input keeps it: its params put in, it is written back and read
    /// again as the same, and worked out with the input's value as it plays.
    #[test]
    fn an_input_is_kept_and_worked_out_as_it_plays() {
        let known = |n: &str| Ok(names(n).ok());
        let bound = parse("heat * progress + max(0, size - progress)").unwrap().bind(&known).unwrap();
        assert_eq!(bound.names(), vec!["progress"]);
        let again = parse(&bound.to_string()).unwrap();
        assert_eq!(again, bound, "{bound}");
        let formula = again.slots(&["tint", "progress"]).unwrap();
        assert!((formula.at(&[0.0, 0.5]) - (1.0 + 1.0)).abs() < 1e-6);
        assert!((formula.at(&[0.0, 1.0]) - (2.0 + 0.5)).abs() < 1e-6);
        assert!(parse("-heat + 1").unwrap().bind(&known).unwrap().to_string().contains("0 - "));
        assert!(parse("speed * 2").unwrap().slots(&["progress"]).unwrap_err().contains("no input `speed`"));
    }
}
