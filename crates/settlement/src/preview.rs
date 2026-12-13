//! A town drawn from above over its land's picture ([`integra_terrain::preview::top_down`]):
//! roads by kind (bridges in timber, stairs hatched), every roof and piece from the highest
//! down in its material's colour, lots outlined in their district's colour, and the core, the
//! exits and the resource sites marked. How an author, an agent included, reads a plan at a
//! glance. Presentation only.

use integra_math::color::{MISSING, hex_linear, linear_to_srgb8};
use integra_terrain::preview::Image;

use crate::draw::{looks, shape_bounds};
use crate::{Dressed, Settlement, Shape, Way};

/// Draw `town` over `image`, a top-down picture of its land at `pixels_per_metre` (the land's
/// frame `bounds`: `[min x, min z, max x, max z]`), with the decor of the buildings `dressed`.
pub fn draw(town: &Settlement, dressed: &Dressed, image: &mut Image, bounds: [f32; 4], pixels_per_metre: f32) {
    let mut canvas = Canvas { image, origin: [bounds[0], bounds[1]], px: pixels_per_metre };
    let looks = looks(town);
    // Roads, the lesser first so trunks draw over them.
    let mut order: Vec<usize> = (0..town.roads.len()).collect();
    order.sort_by_key(|&r| std::cmp::Reverse(town.roads[r].kind));
    for r in order {
        let road = &town.roads[r];
        let shade = 0.78 + 0.06 * (road.kind as f32).min(3.0);
        let ground = [0.62 * shade, 0.55 * shade, 0.42 * shade];
        for (w, way) in road.points.windows(2).zip(&road.ways) {
            let color = match way {
                Way::Ground => ground,
                Way::Stairs => [0.5, 0.5, 0.5],
                Way::Bridge => [0.42, 0.28, 0.16],
            };
            canvas.segment([w[0][0], w[0][2]], [w[1][0], w[1][2]], road.width * 0.5, color);
        }
    }
    // Lots, outlined in their district's colour.
    for lot in &town.lots {
        if let Some(d) = town.recipe.districts.get(lot.district as usize) {
            let [x0, z0, x1, z1] = lot.footprint;
            canvas.outline([x0 - 0.8, z0 - 0.8, x1 + 0.8, z1 + 0.8], hex_linear(&d.color).unwrap_or(MISSING));
        }
    }
    // Everything built, lowest first, so the roofs show.
    let mut items: Vec<(f32, Item)> = Vec::new();
    for (i, p) in town.pieces.iter().enumerate() {
        if !p.hidden && town.planned(p.building) {
            items.push((p.hull.bounds.max.y, Item::Piece(i)));
        }
    }
    for (i, d) in dressed.decor.iter().enumerate() {
        items.push((shape_bounds(&d.shape).1[1], Item::Decor(i)));
    }
    items.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (low, high) = items.iter().fold((f32::MAX, f32::MIN), |(l, h), (y, _)| (l.min(*y), h.max(*y)));
    let lift = |y: f32| 0.8 + 0.35 * ((y - low) / (high - low).max(1.0));
    for (top, item) in items {
        match item {
            Item::Piece(i) => {
                let p = &town.pieces[i];
                let c = looks[p.material as usize].color.map(|v| v * lift(top));
                let b = p.hull.bounds;
                canvas.rect([b.min.x, b.min.z, b.max.x, b.max.z], c);
            }
            Item::Decor(i) => {
                let d = &dressed.decor[i];
                let c = looks[d.material as usize].color.map(|v| v * lift(top));
                match d.shape {
                    Shape::Beam { a, b, width, .. } => canvas.segment([a[0], a[2]], [b[0], b[2]], width * 0.5, c),
                    Shape::Tube { a, b, radius } => canvas.segment([a[0], a[2]], [b[0], b[2]], radius, c),
                    Shape::Box { min, max } => canvas.rect([min[0], min[2], max[0], max[2]], c),
                }
            }
        }
    }
    // Marks: the town's edge (a wall's stretches red, the land's own blue, open grey) and its gates, resource
    // sites (rings, and the open ground kept round them), exits, the core.
    if let Some(b) = &town.boundary {
        let n = b.points.len();
        for k in 0..n {
            let color = match (b.natural[k], b.walled[k]) {
                (true, _) => [0.2, 0.55, 1.0],
                (false, true) => [0.85, 0.15, 0.15],
                (false, false) => [0.6, 0.6, 0.6],
            };
            canvas.segment(b.points[k], b.points[(k + 1) % n], 0.35, color);
        }
        for g in &b.gates {
            canvas.ring([g.at[0], g.at[2]], 3.0, 0.5, [1.0, 0.55, 0.1]);
        }
    }
    for s in &town.resources {
        let open = town.recipe.resources[s.resource as usize].open;
        if open > 0.0 {
            canvas.ring([s.x, s.z], s.radius + open, 0.25, [1.0, 0.45, 0.85]);
        }
        canvas.ring([s.x, s.z], s.radius, 0.35, [0.95, 0.85, 0.2]);
    }
    for e in &town.exits {
        canvas.disc([e[0], e[2]], 2.5, [0.9, 0.1, 0.1]);
    }
    let [x0, z0, x1, z1] = town.plaza.rect();
    for (a, c) in [([x0, z0], [x1, z0]), ([x1, z0], [x1, z1]), ([x1, z1], [x0, z1]), ([x0, z1], [x0, z0])] {
        canvas.segment(a, c, 0.4, [1.0, 1.0, 1.0]);
    }
}

enum Item {
    Piece(usize),
    Decor(usize),
}

struct Canvas<'a> {
    image: &'a mut Image,
    origin: [f32; 2],
    px: f32,
}

impl Canvas<'_> {
    fn put(&mut self, px: i64, py: i64, color: [f32; 3]) {
        if px < 0 || py < 0 || px >= self.image.width as i64 || py >= self.image.height as i64 {
            return;
        }
        let k = ((py as u32 * self.image.width + px as u32) * 4) as usize;
        for (c, &v) in color.iter().enumerate() {
            self.image.pixels[k + c] = linear_to_srgb8(v);
        }
    }

    fn to_px(&self, x: f32, z: f32) -> (f32, f32) {
        ((x - self.origin[0]) * self.px, (z - self.origin[1]) * self.px)
    }

    fn rect(&mut self, r: [f32; 4], color: [f32; 3]) {
        let (x0, y0) = self.to_px(r[0], r[1]);
        let (x1, y1) = self.to_px(r[2], r[3]);
        for py in y0.floor() as i64..y1.ceil() as i64 {
            for px in x0.floor() as i64..x1.ceil() as i64 {
                self.put(px, py, color);
            }
        }
    }

    fn outline(&mut self, r: [f32; 4], color: [f32; 3]) {
        let (x0, y0) = self.to_px(r[0], r[1]);
        let (x1, y1) = self.to_px(r[2], r[3]);
        let (x0, y0, x1, y1) = (x0 as i64, y0 as i64, x1 as i64, y1 as i64);
        for px in x0..=x1 {
            self.put(px, y0, color);
            self.put(px, y1, color);
        }
        for py in y0..=y1 {
            self.put(x0, py, color);
            self.put(x1, py, color);
        }
    }

    fn disc(&mut self, c: [f32; 2], radius: f32, color: [f32; 3]) {
        self.ring(c, radius * 0.5, radius * 0.5, color);
    }

    /// Pixels within `half` of the circle of `radius` round `c`.
    fn ring(&mut self, c: [f32; 2], radius: f32, half: f32, color: [f32; 3]) {
        let (cx, cy) = self.to_px(c[0], c[1]);
        let (r, h) = (radius * self.px, (half * self.px).max(0.7));
        for py in (cy - r - h).floor() as i64..=(cy + r + h).ceil() as i64 {
            for px in (cx - r - h).floor() as i64..=(cx + r + h).ceil() as i64 {
                let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                if ((dx * dx + dy * dy).sqrt() - r).abs() <= h {
                    self.put(px, py, color);
                }
            }
        }
    }

    /// Pixels within `half` metres of the segment from `a` to `b`.
    fn segment(&mut self, a: [f32; 2], b: [f32; 2], half: f32, color: [f32; 3]) {
        let (ax, ay) = self.to_px(a[0], a[1]);
        let (bx, by) = self.to_px(b[0], b[1]);
        let h = (half * self.px).max(0.6);
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        for py in (ay.min(by) - h).floor() as i64..=(ay.max(by) + h).ceil() as i64 {
            for px in (ax.min(bx) - h).floor() as i64..=(ax.max(bx) + h).ceil() as i64 {
                let (qx, qy) = (px as f32 + 0.5 - ax, py as f32 + 0.5 - ay);
                let t = ((qx * dx + qy * dy) / len2).clamp(0.0, 1.0);
                let (ex, ey) = (qx - dx * t, qy - dy * t);
                if ex * ex + ey * ey <= h * h {
                    self.put(px, py, color);
                }
            }
        }
    }
}
