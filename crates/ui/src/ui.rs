//! A loaded document ([`Ui`]): its retained layout and node state, the frame that lays it out,
//! places its labels and paints it, and the pictures and glyphs it keeps in its atlas.
//!
//! **A frame costs what changed.** The document is painted in pieces ([`kept`]): a frame compares
//! what it binds with the last one's, and a piece none of whose values, places or animations moved
//! is not looked at, its quads, reports and warnings standing as they were. So an interface where
//! nothing moves costs the comparison, however much it shows.
//!
//! **One form at a time.** A document's other forms ([`crate::screens`]) are loaded with it; the frame
//! lays out the one its screen shows, and where another takes over, the nodes both have carry on as
//! they were (a bar at its value, an entrance played).

use std::collections::HashMap;
use std::fmt;

use crate::attention::{self, Moment, Mood};
use crate::doc::{Cond, Document, Loaded, Node, Num};
use crate::screens::{Screen, Screens, Shown};
use crate::text::Font;
use crate::value::{Lookup, Resolved};
use crate::{Atlas, AtlasReport, Paint, Report, TextReport, Value, Values, doc};

mod draw;
mod kept;
mod labels;
mod layout;
mod paint;
mod pictures;

use kept::{Kept, Quads, Reports};
use labels::Labels;
use layout::{Laid, Shapes};
use paint::{NodeState, Painter};
use pictures::{Glyphs, Icon, Picture, icon};

#[derive(Debug)]
pub struct UiError(pub String);

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UiError {}

/// A loaded document and everything it keeps between frames.
pub struct Ui {
    /// The document's forms, which of them a screen shows, and the one it shows now.
    forms: Vec<Document>,
    screens: Screens,
    form: usize,
    /// Physical pixels to a CSS pixel of the screen it is drawn on.
    density: f32,
    fonts: Vec<(String, Font)>,
    /// The document's icons, by their paths, in its order, and the place of each by its path.
    icon_names: Vec<String>,
    icons: Vec<Icon>,
    icon_at: HashMap<String, usize>,
    atlas: Atlas,
    glyphs: Glyphs,
    /// Pictures the program handed over ([`Ui::set_image`]), by name.
    pictures: HashMap<String, Picture>,
    /// The document's bindings found among the values, kept while the values' names stay.
    resolved: Resolved,
    /// Animation state, one per distinct node key (nodes sharing a key share it:
    /// [`Node::state`](doc::Node::state)).
    state: Vec<NodeState>,
    /// Where the labels go (none in a document without labels).
    labels: Option<Labels>,
    /// The moment as last told ([`Ui::attend`]), and how each node with an `attention` stands.
    mood: Mood,
    stances: Vec<attention::State>,
    /// The layout, kept from frame to frame on the same viewport.
    layout: Option<Laid>,
    /// Shaped text: one that comes back (a cooldown's seconds) is not shaped again.
    shapes: Shapes,
    /// What is painted again only when it changes.
    kept: Kept,
    quads: Quads,
    reports: Reports,
    report: Report,
    clock: f32,
    /// Frames painted, this one included.
    frames: u64,
    /// Which pictures of the atlas quads made before now still show: another number once some are
    /// let go of, or it grows, or an icon or a picture is handed over.
    pictured: u64,
}

const ATLAS_SIZE: u32 = 1024;

impl Ui {
    /// Load the document at `path` and the fonts and icons it names (paths relative to the
    /// document), all through `files`.
    pub fn load(path: &str, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Ui, UiError> {
        let fail = |what: String| UiError(format!("{path}: {what}"));
        let Loaded { fonts: named, icons: icon_names, screens, forms } = doc::load(path, files).map_err(fail)?;
        let dir = path.rfind('/').map_or("", |i| &path[..=i]);
        let resolve = |src: &str| format!("{dir}{src}");

        let mut fonts = Vec::new();
        for spec in &named {
            let bytes = files(&resolve(&spec.src)).ok_or_else(|| fail(format!("font {} not found", spec.src)))?;
            let font = Font::load(bytes).map_err(|e| fail(format!("font {}: {e}", spec.src)))?;
            fonts.push((spec.name.clone(), font));
        }
        if fonts.is_empty() && forms.iter().any(|doc| doc.nodes[0].has_text) {
            return Err(fail("text needs a font: name one in `fonts`".into()));
        }
        let mut icons = Vec::with_capacity(icon_names.len());
        for src in &icon_names {
            icons.push(match files(&resolve(src)) {
                Some(bytes) => Icon::had(icon(src, &bytes).map_err(fail)?),
                None => Icon::missing(),
            });
        }
        let doc = &forms[0];
        Ok(Ui {
            icon_at: icon_names.iter().enumerate().map(|(i, src)| (src.clone(), i)).collect(),
            icon_names,
            icons,
            state: vec![NodeState::default(); doc.states],
            labels: Labels::of(doc),
            mood: Mood::default(),
            stances: vec![attention::State::default(); doc.tagged],
            kept: Kept::new(doc),
            forms,
            screens,
            form: 0,
            density: 1.0,
            fonts,
            resolved: Resolved::default(),
            atlas: Atlas::new(ATLAS_SIZE),
            glyphs: Glyphs::default(),
            pictures: HashMap::new(),
            layout: None,
            shapes: Shapes::default(),
            quads: Quads::default(),
            reports: Reports::default(),
            report: Report::default(),
            clock: 0.0,
            frames: 0,
            pictured: 0,
        })
    }

    /// Say how the moment stands, `dt` seconds after the last time, before the frame's notices are
    /// told and its document is drawn: into `values`, where both read it ([`attention`]).
    pub fn attend(&mut self, moment: &Moment<'_>, dt: f32, values: &mut Values) {
        self.mood.tell(&self.forms[self.form].attention, moment, dt, values);
    }

    /// Say how many physical pixels of the screen are in a CSS one from the next frame on (a browser's
    /// `devicePixelRatio`; 1 until then): how large it looks, which its form is chosen by
    /// ([`crate::screens`]).
    pub fn set_density(&mut self, density: f32) {
        self.density = density;
    }

    /// Show form `form` from now on: what both have carries on as it was.
    fn take_form(&mut self, form: usize) {
        let (was, now) = (&self.forms[self.form], &self.forms[form]);
        let before: HashMap<&str, &Node> = was.nodes.iter().map(|node| (node.key.as_str(), node)).collect();
        let mut state = vec![NodeState::default(); now.states];
        let mut stances = vec![attention::State::default(); now.tagged];
        for node in &now.nodes {
            let Some(before) = before.get(node.key.as_str()) else { continue };
            state[node.state] = self.state[before.state].clone();
            if let (Some(tag), Some(before)) = (&node.spec.attention, &before.spec.attention) {
                stances[tag.ordinal] = self.stances[before.ordinal];
            }
        }
        (self.state, self.stances) = (state, stances);
        (self.labels, self.kept, self.resolved) = (Labels::of(now), Kept::new(now), Resolved::default());
        (self.layout, self.form) = (None, form);
    }

    /// Lay out, animate and paint one frame on a `width` × `height` physical pixel screen, `dt` seconds
    /// after the last one.
    pub fn frame(&mut self, width: f32, height: f32, values: &Values, dt: f32) -> Paint<'_> {
        let dt = dt.clamp(0.0, 0.25);
        self.clock = (self.clock + dt) % 3600.0;
        self.frames += 1;
        self.atlas.begin_frame(self.frames);
        let viewport = [width.max(1.0), height.max(1.0)];
        let Shown { form, scale } = self.screens.shown(Screen { size: viewport, density: self.density });
        if form != self.form {
            self.take_form(form);
        }

        let doc = &self.forms[self.form];
        let values = self.resolved.lookup(&doc.bindings, values);
        self.reports.begin(std::mem::take(&mut self.report.nodes));
        self.report.sounds.clear();
        self.report.atlas = AtlasReport::default();
        self.quads.begin();

        let kept = &mut self.kept;
        if self.layout.as_ref().is_none_or(|l| (l.viewport, l.scale) != (viewport, scale)) {
            self.layout = Some(Laid::new(doc, &self.fonts, &mut self.shapes, viewport, scale));
            kept.forget();
        }
        let layout = self.layout.as_mut().expect("laid out");
        kept.compare(doc, values, layout);
        layout.restyle(doc, &mut self.state, kept, values, dt);
        layout.update_texts(doc, &self.fonts, &mut self.shapes, &self.state, kept, values);
        layout.lay_out(kept);

        let zones = doc
            .keep_clear
            .iter()
            .map(|z| {
                [
                    z.left.resolve(viewport[0], scale),
                    z.top.resolve(viewport[1], scale),
                    viewport[0] - z.right.resolve(viewport[0], scale),
                    viewport[1] - z.bottom.resolve(viewport[1], scale),
                ]
            })
            .collect();
        let mut painter = Painter {
            doc,
            layout,
            fonts: &self.fonts,
            icons: &mut self.icons,
            icon_at: &self.icon_at,
            atlas: &mut self.atlas,
            glyphs: &mut self.glyphs,
            pictures: &mut self.pictures,
            pictured: &mut self.pictured,
            state: &mut self.state,
            labels: self.labels.as_mut(),
            now: doc.moment.as_ref().map(|slots| slots.read(&doc.attention, values, viewport, scale)),
            stances: &mut self.stances,
            quads: &mut self.quads,
            fresh: Vec::new(),
            reports: &mut self.reports,
            report: &mut self.report,
            warnings: Vec::new(),
            touched: Vec::new(),
            rests: true,
            before: 0,
            values,
            dt,
            clock: self.clock,
            frame: self.frames,
            scale,
            viewport,
            zones,
        };
        painter.fresh = std::mem::take(&mut kept.fresh);
        painter.place_labels(kept);
        painter.paint(kept);
        kept.fresh = std::mem::take(&mut painter.fresh);
        self.quads.finish();
        self.report.nodes = self.reports.finish();
        self.report.viewport = viewport;
        self.report.scale = scale;
        if self.report.form != self.screens.name(self.form) {
            self.report.form = self.screens.name(self.form).to_owned();
        }
        kept.tell(self.frames, layout, &mut self.report.warnings);
        Paint { quads: self.quads.all(), atlas: &self.atlas, sounds: &self.report.sounds }
    }

    /// Hand over (or replace) the picture `image` nodes naming `name` show: `width` × `height`
    /// sRGB RGBA8 pixels with straight alpha, rows top to bottom. Call it when the picture
    /// changes, not every frame: an identical picture costs a comparison, a changed one of the
    /// same size is rewritten in place in the atlas.
    pub fn set_image(&mut self, name: &str, width: u32, height: u32, rgba: &[u8]) {
        assert_eq!(
            rgba.len(),
            width as usize * height as usize * 4,
            "set_image: {width}x{height} RGBA is not {} bytes",
            rgba.len()
        );
        let premultiplied = |p: &[u8; 4]| {
            let a = p[3] as u32;
            [
                ((p[0] as u32 * a + 127) / 255) as u8,
                ((p[1] as u32 * a + 127) / 255) as u8,
                ((p[2] as u32 * a + 127) / 255) as u8,
                p[3],
            ]
        };
        match self.pictures.get_mut(name) {
            Some(picture) if picture.width == width && picture.height == height => {
                // Premultiplied in place, noting the rows that changed: only they are written
                // into the atlas (and uploaded again).
                let row = (width as usize * 4).max(1);
                let mut changed: Option<std::ops::Range<u32>> = None;
                for (y, (from, to)) in rgba.chunks_exact(row).zip(picture.pixels.chunks_exact_mut(row)).enumerate() {
                    let mut differs = false;
                    for (p, q) in from.as_chunks::<4>().0.iter().zip(to.as_chunks_mut::<4>().0) {
                        let p = premultiplied(p);
                        differs |= *q != p;
                        *q = p;
                    }
                    if differs {
                        let y = y as u32;
                        changed = Some(changed.map_or(y..y + 1, |rows| rows.start..y + 1));
                    }
                }
                if let (Some(rows), Some(slot)) = (changed, picture.slot) {
                    self.atlas.write_rows(slot, rows, &picture.pixels);
                }
            }
            // New, or another size: placed in the atlas when next drawn (the old slot is let go
            // of once it is the least lately drawn).
            _ => {
                let pixels = rgba.as_chunks::<4>().0.iter().flat_map(premultiplied).collect();
                self.pictures.insert(name.to_owned(), Picture { width, height, pixels, slot: None });
                self.pictured += 1;
            }
        }
    }

    /// The icons the document names that it does not have yet (the resolver had none of them
    /// when it loaded), each as the document names it.
    pub fn missing_icons(&self) -> impl Iterator<Item = &str> {
        self.named(|icon| icon.is_missing())
    }

    /// Of [`Ui::missing_icons`], those a frame would have drawn: what to have first.
    pub fn wanted_icons(&self) -> impl Iterator<Item = &str> {
        self.named(|icon| icon.is_wanted())
    }

    fn named(&self, which: impl Fn(&Icon) -> bool) -> impl Iterator<Item = &str> {
        self.icon_names.iter().zip(&self.icons).filter(move |(_, icon)| which(icon)).map(|(src, _)| src.as_str())
    }

    /// Hand over icon `src` (as the document names it, one of [`Ui::missing_icons`]) now that it
    /// is had: drawn from the next frame on. Refused if it is not one of those, or not an SVG (then
    /// it is waited for no more).
    pub fn add_icon(&mut self, src: &str, bytes: &[u8]) -> Result<(), UiError> {
        let Some(waiting) = self.icon_at.get(src).map(|&i| &mut self.icons[i]).filter(|icon| icon.is_missing()) else {
            return Err(UiError(format!("icon {src}: not one the document waits for")));
        };
        self.pictured += 1;
        match icon(src, bytes) {
            Ok(tree) => *waiting = Icon::had(tree),
            Err(e) => {
                *waiting = Icon::refused();
                return Err(UiError(e));
            }
        }
        Ok(())
    }

    /// The last frame's layout and warnings.
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// The texts the last frame showed, in the order they were painted: what each says, how large its
    /// letters are and how opaque (an entrance under way and what the moment dims apart).
    pub fn texts(&self) -> Vec<TextReport> {
        let mut texts = Vec::new();
        if let Some(layout) = &self.layout {
            self.texts_in(layout, 0, 1.0, &mut texts);
        }
        texts
    }

    /// Add to `texts` those of node `at` and of what is under it, in what is `opacity` opaque.
    fn texts_in(&self, layout: &Laid, at: usize, opacity: f32, texts: &mut Vec<TextReport>) {
        let node = &self.forms[self.form].nodes[at];
        let state = &self.state[node.state];
        let opacity = opacity * state.opacity();
        let out = node.spec.style.display == doc::Display::None || node.spec.present.is_some() && !state.staying;
        if !node.has_text || out || opacity <= paint::SEEN {
            return;
        }
        if node.text.is_some() {
            let text = &layout.texts[node.text_ordinal];
            texts.push(TextReport { node: node.key.clone(), text: text.string.clone(), size: text.px, opacity });
            return;
        }
        let mut child = at + 1;
        while child < node.end {
            self.texts_in(layout, child, opacity, texts);
            child = self.forms[self.form].nodes[child].end;
        }
    }

    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }
}

/// The value `bound` names this frame; a warning when there is none.
fn bound<'a>(values: Lookup<'a>, bound: &doc::Bound, warnings: &mut Vec<String>) -> Option<&'a Value> {
    let value = values.get(bound);
    if value.is_none() {
        warnings.push(format!("no value for `${}`", bound.name));
    }
    value
}

fn number(n: &Num, values: Lookup<'_>, warnings: &mut Vec<String>) -> f32 {
    match n {
        Num::Const(c) => *c,
        Num::Bind(b) => bound(values, b, warnings).map_or(0.0, |v| v.number() as f32),
    }
}

fn condition(c: &Cond, values: Lookup<'_>, warnings: &mut Vec<String>) -> bool {
    c.holds(bound(values, &c.bound, warnings))
}

#[cfg(test)]
mod tests;
