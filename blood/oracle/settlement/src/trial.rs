//! A style that builds what the crate's own does not: every kind of roof in every curve, alone, in bays, abutting a
//! wall and running into another's valley, and one of every solid, hook and thing a dresser places. The same as
//! `../../settlement/trial_tests.blood`'s, drawing the same numbers in the same order.

use std::sync::Arc;

use integra_kernel::Random;
use integra_settlement::draw::{MeshVertex, SMOOTH};
use integra_settlement::forms::roof::{self, Curve, End, Kind, Materials, Rests, Section, Spec, Wing};
use integra_settlement::forms::{self, ALL, Builder, Cut, Frame, Plot, ROUND, WALL};
use integra_settlement::recipe::{Archetype, Choice};
use integra_settlement::planner::Planner;
use integra_settlement::{Dress, Dresser, FormTraits, Lods, Mesh, Placement, Recipe, Role, Settlement, Shape, Style};

pub struct Trial;

const JOINS: [&str; 4] = ["alone", "bays", "abut", "valley"];

/// What a building of this style was built of: read by what dresses it, and by who asks its form.
struct Built {
    form: u32,
    window: u32,
    back: u16,
    front: u16,
    lattice: u16,
    barrel: u16,
    /// Half its width and depth, its walls' height.
    half: [f32; 2],
    height: f32,
    wall: u16,
    frame: u16,
    roof: u16,
}

/// The form building `b` of `town` has: its roof's kind and curve, and how its wings meet.
pub fn form_of(town: &Settlement, b: u32) -> Option<String> {
    let hooks = town.buildings[b as usize].hooks.clone();
    let form = town.hooks[hooks.start as usize..hooks.end as usize].iter().find_map(|h| h.get::<Built>())?.form as usize;
    Some(format!("{}/{}/{}", Kind::names()[form % 7], Curve::names()[form / 7 % 3], JOINS[form / 21]))
}

impl Style for Trial {
    fn check(&self, _: &Recipe) -> Result<(), String> {
        Ok(())
    }
    fn form(&self, _: Option<&str>) -> FormTraits {
        FormTraits { entrance: true, spans_road: false }
    }
    fn furnish(&self, _: &mut Planner) {}
    fn grazed(&self, _: &str) -> bool {
        false
    }
    fn supports(&self, _: &Archetype, _: f32, _: f32) -> Vec<[f32; 4]> {
        Vec::new()
    }
    fn reach(&self, _: &str) -> f32 {
        0.0
    }

    fn build(&self, b: &mut Builder, plot: &Plot, rng: &mut Random) -> u32 {
        let recipe = b.p.recipe;
        let own = &recipe.archetypes[plot.archetype].materials;
        let mut picked = |c: &Choice| recipe.material(c.pick(rng.below(c.names().len() as u32))).unwrap() as u16;
        let [wall, frame, cover, floor, base] = [&own.wall, &own.frame, &own.roof, &own.floor, &own.base].map(&mut picked);
        let form = rng.below(84);
        // Too small a plan for two wings has one.
        let form = if plot.width.min(plot.depth) < 6.0 && form >= 42 { form - 42 } else { form };
        let h = recipe.archetypes[plot.archetype].floor_height.max(3.6);
        let (hw, hd) = (plot.width * 0.5, plot.depth * 0.5);
        let below = forms::foundation(b, plot, base, frame, floor);
        let storey = b.storey([-hw + WALL, 0.0, -hd + WALL], [hw - WALL, h, hd - WALL]);
        let left = b.piece([-hw, 0.0, hd - WALL], [-0.7, h, hd], wall, Role::Wall, &below);
        let right = b.piece([0.7, 0.0, hd - WALL], [hw, h, hd], wall, Role::Wall, &below);
        let lintel = b.piece([-0.7, 3.0, hd - WALL], [0.7, h, hd], wall, Role::Beam, &[left, right]);
        b.door(storey, [-0.7, 0.0, hd - WALL], [0.7, 3.0, hd], [0.0, 0.0, 1.0]);
        let back = b.piece([-hw, 0.0, -hd], [hw, h, -hd + WALL], wall, Role::Wall, &below);
        let window = b.window(back, [-0.6, 1.0, -hd], [0.6, 2.2, -hd + WALL], [0.0, 0.0, -1.0]);
        let west = b.piece([-hw, 0.0, -hd + WALL], [-hw + WALL, h, hd - WALL], wall, Role::Wall, &below);
        let east = b.piece([hw - WALL, 0.0, -hd + WALL], [hw, h, hd - WALL], wall, Role::Wall, &below);

        let kind = [Kind::Gable, Kind::Hip, Kind::HipGable, Kind::Shed, Kind::Flat, Kind::Vault, Kind::Dome][form as usize % 7];
        let join = form / 21;
        let mut spec = Spec {
            curve: [Curve::Straight, Curve::Sweep, Curve::Bell][form as usize / 7 % 3],
            pitch: rng.range(0.35, 1.1),
            amount: rng.range(0.1, 0.9),
            segments: 1 + rng.below(3),
            overhang: rng.range(0.2, 0.9),
            thick: rng.range(0.15, 0.4),
            gable_at: rng.range(0.3, 0.8),
            verge: rng.range(0.2, 0.8),
            dome: rng.range(0.5, 1.1),
            ..Spec::default()
        };
        if rng.below(3) == 0 { spec.parapet = 0.0 }
        if rng.below(2) == 0 { spec.crenel = 0.5 }
        if rng.below(2) == 0 { (spec.lift, spec.tip) = (0.3, 0.25) }
        spec.gables = rng.below(4) != 0;
        let m = Materials { cover, under: frame, wall, frame };
        let eaves = [0; 4].map(|_| spec.overhang * rng.range(0.4, 1.0));
        let mut main = Wing { rect: [-hw, -hd, hw, hd], top: h, kind, ends: [End::Open; 4], eaves };
        let all = [lintel, east, back, west];
        if join == 1 {
            let reach = if roof::bays_x(&main) { hw } else { hd };
            let rests = Rests::bays(vec![-reach / 3.0, reach / 4.0], vec![vec![west], vec![back, lintel], vec![east]]);
            roof::roofs(b, &[main], &spec, m, &[rests]);
        } else if join == 0 {
            roof::roofs(b, &[main], &spec, m, &[Rests::whole(&all)]);
        } else {
            let middle = hd * 0.1;
            main.rect[3] = middle;
            let mut wing = Wing { rect: [-hw * 0.6, middle, hw * 0.5, hd], ..main };
            wing.ends[2] = if join == 3 && kind.pitched() && kind != Kind::Shed { End::Valley(0) } else { End::Abut(0.3) };
            if wing.ends[2] == End::Abut(0.3) { wing.top = h - 1.0 }
            roof::roofs(b, &[main, wing], &spec, m, &[Rests::whole(&[back, east, west]), Rests::whole(&[lintel])]);
        }

        // One of every solid, round about.
        let tower = [hw + 1.6, -hd * 0.4];
        let round = b.round_at(tower);
        let mut under = below.clone();
        for hull in forms::round_prism(b, tower, 0.9, -0.4, h + 0.5) {
            under.push(b.solid_world(hull, wall, frame, round, Role::Wall, &below, false));
        }
        for hull in forms::round_cone(b, tower, 1.2, h + 0.5, h + 2.0) {
            b.solid_world(hull, cover, frame, round, Role::Roof, &under, false);
        }
        let barrel = forms::octagon(b, [-hw - 0.9, 0.3], 0.45, 0.0, 1.1).map(|hull| b.solid(hull, frame, Role::Fixture, &below));
        let barrel = barrel.unwrap();
        let taper = forms::tapered_box(b, [-hw - 0.9, 0.3], [0.5, 0.4], [0.2, 0.3], 1.1, 1.5).unwrap();
        b.solid(taper, cover, Role::Fixture, &[barrel]);
        for (at, out) in [([0.0, 3.3, hd], [0.0, 1.0]), ([hw, 2.0, 0.2], [1.0, 0.0])] {
            let disc = forms::disc(b, at, 0.25, 0.08, out).unwrap();
            b.solid(disc, frame, Role::Fixture, &[lintel, east]);
        }
        for (from, to) in [([-hw - 0.5, 0.0, -hd], [-hw - 0.5, 2.0, -hd + 1.5]), ([-hw - 2.0, 0.4, hd], [-hw - 0.3, 0.4, hd])] {
            let beam = forms::beam_hull(b, from, to, 0.2, 0.15).unwrap();
            b.solid(beam, frame, Role::Beam, &below);
        }
        let (gx, gz) = (hw + 2.0, hd - 0.5);
        let poly = [[gx, gz], [gx + 1.0, gz + 0.2], [gx + 1.2, gz + 0.9], [gx + 0.4, gz + 1.3], [gx - 0.3, gz + 0.7]];
        for clip in [ALL, [gx, gz, gx + 0.9, gz + 0.8]] {
            let hull = forms::prism(b, &poly, 0.2, 0.7, clip).unwrap();
            b.solid(hull, wall, Role::Fixture, &below);
        }
        let cone = forms::cone(b, [gx, gz + 3.0], &ROUND[1..3], 1.1, 0.5, 0.7, 1.6, [gx - 1.0, gz, gx + 0.8, gz + 9.0]);
        b.solid(cone.unwrap(), cover, Role::Roof, &below);
        let cut = roof::frustum(b, [gx, gz + 3.0], &ROUND[4..8], 1.0, 0.1, 2.0, 1.2).unwrap();
        b.solid(cut, wall, Role::Fixture, &below);
        let tier = roof::grow([gx - 0.4, -0.4, gx + 0.4, 0.4], 0.2);
        let section = Section::slope(spec.pitch, 1.0, 0.7, spec.curve, spec.amount, spec.segments);
        let slabs = roof::ring(b, tier, &section, 2.5, 0.12, m, &below);
        let foot = [tier[2] + 0.7, 2.5 + section.rise(-0.7) + 0.12, tier[3] + 0.7];
        if let Some(cap) = roof::hip_cap(b, foot, [tier[2], 2.5 + section.rise(0.0) + 0.12, tier[3]], 0.15, 0.08, 0.1) {
            b.solid(cap, frame, Role::Roof, &slabs);
        }
        let cuts: [Cut; 2] = [([gx - 2.0, 1.0, gz], [0.0, 1.0, 1.0]), ([gx - 2.0, 0.8, gz], [-1.0, 1.0, 0.0])];
        if let Some(wedge) = b.hull([gx - 2.6, 0.0, gz - 0.6], [gx - 1.4, 1.2, gz + 0.6], &cuts) {
            b.solid(wedge, base, Role::Fixture, &below);
        }
        let lattice = b.hidden([hw - 0.35, 0.2, hd], [hw - 0.05, 1.8, hd + 0.05], frame, Role::Fixture, &[right]);
        b.hook(Built { form, window, back, front: left, lattice, barrel, half: [hw, hd], height: h, wall, frame, roof: cover });
        1
    }
}

impl Dress for Built {
    fn dress(&self, d: &mut Dresser) {
        let mut rng = d.random("trial");
        let ([hw, hd], h) = (self.half, self.height);
        // Flush with the wall it is on, two of them crossing: faces to set back.
        d.deco_box([-hw, 0.0, hd - 0.1], [-hw + 0.2, h, hd], self.frame, self.front);
        d.deco_box([-hw, 1.2, hd - 0.12], [-0.8, 1.35, hd], self.roof, self.front);
        d.deco_box([-hw, 0.0, -hd], [-hw + 0.25, h, -hd + 0.05], self.wall, self.back);
        for y in [0.4f32, 1.6] {
            let rise = rng.range(0.5, 1.0);
            d.beam([-hw + 0.3, y, hd - 0.05], [-1.0, y + rise, hd - 0.05], 0.1, 0.12, self.frame, self.front);
            d.beam([-hw + 0.3, y + rise, hd - 0.05], [-1.0, y, hd - 0.05], 0.1, 0.12, self.roof, self.front);
        }
        d.beam([hw - 0.2, 0.2, hd + 0.03], [hw - 0.2, 1.8, hd + 0.03], 0.05, 0.05, self.frame, self.lattice);
        d.tube([-hw - 0.9, 1.6, 0.3], [-hw - 0.9 + rng.range(-0.5, 0.5), 2.4, 0.6], 0.06, self.frame, self.barrel);
        d.tube([-hw, 0.3, hd + 0.1], [hw, 0.3, hd + 0.1], 0.08, self.wall, u16::MAX);
        let (mut beam, mut post) = ([[0.0; 3]; 2], [[0.0; 3]; 2]);
        for k in 0..2 {
            beam[k] = d.frame.point([-hw + k as f32 * hw, h - 0.4, hd + 0.4 + 0.2 * k as f32]);
            post[k] = d.frame.point([hw + 0.4, k as f32 * 1.5, hd]);
        }
        let mitre = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
        d.decor(Shape::Beam { a: beam[0], b: beam[1], width: 0.2, height: 0.1, mitre }, self.frame, self.front);
        d.soft(Shape::Tube { a: post[0], b: post[1], radius: 0.05 }, self.wall);
        d.soft_box([-0.6, 1.2, hd - 0.1], [0.6, 3.0, hd - 0.05], self.roof, self.front);
        d.furnishing_box([0.0, 0.0, 0.0], [0.8, 0.1, 0.4], self.roof, self.back);
        d.soft_beam([-0.9, 2.8, hd], [-0.9, 1.2, hd + 0.2], 0.3, 0.02, self.roof, self.front);
        let turned = Frame { origin: d.frame.point([0.0, 1.0, hd + 2.0]), facing: 3 };
        d.in_frame(turned, |d| d.deco_box([0.0, 0.0, 0.0], [0.5, 0.2, 1.0], self.wall, u16::MAX));
        let sash = |x: f32| {
            [([x, 1.0, -hd + 0.1], [x + 0.6, 2.2, -hd + 0.14], self.frame), ([x + 0.05, 1.05, -hd + 0.1], [x + 0.55, 2.15, -hd + 0.12], self.roof)]
        };
        d.sashes(self.window, [&sash(0.0), &sash(-0.6)], self.back);
        let roles: Vec<String> = d.town.recipe.kits.keys().cloned().collect();
        for (k, role) in roles.iter().enumerate() {
            let place = Placement { at: [k as f32, 0.0, hd + 1.0], yaw: rng.range(-1.0, 1.0), scale: 1.2 };
            if k % 2 == 0 {
                d.kit(role, place, &[("wood", self.frame)], self.back, &[self.lattice]);
            } else {
                d.loose_kit(role, place, &[]);
            }
        }
        d.cover(&[self.barrel, self.lattice, self.barrel]);
        let corner = |x: f32, z: f32| MeshVertex {
            position: [x, 0.5, z], normal: [0.0, 1.0, 0.0], color: [0.2, 0.4, 0.6], material: self.wall, u: x, rise: z,
            height: SMOOTH, ends: [SMOOTH; 2], along_level: true, seed: 0, ground: 0.0, indoors: false,
        };
        let sheet = Mesh { vertices: vec![corner(0.0, 0.0), corner(0.0, 1.0), corner(1.0, 0.0)], indices: vec![0, 1, 2] };
        d.detail(Arc::new(Lods([sheet.clone(), sheet, Mesh::default()])), [20.0, 60.0], self.back, true);
    }
}
