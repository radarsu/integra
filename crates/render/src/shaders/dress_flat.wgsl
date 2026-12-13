// ---- the Flat path ------------------------------------------------------------------------------
// The Flat path's dressings (`Settings::flat`): each pattern's identifying construction at its
// cheapest, so a paved plaza still reads as paved and a tiled roof as tiled. The pieces (stones,
// boards, tiles, courses, mats, panels) are laid out by the same layouts as the full dressings,
// each piece its own tone, their joints and butts box-filtered lines; one tone cloud over metres.
// Gone: fine octaves, grain and crystals, wear, moss and grime, relief beyond the lean of curved
// tiles. Pieces settle into their mean tone far away, as the full dressings do.

fn flat_dressing(tone: vec3<f32>, occlusion: f32) -> Dressing {
    var d: Dressing;
    d.tone = tone;
    d.tilt = vec2<f32>(0.0);
    d.occlusion = occlusion;
    d.roughness = 0.0;
    d.glow = 1.0;
    d.bevel = 1.0;
    d.height = 0.0;
    return d;
}

// Pieces of stone (or of wood, `wood`) with joints `joint` metres half wide toned `mortar`, each
// piece its own tone within `spread`, settling into their mean where they crowd a pixel.
fn flat_pieces(s: Stone, joint: f32, unit: f32, footprint: f32, spread: f32, mortar: f32, wood: bool) -> Dressing {
    let far = smoothstep(unit * 0.1, unit * 0.4, footprint);
    let id = mix(s.id, vec2<f32>(0.5), far);
    let hue = select(
        mix(vec3<f32>(0.96, 1.0, 1.05), vec3<f32>(1.06, 1.0, 0.92), id.y),
        mix(vec3<f32>(1.04, 1.0, 0.94), vec3<f32>(0.94, 1.0, 1.06), id.y),
        wood,
    );
    let in_joint = line_coverage(s.edge, joint, footprint);
    // A piece's edge darkens a little into the joint (its rounding, unlit).
    let lip = 1.0 - 0.12 * (1.0 - smoothstep(joint, joint * 3.0 + 0.01, s.edge)) * (1.0 - far);
    var tone = vec3<f32>((1.0 + (id.x - 0.5) * spread) * lip) * hue;
    tone = mix(tone, vec3<f32>(mortar) * mix(vec3<f32>(1.0), tone, 0.3), in_joint);
    return flat_dressing(tone, mix(1.0, 0.55, in_joint));
}

// Courses laid from the eaves up (tiles, slates, shingles, thatch): `fc` how far up its course
// (0 at its butt), `height` the course's height; the butt's line and the shade under the course
// above, settling into their mean far away.
fn flat_course(fc: f32, height: f32, footprint: f32, lip_w: f32, shade: f32) -> vec2<f32> {
    let detail = 1.0 - smoothstep(height * 0.06, height * 0.3, footprint);
    let lip = line_coverage(fc * height, lip_w, footprint) * detail;
    let under = smoothstep(0.65, 1.0, fc) * detail;
    return vec2<f32>((1.0 - shade * under) * (1.0 - 0.3 * lip), mix(1.0, 0.5, under) * mix(1.0, 0.85, 1.0 - detail));
}

fn dress_flat(pattern: u32, f: Face, unit: f32, footprint: f32) -> Dressing {
    // The tone cloud over metres every dressing has (`macro`).
    let cloud = 1.0 + 0.08 * noise(f.plane * 0.6 + vec2<f32>(3.7, 1.9));
    var d: Dressing;
    switch (pattern) {
        case 2u, 3u, 16u, 17u, 18u: {
            // Paving, masonry, sandstone, coral stone, granite: flags on a top (paving inside a
            // kerb), coursed ashlar on a side.
            var s: Stone;
            if (f.up == 0.0) {
                s = coursed(f.uv, f.size, unit);
            } else {
                s = flags(f.uv, f.size, unit, pattern == PATTERN_PAVING && f.up > 0.0);
            }
            d = flat_pieces(s, 0.0055, unit, footprint, 0.26, 0.36, false);
        }
        case 29u: {
            // Flagstones: big flags inside a kerb on a top, ashlar on a side.
            var s: Stone;
            if (f.up <= 0.0) {
                s = ashlar(f, unit);
            } else {
                s = flags(f.uv, f.size, unit * 1.6, true);
            }
            d = flat_pieces(s, 0.006, unit, footprint, 0.24, 0.34, false);
        }
        case 15u: {
            // Mud brick: bricks in thick mud mortar on a side, flags on a top.
            var s: Stone;
            if (f.up == 0.0) {
                s = bricks(f.uv, f.size, unit, unit * 0.42);
            } else {
                s = flags(f.uv, f.size, unit * 0.5, false);
            }
            d = flat_pieces(s, 0.01, unit, footprint, 0.3, 0.72, false);
        }
        case 4u: {
            // Planks: boards with dark gaps between them.
            var grain = vec2<f32>(0.0);
            let s = boards(f, unit, &grain);
            d = flat_pieces(s, 0.0035, unit, footprint, 0.44, 0.2, true);
            if (grain.x < 0.0) {
                d.tone = d.tone * 0.78;
            }
        }
        case 27u: {
            // A boardwalk: planks along its longer side, with open gaps.
            var g = f;
            g.along_t = f.size.x >= f.size.y;
            var grain = vec2<f32>(0.0);
            let s = boards(g, unit, &grain);
            d = flat_pieces(s, 0.006, unit, footprint, 0.4, 0.12, true);
        }
        case 5u, 19u, 28u: {
            // Rock, rubble, cobbles: irregular pieces (cells) with dark gaps, cobbles set in sand.
            let q = f.plane / unit;
            let stretch = select(vec2<f32>(1.0), select(vec2<f32>(0.8, 1.25), vec2<f32>(0.75, 1.45), pattern == PATTERN_ROCK), f.up == 0.0);
            let c = cells(q * stretch);
            let far = smoothstep(0.08, 0.35, footprint / unit);
            let id = mix(c.id, 0.5, far);
            let hue = mix(vec3<f32>(0.95, 1.0, 1.05), vec3<f32>(1.07, 1.0, 0.9), fract(id * 7.1));
            let gap_m = c.border / max(stretch.y, 1.0) * unit;
            let width = select(0.012, 0.007, pattern == PATTERN_ROCK);
            let gap = mix(line_coverage(gap_m, width, footprint), width * 2.0 / unit, far);
            let dome = 1.0 - smoothstep(0.0, 0.7, length(c.offset)) * (1.0 - far);
            var tone = vec3<f32>((0.8 + 0.4 * id) * (0.88 + 0.14 * dome)) * mix(vec3<f32>(1.0), hue, 1.0 - far);
            let filler = select(vec3<f32>(0.18), vec3<f32>(0.62, 0.6, 0.53), pattern == PATTERN_COBBLES);
            tone = mix(tone, filler, gap);
            d = flat_dressing(tone, mix(1.0, 0.55, gap));
        }
        case 8u: {
            // Roof tiles: caps and pans in columns, in courses from the eaves; an eave's front
            // shows the round ends of the caps over the dark hollows of the pans.
            let rise = f.size.y - f.uv.y;
            let col_f = f.uv.x / unit;
            let p = fract(col_f);
            let detail = 1.0 - smoothstep(unit * 0.06, unit * 0.3, footprint);
            if (f.up == 0.0 && !f.boxed) {
                let q = fract(col_f - 0.15);
                let hollow = smoothstep(0.3, 0.45, q) * (1.0 - smoothstep(0.85, 1.0, q)) * detail;
                d = flat_dressing(vec3<f32>(1.0 - 0.6 * hollow), 1.0 - 0.5 * hollow);
            } else {
                let height = unit * 0.85;
                let course = floor(rise / height);
                let id = mix(hash2(vec2<i32>(i32(floor(col_f)), i32(course))), 0.5, 1.0 - detail);
                let on_cap = select(0.0, 1.0, p < 0.3);
                // The cap a half round, the pan a shallow trough: the lean across.
                let x = clamp((p - 0.15) / 0.15, -0.97, 0.97);
                let s = (p - 0.3) / 0.7;
                let slope = select(-0.36 * cos(3.14159 * s), -x / sqrt(1.0 - x * x), p < 0.3);
                let crease = select(smoothstep(0.0, 0.12, s) * smoothstep(1.0, 0.88, s), 1.0 - smoothstep(0.75, 0.97, abs(x)), p < 0.3);
                let course_shade = flat_course(rise / height - course, height, footprint, 0.045, 0.45);
                let tone = (0.88 + 0.24 * id) * mix(0.9, 1.08, on_cap * detail + (1.0 - detail) * 0.3)
                    * course_shade.x * mix(1.0, 0.6, (1.0 - crease) * detail);
                d = flat_dressing(vec3<f32>(tone), course_shade.y * mix(1.0, 0.55, (1.0 - crease) * detail));
                d.tilt = vec2<f32>(-slope * 0.6, 0.14) * detail;
            }
        }
        case 23u: {
            // Round clay tiles: waves (a pan curving into a roll) in courses from the eaves.
            let rise = f.size.y - f.uv.y;
            let col_f = f.uv.x / unit;
            let p = fract(col_f);
            let h = 0.5 - 0.5 * cos(6.2832 * p);
            let detail = 1.0 - smoothstep(unit * 0.06, unit * 0.3, footprint);
            if (f.up == 0.0 && !f.boxed) {
                let hollow = (1.0 - h) * detail;
                d = flat_dressing(vec3<f32>(1.0 - 0.55 * hollow), 1.0 - 0.45 * hollow);
            } else {
                let wave = rise / unit + 0.12 * h;
                let course = floor(wave);
                let id = mix(hash2(vec2<i32>(i32(floor(col_f)), i32(course))), 0.5, 1.0 - detail);
                let course_shade = flat_course(wave - course, unit, footprint, 0.012, 0.45 * mix(1.0, 0.6, h));
                let tone = mix(0.8, (0.88 + 0.24 * id) * (1.0 - 0.25 * (1.0 - h)), detail) * course_shade.x;
                d = flat_dressing(vec3<f32>(tone), course_shade.y);
                d.tilt = vec2<f32>(3.14159 * sin(6.2832 * p) * 0.35, 0.12) * detail;
            }
        }
        case 21u, 22u: {
            // Slates and shingles: pieces in courses from the eaves, half a piece's offset each
            // course (shingles of uneven widths), gaps between them and the butts' shadows.
            let rise = f.size.y - f.uv.y;
            let shingle = pattern == PATTERN_SHINGLES;
            let height = unit * select(0.9, 1.3, shingle);
            let course = floor(rise / height);
            let shift = select(select(0.0, 0.5, (i32(course) & 1) == 1), hash2(vec2<i32>(i32(course), 3)) * 3.0, shingle);
            let x = f.uv.x / unit + shift;
            let col = floor(x);
            let p = x - col;
            let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.3, footprint);
            let id = mix(hash2(vec2<i32>(i32(col), i32(course) + 101)), 0.5, 1.0 - detail);
            let gap = line_coverage(min(p, 1.0 - p) * unit, 0.003, footprint) * detail;
            let course_shade = flat_course(rise / height - course, height, footprint, 0.007, 0.42);
            let tone = mix(0.95, (0.8 + 0.36 * id) * (1.0 - 0.55 * gap), detail) * course_shade.x;
            d = flat_dressing(vec3<f32>(tone), course_shade.y * (1.0 - 0.5 * gap));
            d.tilt = vec2<f32>(0.0, 0.12) * detail;
        }
        case 9u: {
            // Thatch: straw combed down the slope in courses from the eaves, bundles of tone.
            let rise = f.size.y - f.uv.y;
            let c = rise / unit;
            let course = floor(c);
            let streak = noise(vec2<f32>(f.uv.x * 24.0, rise * 0.7 + course * 5.0)) * (1.0 - smoothstep(0.01, 0.05, footprint));
            let course_shade = flat_course(c - course, unit, footprint, 0.02, 0.16);
            d = flat_dressing(vec3<f32>((1.0 + 0.16 * streak) * course_shade.x), course_shade.y);
        }
        case 10u: {
            // Matting: mats twice as long as wide in a running bond, along the longer side.
            let along_t = f.size.x >= f.size.y;
            let uv = select(f.uv.yx, f.uv, along_t);
            let size = select(f.size.yx, f.size, along_t);
            let s = bricks(uv, size, unit * 2.0, unit);
            d = flat_pieces(s, 0.004, unit, footprint, 0.12, 0.5, true);
            // The weave across each mat.
            let weave = line_coverage(fract(uv.x / 0.02) * 0.02 - 0.01, 0.004, footprint);
            d.tone = d.tone * (1.0 - 0.08 * weave);
        }
        case 6u: {
            // A paper screen: a frame round the face and slender bars over whole cells.
            let frame = min(unit * 0.3, min(f.size.x, f.size.y) * 0.5);
            let edge = min(min(f.uv.x, f.size.x - f.uv.x), min(f.uv.y, f.size.y - f.uv.y));
            let inner = max(f.size - vec2<f32>(2.0 * frame), vec2<f32>(1e-3));
            let count = max(vec2<f32>(1.0), round(inner / vec2<f32>(unit, unit * 1.35)));
            let cell = inner / count;
            let q = f.uv - vec2<f32>(frame);
            let off = q - round(q / cell) * cell;
            let w = unit * 0.045;
            let bars = max(line_coverage(abs(off.x), w, footprint), line_coverage(abs(off.y), w, footprint));
            let rim = 1.0 - smoothstep(frame - footprint * 0.5, frame + footprint * 0.5, edge);
            let wood = max(bars, rim);
            d = flat_dressing(mix(vec3<f32>(1.0), vec3<f32>(0.42, 0.37, 0.31), wood), mix(1.0, 0.85, wood * (1.0 - rim)));
            d.glow = 1.0 - wood;
        }
        case 14u: {
            // Rammed earth: lifts, each its own earth, a formwork joint between them, strata.
            let height = select(-f.plane.y, f.size.y - f.uv.y, f.size.y < 4000.0);
            let lifts = max(1.0, round(f.size.y / unit));
            let lift_h = select(unit, f.size.y / lifts, f.size.y < 4000.0);
            let lift = floor(height / lift_h);
            let in_lift = height - lift * lift_h;
            let strata = noise(vec2<f32>(f.plane.x * 0.15, in_lift * 34.0 + lift * 7.0)) * (1.0 - smoothstep(0.008, 0.03, footprint));
            let joint = line_coverage(min(in_lift, lift_h - in_lift), 0.004, footprint);
            let tone = (0.92 + 0.16 * hash2(vec2<i32>(i32(lift), 23))) * (1.0 + 0.08 * strata) * (1.0 - 0.3 * joint);
            d = flat_dressing(vec3<f32>(tone), 1.0 - 0.3 * joint);
        }
        case 24u: {
            // Bamboo: culms side by side along the grain, each rounded across, ringed by nodes.
            let along = select(f.uv.y, f.uv.x, f.along_t);
            let across = select(f.uv.x, f.uv.y, f.along_t);
            let across_size = select(f.size.x, f.size.y, f.along_t);
            let n = max(1.0, round(across_size / unit));
            let w = across_size / n;
            let k = min(floor(across / w), n - 1.0);
            let x = (across - k * w) / w * 2.0 - 1.0;
            let id = hash2(vec2<i32>(i32(k), 61));
            let spacing = unit * (5.0 + 4.0 * id);
            let a = along + hash2(vec2<i32>(i32(k), 67)) * spacing;
            let node = line_coverage((fract(a / spacing) - 0.5) * spacing, unit * 0.06, footprint);
            let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.3, footprint);
            let round_ = sqrt(max(1.0 - x * x, 0.0));
            let tone = mix(1.0, (0.85 + 0.3 * id) * (0.7 + 0.3 * round_) * (1.0 - 0.3 * node), detail);
            d = flat_dressing(vec3<f32>(tone) * mix(vec3<f32>(1.0), mix(vec3<f32>(0.95, 1.04, 0.9), vec3<f32>(1.06, 1.0, 0.88), id), detail), mix(1.0, 0.75 + 0.25 * round_, detail));
            d.tilt = select(vec2<f32>(0.0, x * 0.8), vec2<f32>(x * 0.8, 0.0), !f.along_t) * detail;
        }
        case 25u: {
            // Wicker: strands over and under in a basket weave, in shade where they dip.
            let q = f.plane / unit;
            let cell = floor(q);
            let p = q - cell;
            let over_t = ((i32(cell.x) + i32(cell.y)) & 1) == 0;
            let across = select(p.x, p.y, over_t);
            let along = select(p.y, p.x, over_t);
            let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.3, footprint);
            let dip = (1.0 - smoothstep(0.0, 0.35, min(along, 1.0 - along))) * detail;
            let gap = (1.0 - smoothstep(0.0, 0.08, min(across, 1.0 - across))) * detail;
            let tone = mix(0.8, (0.85 + 0.25 * hash2(vec2<i32>(cell))) * (1.0 - 0.35 * dip) * (1.0 - 0.7 * gap), detail);
            d = flat_dressing(vec3<f32>(tone), (1.0 - 0.4 * dip) * (1.0 - 0.6 * gap));
        }
        case 26u: {
            // Carved lacquer: panels in a frame, a bead round each.
            let cell = vec2<f32>(unit, unit * 1.2);
            let p = fract(f.uv / cell) * cell;
            let to_rail = min(min(p.x, cell.x - p.x), min(p.y, cell.y - p.y));
            let bead = line_coverage(to_rail - unit * 0.14, 0.004, footprint);
            let panel = smoothstep(unit * 0.14 - footprint, unit * 0.14 + footprint, to_rail);
            d = flat_dressing(vec3<f32>((1.0 - 0.12 * panel) * (1.0 - 0.35 * bead)), 1.0 - 0.3 * bead);
        }
        case 31u: {
            // Canvas: seams along it, sagging a little between them.
            let p = fract(f.plane.x / unit);
            let far = smoothstep(unit * 0.05, unit * 0.2, footprint);
            let seam = mix(line_coverage(min(p, 1.0 - p) * unit, 0.006, footprint), 0.012 / unit, far);
            let sag = mix(sin(3.14159 * p), 0.64, far);
            d = flat_dressing(vec3<f32>((1.0 - 0.08 * sag) * (1.0 - 0.15 * seam)), 1.0);
        }
        default: {
            // Plaster, cloth, leaves, adobe, fresco, packed earth: tone at the pattern's scale.
            let scale = max(unit, 0.05);
            d = flat_dressing(vec3<f32>(1.0 + 0.1 * noise(f.plane / scale)), 1.0);
        }
    }
    // Undersides darker, as every dressing's.
    let under = select(1.0, 0.8, f.up < 0.0);
    d.tone = d.tone * cloud * under;
    return d;
}

// The Flat path's `dress`: `dress_flat` for every pattern (`wear` and `world` unused).
fn dress(pattern: u32, f: Face, unit: f32, wear: f32, footprint: f32, world: vec3<f32>) -> Dressing {
    return dress_flat(pattern, f, unit, footprint);
}
