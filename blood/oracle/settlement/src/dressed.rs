//! What a planned town looks like dressed, as hashes: what the lines `dressed`, `set`, `drawn` and `form` of
//! `../../settlement/testdata/golden.txt` hold.

use integra_settlement::draw::{self, Glow, MeshVertex};
use integra_settlement::dressing::{Flame, MarkKind};
use integra_settlement::{Decor, Dressed, Planned, Settlement, Shape, Style, preview};
use integra_spatial::Hull;
use integra_terrain::preview::Image;

use crate::Digest;

impl Digest {
    /// Floats with one zero: which of two zeros a `min` answers is the target's own.
    fn zs(&mut self, xs: &[f32]) {
        xs.iter().for_each(|&x| self.f(x + 0.0));
    }
    fn text(&mut self, s: &str) {
        self.word(s.len() as u64);
        s.bytes().for_each(|b| self.word(b as u64));
    }
    fn drawn_hull(&mut self, h: &Hull) {
        self.zs(&h.bounds.min.into_array());
        self.zs(&h.bounds.max.into_array());
        for c in h.cuts() {
            self.zs(&c.normal.into_array());
            self.zs(&[c.offset]);
        }
    }
    fn mesh(&mut self, vertices: &[MeshVertex], indices: &[u32]) {
        self.word(vertices.len() as u64);
        for v in vertices {
            self.zs(&v.position);
            self.zs(&v.normal);
            self.zs(&v.color);
            self.zs(&[v.u, v.rise, v.ground]);
            self.zs(&[v.height, v.ends[0], v.ends[1]]);
            self.words(&[v.material as u32, v.along_level as u32, v.seed, v.indoors as u32]);
        }
        self.words(indices);
    }
}

/// The beams, and everything else of the decor: which it is, where, of what, on what.
fn decor(all: &[Decor]) -> [u64; 2] {
    let (mut beams, mut others) = (Digest::new(), Digest::new());
    for (i, own) in all.iter().enumerate() {
        let d = match own.shape {
            Shape::Beam { a, b, width, height, mitre } => {
                beams.zs(&a);
                beams.zs(&b);
                beams.zs(&[width, height]);
                beams.zs(&mitre);
                &mut beams
            }
            Shape::Box { min, max } => {
                others.zs(&min);
                others.zs(&max);
                &mut others
            }
            Shape::Tube { a, b, radius } => {
                others.zs(&a);
                others.zs(&b);
                others.zs(&[radius]);
                &mut others
            }
        };
        d.words(&[i as u32, own.material as u32, own.piece, own.soft as u32, own.furnishing as u32]);
    }
    [beams.0, others.0]
}

/// The pieces drawn with another hull, and the fights left once settled.
fn settled(town: &Settlement, dressed: &Dressed) -> [u64; 2] {
    let (mut hulls, mut fights) = (Digest::new(), Digest::new());
    for (piece, hull) in &dressed.drawn {
        hulls.word(*piece as u64);
        hulls.drawn_hull(hull);
    }
    for f in draw::fights(town, dressed, &|_| true) {
        for k in 0..2 {
            let side = &f.between[k];
            fights.words(&[side.building, side.piece, side.decor.unwrap_or(u32::MAX), side.material as u32]);
            fights.zs(&f.planes[k].normal.into_array());
            fights.zs(&[f.planes[k].offset]);
        }
        fights.zs(&f.at);
        fights.zs(&[f.area, f.gap]);
    }
    [hulls.0, fights.0]
}

/// The kits and sashes, and the detail meshes; what the set dressing gives off, lights, marks and counts.
fn set(dressed: &Dressed) -> [u64; 3] {
    let (mut kits, mut details, mut given) = (Digest::new(), Digest::new(), Digest::new());
    for k in &dressed.kits {
        kits.text(&k.kit);
        kits.zs(&k.place.at);
        kits.zs(&[k.place.yaw, k.place.scale]);
        for (slot, material) in &k.slots {
            kits.text(slot);
            kits.word(*material as u64);
        }
        kits.words(&[k.piece, k.soft as u32]);
    }
    for (window, [left, right]) in &dressed.sashes {
        kits.words(&[*window, left.start, left.end, right.start, right.end]);
    }
    kits.words(&dressed.covered);
    for own in &dressed.details {
        own.lods.0.iter().for_each(|m| details.mesh(&m.vertices, &m.indices));
        details.zs(&own.until);
        details.words(&[own.piece, own.soft as u32]);
    }
    for e in &dressed.emitters {
        given.text(&e.effect);
        given.zs(&e.at);
        given.zs(&[e.size]);
        given.words(&[e.seed, e.piece]);
    }
    for l in &dressed.lights {
        given.zs(&l.at);
        given.zs(&[l.size]);
        given.word(match l.flame { Flame::Paper => 0, Flame::Fire => 1, Flame::Lamp => 2 });
    }
    for m in &dressed.marks {
        given.word(match m.kind { MarkKind::Dirt => 0, MarkKind::Stain => 1, MarkKind::Wear => 2, MarkKind::Shore => 3 });
        given.zs(&m.center);
        given.zs(&m.normal);
        given.zs(&m.color);
        given.zs(&[m.width, m.height, m.opacity]);
        given.word(m.seed as u64);
    }
    for p in &dressed.props {
        given.word(p.rule as u64);
        given.zs(&p.at);
    }
    [kits.0, given.0, details.0]
}

fn glow(d: &mut Digest, g: &Glow) {
    d.zs(&g.at);
    d.zs(&[g.size]);
    d.word(g.indoors as u64);
}

fn boxes(d: &mut Digest, all: &[draw::DrawBox]) {
    for b in all {
        d.zs(&b.min);
        d.zs(&b.max);
        d.zs(&[b.shade, b.ground]);
        d.words(&[b.material as u32, b.piece, b.seed, b.indoors as u32]);
    }
}

/// What is drawn of it: its boxes (its windows closed, and one held half open), its mesh, its stand-in from far off and
/// the picture of it from above; its lamps, its soot, its chunks and where its light is sampled.
fn drawn(town: &Settlement, dressed: &Dressed, land: &integra_terrain::Land) -> [u64; 5] {
    let looks = draw::looks(town);
    let mut out = [(); 5].map(|_| Digest::new());
    boxes(&mut out[0], &draw::boxes(town, dressed, &|_| true));
    for w in 0..town.windows.len() as u32 {
        let Some(sashes) = draw::window_sashes(town, dressed, w) else { continue };
        sashes.iter().for_each(|s| boxes(&mut out[0], s));
        boxes(&mut out[0], &draw::open_window(town, w, &sashes, 0.5));
    }
    let (vertices, indices) = draw::mesh(town, dressed, &looks, &|_| true);
    out[1].mesh(&vertices, &indices);
    let all: Vec<u32> = (0..town.buildings.len() as u32).collect();
    let (far, indices_far) = draw::proxy(town, &all, &looks, 1.2, &|p| p % 7 != 0);
    out[2].mesh(&far, &indices_far);
    let [x0, z0, x1, z1] = land.frame().bounds();
    let [width, height] = [x1 - x0, z1 - z0].map(|m| (m * 2.0) as u32);
    let mut image = Image { width, height, pixels: vec![128; (width * height * 4) as usize] };
    preview::draw(town, dressed, &mut image, [x0, z0, x1, z1], 2.0);
    image.pixels.iter().for_each(|&p| out[3].word(p as u64));
    let rest = &mut out[4];
    draw::lamps(town, dressed, &looks, &|_| true).iter().for_each(|g| glow(rest, g));
    for s in draw::soot(town, &looks) {
        rest.zs(&s.center);
        rest.zs(&s.out);
        rest.zs(&[s.width, s.height, s.strength]);
    }
    for held in [false, true] {
        for (centre, of) in draw::chunks(town, 48.0, held) {
            rest.zs(&centre);
            rest.words(&of);
        }
    }
    draw::light_samples(&vertices, &indices).iter().for_each(|p| rest.zs(p));
    out.map(|d| d.0)
}

fn line(of: &str, name: &str, hashes: &[u64]) {
    println!("{of} {name} {}", hashes.iter().map(|h| format!("{h:016x}")).collect::<Vec<_>>().join(" "));
}

/// Its lines: dressed whole.
pub fn print(of: &str, Planned { town, land }: &Planned, style: &dyn Style) {
    let all: Vec<u32> = (0..town.buildings.len() as u32).collect();
    let dressed = town.dress(style, land, &all);
    let ([beams, others], [hulls, fights]) = (decor(&dressed.decor), settled(town, &dressed));
    line(of, "dressed", &[beams, others, hulls, fights]);
    line(of, "set", &set(&dressed));
    line(of, "drawn", &drawn(town, &dressed, land));
}

/// A line for each form its buildings have (`form_of`), in the order they are met: its buildings' pieces, their decor
/// each dressed alone, their kits and detail meshes, and their meshes.
pub fn print_forms(of: &str, Planned { town, land }: &Planned, style: &dyn Style, form_of: &dyn Fn(&Settlement, u32) -> Option<String>) {
    let looks = draw::looks(town);
    let mut forms: Vec<(String, [Digest; 4])> = Vec::new();
    for b in 0..town.buildings.len() as u32 {
        let Some(form) = form_of(town, b) else { continue };
        if !forms.iter().any(|(own, _)| *own == form) {
            forms.push((form.clone(), [(); 4].map(|_| Digest::new())));
        }
        let (_, out) = forms.iter_mut().find(|(own, _)| *own == form).unwrap();
        town.buildings[b as usize].pieces(town).iter().for_each(|p| crate::piece(&mut out[0], p));
        let dressed = town.dress(style, land, &[b]);
        decor(&dressed.decor).into_iter().chain(settled(town, &dressed)).for_each(|h| out[1].word(h));
        set(&dressed).into_iter().for_each(|h| out[2].word(h));
        let (vertices, indices) = draw::mesh(town, &dressed, &looks, &|_| true);
        out[3].mesh(&vertices, &indices);
        boxes(&mut out[3], &draw::boxes(town, &dressed, &|_| true));
    }
    for (form, out) in forms {
        line(of, &format!("form {form}"), &out.map(|d| d.0));
    }
}
