//! What the Rust engine's text says (parley, harfrust, ICU4X and ab_glyph, through `integra_ui::text`), for
//! `font/golden_tests.blood`: `oracle-font` prints one hash per sweep, `oracle-font tables` writes the
//! Unicode tables, `oracle-font trace <sweep>` one hash per case, `oracle-font show <layout>` one case,
//! `oracle-font bench` the timings.
mod tables;
use ab_glyph::{Font as _, FontArc, Glyph, GlyphId, PxScale, point};
use integra_math::{hash::Fnv64, random::Rng};
use integra_ui::text::{Font, Shaped};
use parley_engine::{Analysis, AnalysisOptions, Analyzer};

const PIECES: [&str; 96] = [
    " ", " ", " ", " ", "  ", "   ", "\n", "\r\n", "\t", "\u{a0}", "\u{ad}", "\u{200b}", "\u{200c}", "\u{200d}", "\u{3000}", "\u{2003}",
    "fi", "fl", "ffi", "office", "AV", "To", "Wave", "Yo.", "WA", "LT", "r.", "P,", "The", "blade", "of", "autumn",
    "shinobi", "waits", "in", "the", "reeds;", "\"Quote\"", "it's", "well-known", "10:45", "1:2:3", "1\u{2044}2", "3/4", "$12.50", "50%", "+3", "(x)",
    "[y]", "a/b", "http://a.b/c?d=e", "é", "e\u{301}", "a\u{323}\u{302}", "Å", "\u{212b}", "\u{1ebf}", "ő", "Zażółć", "gęślą", "n\u{303}", "\u{301}", "–", "—",
    "“q”", "‘s’", "«w»", "…", "!", "?!", "№", "漢字", "。", "「引」", "かな", "ー", "ދވހ", "(އބ)", "ށ 12", "مرحبا",
    "١٢٣", "🔥", "👨\u{200d}👩\u{200d}👧", "🇵🇱", "👍🏽", "\u{202e}", "\u{202d}", "\u{202c}", "\u{2067}", "\u{2066}", "\u{2068}", "\u{2069}", "\u{200f}", "\u{200e}", "привет", "ΑΒγ",
];

fn text(r: &mut Rng, most: u32) -> String {
    (0..1 + r.below(most)).map(|_| PIECES[r.below(96) as usize]).collect()
}

struct Style { px: f32, spacing: f32, wrap: Option<f32> }

fn style(r: &mut Rng) -> Style {
    let px = 8.0 + r.below(160) as f32 * 0.25;
    let spacing = [0.0, 0.0, 0.5, 2.0, -0.25][r.below(5) as usize];
    let wrap = (r.below(3) > 0).then_some(px * (1 + r.below(20)) as f32);
    Style { px, spacing, wrap }
}

struct H(Fnv64);
impl H {
    fn new() -> H { H(Fnv64::new()) }
    fn n(&mut self, x: u64) { self.0.write_u64(x) }
    fn f(&mut self, x: f32) { self.n(x.to_bits() as u64) }
}

fn font(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../../../shinobi-society/data/ui/fonts/SasameSerif-{name}.ttf", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Every character's properties, mirror and canonical split.
fn properties(_: usize) -> u64 {
    let mut h = H::new();
    for c in tables::chars() {
        h.n(tables::properties(c) as u64);
        if let Some((to, kind)) = tables::mirror(c) { h.n((to as u64) << 2 | kind as u64) }
        if let Some((a, b)) = tables::decompose(c) { h.n((a as u64) << 32 | b as u64) }
    }
    h.0.finish()
}

/// Where lines may end and the levels in strings of one character of each line breaking class, each run of like characters
/// and spaces. Left out: characters newer than ICU4X's rules, two blocks parley's directions are behind on, and the dotted circle, after two of which it breaks before
/// a space.
struct Segments { runs: Vec<char>, classes: Vec<char>, analyzer: Analyzer, analysis: Analysis, r: Rng }
impl Segments {
    fn new() -> Segments {
        let (mut runs, mut classes, mut last) = (vec![], vec!['\0'; 64], None);
        for c in tables::chars() {
            let p = tables::properties(c);
            if matches!(tables::line_class(c), 4 | 52) || matches!(c, '\u{1b00}'..='\u{1b7f}' | '\u{1f600}'..='\u{1faff}') { continue }
            if last != Some(p) { runs.push(c); last = Some(p); }
            let class = &mut classes[tables::line_class(c) as usize];
            if *class == '\0' { *class = c }
        }
        classes.retain(|&c| c != '\0');
        Segments { runs, classes, analyzer: Analyzer::new(), analysis: Analysis::new(), r: Rng::seeded(17) }
    }
    fn text(&mut self) -> String {
        let r = &mut self.r;
        (0..2 + r.below(12)).map(|_| match r.below(8) {
            0..=4 => self.classes[r.below(self.classes.len() as u32) as usize],
            5..=6 => self.runs[r.below(self.runs.len() as u32) as usize],
            _ => ' ',
        }).collect()
    }
    /// A case for a reader: each character, whether a line may end before it, whether it starts one, its level.
    fn describe(&mut self) -> String {
        let text = self.text();
        self.analyzer.analyze(&text, &AnalysisOptions::default(), &mut self.analysis);
        text.chars().zip(self.analysis.char_info()).enumerate().map(|(i, (c, info))| {
            let level = self.analysis.bidi_levels().get(i).map_or(0, |l| l.to_u8());
            let wrap = if info.is_soft_wrap_opportunity() { "|" } else { "" };
            let start = if info.is_grapheme_start() { "" } else { "+" };
            format!("{wrap}{start}{:x}/{}/{level}", c as u32, tables::line_class(c))
        }).collect::<Vec<_>>().join(" ")
    }
    fn next(&mut self) -> u64 {
        let text = self.text();
        self.analyzer.analyze(&text, &AnalysisOptions::default(), &mut self.analysis);
        let mut h = H::new();
        for (i, info) in self.analysis.char_info().iter().enumerate() {
            let level = self.analysis.bidi_levels().get(i).map_or(0, |l| l.to_u8());
            h.n((level as u64) << 1 | info.is_soft_wrap_opportunity() as u64);
        }
        h.n(self.analysis.paragraph_level().to_u8() as u64);
        h.0.finish()
    }
}

fn hash_layout(s: &Shaped) -> u64 {
    let mut h = H::new();
    h.n(s.lines.len() as u64);
    for line in &s.lines {
        h.f(line.width);
        h.n(line.glyphs.len() as u64);
        for (id, [x, y]) in &line.glyphs { h.n(id.0 as u64); h.f(x + 0.0); h.f(y + 0.0); }
    }
    for x in [s.width, s.height, s.ascent, s.line_height] { h.f(x) }
    for &c in &s.missing { h.n(c as u64) }
    h.0.finish()
}

/// The glyphs of a font at a few sizes and subpixel offsets; `offset` none is the engine's own rasterising.
fn hash_glyph(font: &Font, raw: &FontArc, id: u16, r: &mut Rng) -> u64 {
    let mut h = H::new();
    h.f(raw.h_advance_unscaled(GlyphId(id)));
    let px = 6.0 + r.below(200) as f32 * 0.25;
    match font.rasterize(GlyphId(id), px) {
        None => h.n(0),
        Some(b) => {
            for x in [b.offset[0], b.offset[1], b.w as f32, b.h as f32] { h.f(x + 0.0) }
            for a in b.rgba.chunks(4) { h.n(a[0] as u64) }
            let grown = b.dilated(r.range(0.0, 3.0));
            for x in [grown.offset[0], grown.offset[1], grown.w as f32, grown.h as f32] { h.f(x + 0.0) }
            for a in grown.rgba.chunks(4) { h.n(a[0] as u64) }
        }
    }
    let at = point(r.below(4) as f32 * 0.25, r.below(4) as f32 * 0.25);
    let scale = PxScale::from(px * (raw.height_unscaled() / raw.units_per_em().unwrap()));
    if let Some(o) = raw.outline_glyph(Glyph { id: GlyphId(id), scale, position: at }) {
        let b = o.px_bounds();
        for x in [b.min.x, b.min.y, b.width(), b.height()] { h.f(x + 0.0) }
        o.draw(|_, _, a| h.n((a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 as u64));
    }
    h.0.finish()
}

fn sweep(name: &str, each: &mut dyn FnMut(usize, u64)) {
    match name {
        "properties" => each(0, properties(0)),
        "segments" => { let mut s = Segments::new(); for i in 0..100_000 { each(i, s.next()) } }
        "layouts" => {
            let fonts = ["Medium", "Bold"].map(|n| Font::load(font(n)).unwrap());
            let mut r = Rng::seeded(23);
            for i in 0..40_000 {
                let (t, s) = (text(&mut r, 14), style(&mut r));
                each(i, hash_layout(&fonts[i % 2].shape(&t, s.px, s.spacing, s.wrap)));
            }
        }
        "glyphs" => {
            let mut r = Rng::seeded(29);
            let mut i = 0;
            for name in ["Medium", "SemiBold", "Bold"] {
                let (f, raw) = (Font::load(font(name)).unwrap(), FontArc::try_from_vec(font(name)).unwrap());
                for _ in 0..4 { for id in 0..raw.glyph_count() as u16 { each(i, hash_glyph(&f, &raw, id, &mut r)); i += 1; } }
            }
        }
        _ => panic!("no sweep {name}"),
    }
}

fn show(index: usize) {
    let mut r = Rng::seeded(23);
    for _ in 0..index { text(&mut r, 14); style(&mut r); }
    let (t, s) = (text(&mut r, 14), style(&mut r));
    show_text(["Medium", "Bold"][index % 2], &t, s);
}

fn show_text(name: &str, t: &str, s: Style) {
    let f = Font::load(font(name)).unwrap();
    println!("{} px {} spacing {} wrap {:?}", t.escape_unicode().to_string().replace("\\u{", "").replace('}', " "), s.px, s.spacing, s.wrap);
    let l = f.shape(t, s.px, s.spacing, s.wrap);
    for line in &l.lines {
        println!("width {}: {}", line.width, line.glyphs.iter().map(|(g, p)| format!("{}@{},{}", g.0, p[0], p[1])).collect::<Vec<_>>().join(" "));
    }
    println!("{} {} {} {} missing {:?}", l.width, l.height, l.ascent, l.line_height, l.missing);
}

fn time(name: &str, each: u64, mut f: impl FnMut()) {
    let mut best = f64::MAX;
    for _ in 0..30 {
        let start = std::time::Instant::now();
        for _ in 0..20 { f() }
        best = best.min(start.elapsed().as_nanos() as f64 / 20.0 / each as f64);
    }
    println!("{name}: {best:.0} ns");
}

const PARAGRAPH: &str = "The blade of autumn waits in the reeds; an office of fine flags waves over the well-known valley. \
    \"To strike at 10:45,\" she said, \"is to strike AWAY from the wind.\" It costs $12.50, or 50% of a day's wage, and it is worth it.";

fn bench() {
    let f = Font::load(font("Medium")).unwrap();
    time("shape a label", 1, || { std::hint::black_box(f.shape("Autumn Blade", 18.0, 0.0, None)); });
    time("shape a paragraph, wrapped", 1, || { std::hint::black_box(f.shape(PARAGRAPH, 16.0, 0.0, Some(320.0))); });
    time("shape mixed directions", 1, || { std::hint::black_box(f.shape("abc שלום (12) مرحبا e\u{301} 漢字 1:2", 16.0, 0.0, Some(200.0))); });
    for px in [18.0, 64.0] {
        time(&format!("rasterise a glyph at {px}"), 431, || for id in 0..431 { std::hint::black_box(f.rasterize(GlyphId(id), px)); });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["tables"] => tables::write(),
        ["bench"] => bench(),
        ["show", i] => show(i.parse().unwrap()),
        ["show", px, wrap, text] => show_text("Medium", text, Style { px: px.parse().unwrap(), spacing: 0.0, wrap: wrap.parse().ok() }),
        ["segments"] => { let mut s = Segments::new(); for _ in 0..100_000 { println!("{}", s.describe()) } }
        ["trace", name] => sweep(name, &mut |_, h| println!("{h}")),
        _ => for name in ["properties", "segments", "layouts", "glyphs"] {
            let mut h = H::new();
            sweep(name, &mut |_, x| h.n(x));
            println!("{name} 0x{:016x}", h.0.finish());
        }
    }
}
