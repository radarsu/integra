//! A town's light baked: its surfaces' occlusion and sky, and irradiance probes along its streets
//! (`../../../render_bake.blood`).

use integra_render::bake::{Heights, Lamp, Pane, Probing, Room, Solid, Surroundings, Tracer};
use serde_json::json;

use super::{case, checked, mixed};
use crate::{Case, Workload, param};

pub fn cases() -> Vec<Case> {
    vec![case(
        "render.bake",
        "A town's light baked: the faces of its boxes, and probes along its streets",
        "bake::Tracer::box_light, bake::Probing",
        json!({ "houses": 24 }),
        |p| Box::new(Bake::new(param(p, "houses"))),
    )]
}

/// Up and down between -1 and 1 as `t` goes up by one, without a platform's sine.
fn wave(t: f32) -> f32 {
    let f = t - t.floor();
    8.0 * f * (1.0 - f) - 1.0
}

fn height(x: f32, z: f32) -> f32 {
    1.2 * wave(x / 57.0) * wave(z / 43.0)
}

/// Rolling fields with a pond in the lowest of them.
struct Fields;

impl Surroundings for Fields {
    fn meet(&self, _: u32, _: [f32; 3], _: [f32; 3]) -> Option<(f32, [f32; 3])> {
        None
    }
    fn water(&self, x: f32, z: f32) -> Option<f32> {
        (height(x, z) < -0.9).then_some(-0.9)
    }
    fn albedo(&self, x: f32, z: f32) -> [f32; 3] {
        [0.3 + 0.001 * x, 0.35, 0.2 + 0.001 * z]
    }
}

struct Bake {
    solids: Vec<Solid>,
    panes: Vec<Pane>,
    rooms: Vec<Room>,
    lamps: Vec<Lamp>,
    cells: Vec<[i32; 3]>,
    fills: Vec<[i32; 3]>,
}

/// A house's boxes round the middle of its floor, metres: a floor, four walls, a roof in three
/// steps, a chest inside, a post and its lantern by the door.
const HOUSE: [[f32; 6]; 11] = [
    [-3.2, -0.6, -2.7, 3.2, 0.2, 2.7],
    [-3.0, 0.2, -2.5, 3.0, 3.0, -2.3],
    [-3.0, 0.2, 2.3, 3.0, 3.0, 2.5],
    [-3.0, 0.2, -2.3, -2.8, 3.0, 2.3],
    [2.8, 0.2, -2.3, 3.0, 3.0, 2.3],
    [-3.6, 3.0, -3.1, 3.6, 3.3, 3.1],
    [-2.6, 3.3, -2.1, 2.6, 3.8, 2.1],
    [-1.4, 3.8, -1.1, 1.4, 4.4, 1.1],
    [-2.5, 0.2, -1.9, -1.5, 0.9, -1.3],
    [3.6, -0.4, 2.9, 3.75, 2.4, 3.05],
    [3.58, 2.4, 2.88, 3.77, 2.7, 3.07],
];

impl Bake {
    fn new(houses: usize) -> Bake {
        let (mut solids, mut panes, mut rooms, mut lamps) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for i in 0..houses {
            let (x, z) = ((i % 6) as f32 * 13.0 - 32.0, (i / 6) as f32 * 11.0 - 17.0);
            let at = [x, height(x, z), z];
            let moved = |p: [f32; 3]| [0, 1, 2].map(|k| p[k] + at[k]);
            let first = solids.len() as u32;
            for (k, b) in HOUSE.iter().enumerate() {
                let albedo = [0.3 + k as f32 * 0.03, 0.4, 0.5 - k as f32 * 0.02];
                let (min, max) = (moved([b[0], b[1], b[2]]), moved([b[3], b[4], b[5]]));
                solids.push(Solid { min, max, albedo, exact: false, gone: false });
            }
            // A window in the wall behind, a door left open in the one in front.
            let clear = [(1, [-0.8, 1.2, -2.5], [0.8, 2.2, -2.3], -1.0), (2, [-0.6, 0.2, 2.3], [0.6, 2.3, 2.5], 1.0)];
            for (wall, min, max, out) in clear {
                panes.push(Pane { solid: first + wall, min: moved(min), max: moved(max), out: [0.0, 0.0, out] });
            }
            rooms.push(Room { min: moved([-2.8, 0.2, -2.3]), max: moved([2.8, 3.0, 2.3]), ceiling: at[1] + 0.9 });
            let light = [2.0, 1.4, 0.7];
            lamps.push(Lamp { at: moved([3.68, 2.55, 2.97]), light, radius: 7.0, always: i % 4 == 0 });
        }
        let (mut cells, mut fills) = (Vec::new(), Vec::new());
        for x in -18..18 {
            for z in -11..11 {
                let cell = [x, 1, z];
                if (x + 2 * z) % 9 == 0 {
                    fills.push(cell)
                } else if (x + z) % 2 == 0 {
                    cells.push(cell)
                }
            }
        }
        Bake { solids, panes, rooms, lamps, cells, fills }
    }
}

impl Workload for Bake {
    fn run(&mut self) -> f64 {
        let heights = Heights { origin: [-60.0, -48.0], cell: 1.5, nx: 81, nz: 65 };
        let sample = |i: usize, j: usize| height(-60.0 + i as f32 * 1.5, -48.0 + j as f32 * 1.5);
        let mut tracer = Tracer::new(self.solids.clone(), self.panes.clone(), self.rooms.clone(), heights, sample, 0.3);
        let mut sum = 0;
        for s in &self.solids {
            for [occlusion, sky] in tracer.box_light(&Fields, s.min, s.max) {
                sum = mixed(mixed(sum, u64::from(occlusion.to_bits())), u64::from(sky.to_bits()));
            }
        }
        let mut probing = Probing::new(self.cells.clone(), self.fills.clone(), self.lamps.clone());
        probing.step(&mut tracer, &Fields, u64::MAX);
        let set = probing.finish();
        for s in &set.surfels {
            sum = mixed(mixed(sum, u64::from(s.sun)), u64::from(s.lamp[0].to_bits()));
        }
        for p in &set.probes {
            for ray in p.rays {
                sum = mixed(sum, u64::from(ray));
            }
        }
        checked(mixed(mixed(sum, set.walls.len() as u64), tracer.rays))
    }
}
