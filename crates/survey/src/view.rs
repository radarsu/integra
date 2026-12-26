//! What a walker sees from a point, as a small picture: [`COLS`] by [`ROWS`] cells, each holding
//! what the eye meets there and how far off.
//!
//! The land is drawn column by column, from the eye outwards: ground (and water) that rises over
//! everything nearer is seen, the rest is hidden behind it. Things are drawn over it as upright
//! shapes facing the eye, a tree as its trunk with its crown over it, each cell keeping the
//! nearest. The eye looks along the road, tilted as the road climbs.
//!
//! Where the land goes on behind something hidden (a crest, a far wall over a near spur) the cell
//! that shows it again remembers so ([`Cell::over`]): the crest before it is a skyline.

use integra_terrain::num::{max, min, sin_cos_turns};

use crate::{CROWN_FROM, Rules, Site, Thing};

/// Cells across and up.
pub const COLS: usize = 80;
pub const ROWS: usize = 40;
/// How far above and below its middle the picture reaches, metres up a metre ahead (0.55: 58
/// degrees in all).
const TALL: f32 = 0.55;
/// The nearest and farthest it is drawn, metres.
const NEAR: f32 = 1.0;
const FAR: f32 = 900.0;
/// The land is read at steps of this many metres, growing by this share of the distance.
const STEP: f32 = 1.0;
const STEP_GROWS: f32 = 0.02;

/// What is met in a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Met {
    Sky,
    Ground,
    /// Ground too steep to be floor: a wall.
    Wall,
    Water,
    /// A thing, by its index in the site.
    Thing(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub met: Met,
    /// How far off, metres ahead (infinite: sky).
    pub far: f32,
    /// The land seen here lies past a stretch of land hidden from the eye that begins this far off.
    pub over: Option<f32>,
}

const SKY: Cell = Cell { met: Met::Sky, far: f32::INFINITY, over: None };

/// A picture from an eye: rows from the bottom up.
pub struct Picture {
    cells: Vec<Cell>,
    eye: [f32; 3],
    /// The way it looks, level and unit, and how much it is tilted up (metres a metre ahead).
    ahead: [f32; 2],
    tilt: f32,
    /// Half its width, metres to the side a metre ahead.
    wide: f32,
}

/// An upright shape facing the eye, `half` wide either side of `middle` between two heights (metres a metre
/// ahead), a box or (`round`) an ellipse.
struct Shape {
    far: f32,
    middle: f32,
    half: f32,
    low: f32,
    high: f32,
    round: bool,
}

/// Where a point is in a picture.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// How far ahead, metres.
    pub far: f32,
    /// The cell it falls in, if it is in the picture's width (rows are clamped to its height).
    pub cell: Option<(usize, usize)>,
}

impl Picture {
    /// Draw what is seen from `eye` looking along `ahead` (level, unit) tilted by `tilt`.
    pub fn draw(site: &Site<'_>, rules: &Rules, eye: [f32; 3], ahead: [f32; 2], tilt: f32) -> Picture {
        let (sin, cos) = sin_cos_turns(rules.view * 0.5 / 360.0);
        let mut picture = Picture { cells: vec![SKY; COLS * ROWS], eye, ahead, tilt, wide: sin / cos };
        for col in 0..COLS {
            picture.land(site, rules, col);
        }
        for (i, thing) in site.things.iter().enumerate() {
            picture.thing(i as u32, thing);
        }
        picture
    }

    pub fn cell(&self, col: usize, row: usize) -> Cell {
        self.cells[row * COLS + col]
    }

    /// The cells of a column, from the bottom up.
    pub fn column(&self, col: usize) -> impl Iterator<Item = Cell> {
        (0..ROWS).map(move |row| self.cell(col, row))
    }

    /// The row looking `rise` metres up a metre ahead, over the horizon.
    pub fn row_at(&self, rise: f32) -> usize {
        (((rise - self.tilt + TALL) / (2.0 * TALL) * ROWS as f32) as usize).min(ROWS - 1)
    }

    fn across(&self, col: usize) -> f32 {
        ((col as f32 + 0.5) / COLS as f32 * 2.0 - 1.0) * self.wide
    }

    fn up(row: usize) -> f32 {
        ((row as f32 + 0.5) / ROWS as f32 * 2.0 - 1.0) * TALL
    }

    fn land(&mut self, site: &Site<'_>, rules: &Rules, col: usize) {
        let across = self.across(col);
        let way = [self.ahead[0] - self.ahead[1] * across, self.ahead[1] + self.ahead[0] * across];
        let frame = site.land.frame();
        let mut row = 0;
        // How high the land has risen in the eye so far: what does not rise over it is hidden.
        let mut top = f32::NEG_INFINITY;
        // Where the last ground seen was, where the hidden stretch after it began, and the stretch
        // the next cell to be drawn shows the land past.
        let (mut seen, mut hidden, mut past) = (NEAR, None::<f32>, None::<f32>);
        let mut far = NEAR;
        while far < FAR && row < ROWS {
            let (x, z) = (self.eye[0] + way[0] * far, self.eye[2] + way[1] * far);
            if !frame.contains(x, z) {
                break;
            }
            let surface = site.land.surface_at(x, z);
            let rise = (surface.height - self.eye[1]) / far - self.tilt;
            if rise < top {
                hidden = hidden.or(Some(seen));
                far += max(STEP, far * STEP_GROWS);
                continue;
            }
            top = rise;
            seen = far;
            if let Some(h) = hidden.take().filter(|&h| gulf(h, far)) {
                past = Some(h);
            }
            if rise >= Self::up(row) {
                let met = if surface.on_water() {
                    Met::Water
                } else {
                    let (i, j) = frame.nearest(x, z);
                    if site.land.slope.get(i, j) > rules.steep { Met::Wall } else { Met::Ground }
                };
                while row < ROWS && rise >= Self::up(row) {
                    self.cells[row * COLS + col] = Cell { met, far, over: past.take() };
                    row += 1;
                }
            }
            far += max(STEP, far * STEP_GROWS);
        }
    }

    /// Draw `thing` over what is farther.
    fn thing(&mut self, index: u32, thing: &Thing) {
        for shape in self.shapes(thing).into_iter().flatten() {
            self.each(&shape, |picture, k| {
                let cell = &mut picture.cells[k];
                if shape.far < cell.far {
                    *cell = Cell { met: Met::Thing(index), far: shape.far, over: None };
                }
            });
        }
    }

    /// How many cells `thing` would take with nothing before it (a column of them at least: a bare trunk is
    /// no less there for being thin), and how many of those show it or what `own` says is of a piece with it.
    pub fn shown(&mut self, thing: &Thing, own: impl Fn(u32) -> bool) -> [u32; 2] {
        let mut count = [0, 0];
        let column = self.wide / COLS as f32;
        for shape in self.shapes(thing).into_iter().flatten() {
            let shape = Shape { half: max(shape.half, column), ..shape };
            self.each(&shape, |picture, k| {
                let cell = &picture.cells[k];
                let clear = matches!(cell.met, Met::Thing(i) if own(i)) || cell.far >= shape.far;
                count[0] += 1;
                count[1] += u32::from(clear);
            });
        }
        count
    }

    /// What `thing` looks like from the eye: a trunk with its crown over it, or one upright box.
    fn shapes(&self, thing: &Thing) -> [Option<Shape>; 2] {
        let (dx, dz) = (thing.at[0] - self.eye[0], thing.at[2] - self.eye[2]);
        let far = dx * self.ahead[0] + dz * self.ahead[1];
        if !(NEAR..FAR).contains(&far) {
            return [None, None];
        }
        let middle = (dz * self.ahead[0] - dx * self.ahead[1]) / far;
        let foot = (thing.at[1] - self.eye[1]) / far - self.tilt;
        let tall = thing.height / far;
        let shape = |half: f32, low: f32, high: f32, round: bool| {
            Some(Shape { far, middle, half: half / far, low, high, round })
        };
        if thing.crown > 0.0 {
            let from = foot + tall * CROWN_FROM;
            [shape(thing.radius, foot, from + 0.1 * tall, false), shape(thing.crown, from, foot + tall, true)]
        } else {
            [shape(thing.radius, foot, foot + tall, false), None]
        }
    }

    /// `f` of every cell whose middle lies in `shape`.
    fn each(&mut self, shape: &Shape, mut f: impl FnMut(&mut Picture, usize)) {
        let &Shape { middle, half, low, high, round, .. } = shape;
        let col = |u: f32| (u / self.wide + 1.0) * 0.5 * COLS as f32 - 0.5;
        let row = |v: f32| (v / TALL + 1.0) * 0.5 * ROWS as f32 - 0.5;
        let (c0, c1) = (max(col(middle - half).ceil(), 0.0), min(col(middle + half).floor(), COLS as f32 - 1.0));
        let (r0, r1) = (max(row(low).ceil(), 0.0), min(row(high).floor(), ROWS as f32 - 1.0));
        if c0 > c1 || r0 > r1 {
            return;
        }
        let (centre, reach) = ((low + high) * 0.5, max((high - low) * 0.5, 1e-6));
        for r in r0 as usize..=r1 as usize {
            for c in c0 as usize..=c1 as usize {
                if round {
                    let (a, b) = ((self.across(c) - middle) / half, (Self::up(r) - centre) / reach);
                    if a * a + b * b > 1.0 {
                        continue;
                    }
                }
                f(self, r * COLS + c);
            }
        }
    }

    /// Where the point `at` is in the picture; none behind the eye.
    pub fn find(&self, at: [f32; 3]) -> Option<Seen> {
        let (dx, dz) = (at[0] - self.eye[0], at[2] - self.eye[2]);
        let far = dx * self.ahead[0] + dz * self.ahead[1];
        if far < NEAR {
            return None;
        }
        let u = (dz * self.ahead[0] - dx * self.ahead[1]) / far / self.wide;
        let v = ((at[1] - self.eye[1]) / far - self.tilt) / TALL;
        let cell = (u > -1.0 && u < 1.0).then(|| {
            let col = ((u + 1.0) * 0.5 * COLS as f32) as usize;
            let row = (max(v + 1.0, 0.0) * 0.5 * ROWS as f32) as usize;
            (col.min(COLS - 1), row.min(ROWS - 1))
        });
        Some(Seen { far, cell })
    }
}

/// The least metres, and the least share of how far off it begins, land must be hidden for what
/// shows again past it to stand clear of what hides it.
const GULF: f32 = 8.0;
const GULF_SHARE: f32 = 0.5;

/// Whether something `far` off stands clear behind something `near` off.
pub fn gulf(near: f32, far: f32) -> bool {
    far - near >= max(GULF, near * GULF_SHARE)
}
