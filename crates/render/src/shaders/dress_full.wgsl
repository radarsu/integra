// The full dressings (dress.wgsl), every pattern at its best: all but the Flat path's modules.

// Lime plaster: troweled in broad clouds of tone, with arcs of the trowel, a fine sandy grain
// close up, hairline cracks here and there, and rain stains (`stains`).
fn plaster(f: Face, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane;
    let cloud = fbm(q * 0.45 + vec2<f32>(3.1, 7.7), 4);
    let blotch = fbm(q * 0.12 + vec2<f32>(9.4, 1.2), 3);
    // Trowel strokes: each patch of wall troweled its own way, in short sweeping arcs.
    let stroke_fade = 1.0 - smoothstep(0.004, 0.02, footprint);
    var stroke = 0.0;
    if (stroke_fade > 0.0) {
        let sweep = cells(q * 0.9);
        let angle = sweep.id * 6.283;
        let dir = vec2<f32>(cos(angle), sin(angle));
        let along = dot(q, dir);
        let across = dot(q, vec2<f32>(-dir.y, dir.x)) + 0.25 * sin(along * 2.2 + sweep.id * 9.0);
        stroke = noise(vec2<f32>(along * 1.3, across * 7.0) + sweep.id * 31.0) * stroke_fade;
    }
    let grain = fbm_d(q * 38.0, 3, footprint * 38.0);
    // Hairline cracks, in short runs here and there: along where a fractal noise crosses zero
    // (warped finely, so jagged at every scale), the distance from there estimated from its
    // gradient.
    let open = smoothstep(0.5, 0.68, noise(q * 0.35 + vec2<f32>(4.4, 8.8))) * smoothstep(0.1, 0.45, noise(q * 1.3 + vec2<f32>(2.0, 6.0)));
    var crack = 0.0;
    if (open > 0.0 && wear != 0.0) {
        let jag = vec2<f32>(noise(q * 9.0), noise(q * 9.0 + vec2<f32>(3.7, 9.1))) * 0.05;
        let n = fbm_d(q * 0.7 + jag + vec2<f32>(7.3, 2.9), 5, footprint * 0.7);
        let away = abs(n.x) / max(length(n.yz) * 0.7, 0.05);
        crack = line_coverage(away, 0.0012 + 0.0015 * open, footprint * 0.7) * open * wear * 2.0;
    }
    d.tone = vec3<f32>((1.0 + 0.1 * cloud + 0.04 * stroke + 0.03 * grain.x) * (1.0 - 0.12 * smoothstep(0.0, 0.5, blotch) * (0.4 + wear)));
    // Old lime warms towards ochre where the cloud is darker.
    d.tone = d.tone * mix(vec3<f32>(1.0), vec3<f32>(1.02, 0.99, 0.94), smoothstep(-0.2, 0.4, -cloud));
    d.tone = d.tone * (1.0 - 0.5 * min(crack, 1.0)) * stains(f, wear);
    d.tilt = -grain.yz * 0.012 + vec2<f32>(stroke * 0.03, 0.0);
    d.occlusion = 1.0 - 0.4 * min(crack, 1.0);
    d.roughness = 0.04 * cloud;
    d.glow = 1.0;
    d.bevel = 1.6;
    return d;
}

// Roof tiles: rows of concave pan tiles with a round cap tile over each joint
// between them, laid in courses from the eaves up, each course lapping over the one above, so a
// course's lower edge stands proud with its shadow beneath; each tile its own tone and glaze;
// lichen and grime in the pans towards the eaves. `unit` is a pan and cap's width together; a
// course shows 0.85 of it.
fn tiles(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let height = unit * 0.85;
    let course = floor(rise / height);
    let fc = rise / height - course;
    let col_f = f.uv.x / unit;
    let col = floor(col_f);
    let p = col_f - col;
    let id = hash2(vec2<i32>(i32(col), i32(course)));
    let id2 = hash2(vec2<i32>(i32(col) + 17, i32(course) * 3 + 5));
    // Far away the courses merge into their average (and the profile's shadows with them).
    let detail = 1.0 - smoothstep(unit * 0.06, unit * 0.3, footprint);
    // Across the tile: the cap, a half round over 0..CAP, then the pan, a shallow trough.
    let cap = 0.3;
    var slope: f32;
    var crease: f32;
    var on_cap: f32;
    if (p < cap) {
        let x = clamp((p - cap * 0.5) / (cap * 0.5), -0.97, 0.97);
        slope = -x / sqrt(1.0 - x * x);
        crease = 1.0 - smoothstep(0.75, 0.97, abs(x));
        on_cap = 1.0;
    } else {
        let s = (p - cap) / (1.0 - cap);
        slope = -0.36 * cos(3.14159 * s);
        crease = smoothstep(0.0, 0.12, s) * smoothstep(1.0, 0.88, s);
        on_cap = 0.0;
    }
    // Each tile lies steeper than the roof: thick where it laps over the course below, thin where
    // it slides under the next.
    var tilt = vec2<f32>(-slope * 0.6, 0.14 + 0.05 * (id2 - 0.5)) * detail;
    // The butt: the course's lower edge, its face turned down the slope, and the shadow it casts
    // on the course below (the top of each course), deeper in the pans than on the caps.
    let lip = line_coverage(fc, 0.045, footprint / height) * detail;
    let under = smoothstep(0.6, 1.0, fc) * detail * mix(1.0, 0.6, on_cap);
    tilt = mix(tilt, vec2<f32>(0.0, 1.2), lip);
    var tone = (0.88 + 0.24 * id) * mix(0.9, 1.08, on_cap * detail + (1.0 - detail) * 0.3);
    tone = tone * (1.0 - 0.45 * under) * (1.0 - 0.3 * lip) * mix(1.0, 0.6, (1.0 - crease) * detail);
    // Lichen and grime gather in the pans, more towards the eaves and in broad patches.
    let lichen = smoothstep(0.1, 0.6, fbm(f.plane * 0.35 + vec2<f32>(2.3, 5.1), 3) + 0.5 * exp(-rise / 2.5) - 0.3);
    let grime = lichen * mix(0.4, 1.0, (1.0 - on_cap) * detail + (1.0 - detail) * 0.6) * wear;
    var color = vec3<f32>(tone);
    color = mix(color, color * vec3<f32>(0.62, 0.68, 0.5), grime * 0.8);
    // Glaze: a fine speckle.
    let glaze = 1.0 - smoothstep(0.002, 0.008, footprint);
    if (glaze > 0.0) {
        let speck = noise(f.plane * 55.0) * glaze;
        color = color * (1.0 + 0.05 * speck);
    }
    d.tone = color;
    d.tilt = tilt;
    d.occlusion = mix(1.0, 0.4, under) * mix(1.0, 0.55, (1.0 - crease) * detail) * mix(1.0, 0.85, 1.0 - detail);
    d.roughness = -0.15 * (id2 - 0.3) + 0.25 * grime + 0.1 * under;
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// An eave's front under tiles (an upright face of a building's mesh): the ends of the bottom
// course from below, in line with the caps and pans of `tiles` (the same columns along the
// eaves). Over a strip of the board they rest on, a round end tile closes each cap (a domed disc
// with a raised ring), and between them the pans' ends arch up over dark hollows; above them,
// the tiles' thickness seen edge on.
fn tile_ends(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let col_f = f.uv.x / unit;
    // From the nearest cap's middle (`tiles`: caps over 0..0.3 of each column), metres along.
    let from_cap = (fract(col_f - 0.15 + 0.5) - 0.5) * unit;
    let q = fract(col_f - 0.15);
    let id = hash2(vec2<i32>(i32(floor(col_f - 0.15 + 0.5)), 7));
    let r = unit * 0.25;
    // The board the ends rest on (a roof's front is 0.33 to 0.41 m: board, ends, a little edge).
    let board = 0.1;
    let centre = board + r;
    let detail = 1.0 - smoothstep(r * 0.15, r * 0.6, footprint);
    let fp = max(footprint, 1e-4);
    // The round end: a dome, a raised ring near its rim, a boss in its middle.
    let dx = from_cap;
    let dy = rise - centre;
    let dist = sqrt(dx * dx + dy * dy);
    let disc = 1.0 - smoothstep(r - fp, r + fp, dist);
    let ring = line_coverage(abs(dist - r * 0.74), r * 0.07, fp);
    let boss = 1.0 - smoothstep(r * 0.22 - fp, r * 0.22 + fp, dist);
    // A pan's end: its lower edge arches up between the caps, a hollow under it.
    let arch = board + r * (0.45 + 0.75 * sin(3.14159 * q));
    let hollow = (1.0 - smoothstep(arch - fp, arch + fp, rise)) * smoothstep(board - fp, board + fp, rise);
    let lip = line_coverage(rise - arch, 0.008, fp);
    let on_board = 1.0 - smoothstep(board - fp, board + fp, rise);
    // Above the row of ends: the tiles' edges, a little darker than their tops.
    var tone = (0.82 + 0.16 * id);
    var tilt = vec2<f32>(0.0, 0.15 * lip);
    var occlusion = 1.0;
    // Board: under the tiles, in their shade, a dark line where they overhang it.
    let overhang = line_coverage(board - rise, 0.012, fp);
    tone = mix(tone, 0.36 * (1.0 - 0.5 * overhang), on_board * (1.0 - disc));
    occlusion = mix(occlusion, 0.55, on_board * (1.0 - disc));
    // Hollows under the pans' ends.
    tone = mix(tone, 0.22, hollow * (1.0 - disc));
    occlusion = mix(occlusion, 0.3, hollow * (1.0 - disc));
    // The disc on top of everything: domed, its ring and boss standing out, darker in the gap
    // round its rim.
    let dome = vec2<f32>(dx, -dy) / r;
    let ring_lean = vec2<f32>(dx, -dy) / max(dist, 1e-4) * select(-1.0, 1.0, dist > r * 0.74);
    tilt = mix(tilt, dome * 0.5 + ring_lean * ring * 0.6 + dome * boss * 0.8, disc);
    tone = mix(tone, (0.95 + 0.12 * id) * (1.0 + 0.12 * ring + 0.1 * boss), disc);
    let rim_shade = line_coverage(abs(dist - r), 0.006, fp);
    tone = tone * (1.0 - 0.45 * rim_shade);
    occlusion = occlusion * (1.0 - 0.4 * rim_shade);
    // Far away it is all one band, its average.
    tone = mix(0.62, tone, detail);
    occlusion = mix(0.75, occlusion, detail);
    // Rain drips off here: grime streaks the ends.
    let streak = smoothstep(-0.1, 0.6, noise(vec2<f32>(f.plane.x * 3.0, 1.7))) * wear * (1.0 - smoothstep(0.05, 0.2, footprint));
    d.tone = vec3<f32>(tone * (1.0 - 0.25 * streak));
    d.tilt = tilt * detail;
    d.occlusion = occlusion;
    d.roughness = 0.1 * hollow - 0.08 * disc;
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// Thatch: a thick mass of straw combed down the slope, laid in courses from the eaves up whose
// butts show only faintly; fine streaks of straw, each bundle its own tone; weathered grey on the
// open slope, darker and mossy towards the eaves.
fn thatch(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let x = f.uv.x;
    let height = unit;
    // Ragged butts: the course line wanders along the eaves.
    let ragged = 0.25 * noise(vec2<f32>(x * 2.3, floor(rise / height) * 7.0)) + 0.1 * noise(vec2<f32>(x * 23.0, rise * 0.3));
    let c = rise / height + ragged;
    let course = floor(c);
    let fc = c - course;
    let detail = 1.0 - smoothstep(0.003, 0.02, footprint);
    // Straw: streaks running down the slope (fine across, long along), in two sizes, and bundles
    // of tone a hand's width across.
    let fine = noise_d(vec2<f32>(x * 90.0, rise * 1.6 + course * 13.0));
    let mid = noise_d(vec2<f32>(x * 24.0, rise * 0.7 + course * 5.0));
    let bundle = noise(vec2<f32>(x * 5.0, rise * 0.35 + course * 3.1));
    var tone = (1.0 + 0.16 * bundle) * (1.0 + 0.14 * mid.x + 0.2 * fine.x * detail);
    // The faint shade under the butt of the course above, and the butt's darker cut ends.
    let under = smoothstep(0.7, 1.0, fc);
    let butt = 1.0 - smoothstep(0.0, 0.08, fc);
    tone = tone * (1.0 - 0.16 * under) * (1.0 - 0.18 * butt * detail);
    var color = vec3<f32>(tone);
    // Weathered straw greys on the open slope (more higher up); moss in patches nearer the eaves.
    let grey = smoothstep(-0.4, 0.4, fbm(f.plane * 0.2 + vec2<f32>(6.2, 0.7), 3) + 0.1 * rise) * wear;
    color = mix(color, vec3<f32>(dot(color, vec3<f32>(0.33))) * vec3<f32>(0.92, 0.93, 0.98), grey * 0.6);
    let moss = smoothstep(0.2, 0.7, fbm(f.plane * 0.6 + vec2<f32>(1.1, 9.3), 3) + 0.6 * exp(-rise / 1.5) - 0.35) * wear;
    color = mix(color, color * vec3<f32>(0.55, 0.7, 0.38), moss * 0.7);
    // Rain darkens the eaves' edge where it drips off.
    color = color * (1.0 - 0.25 * wear * exp(-rise / 0.6));
    d.tone = color;
    d.tilt = vec2<f32>(-(fine.y * 0.03 * detail + mid.y * 0.04), 0.1 * butt + 0.04);
    d.occlusion = mix(1.0, 0.75, under) * (0.85 + 0.15 * (fine.x * 0.5 + 0.5) * detail);
    d.roughness = 0.1;
    d.glow = 1.0;
    d.bevel = 2.0;
    return d;
}

// Floor matting: mats twice as long as wide (`unit` wide) in a running bond, each a weave of rush
// across its length between two cloth borders along its long sides.
fn matting(f: Face, unit: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    var grain = vec2<f32>(0.0);
    // Mats run along the face's longer side (a box's longer horizontal side).
    var g = f;
    g.along_t = f.size.x >= f.size.y;
    let length = unit * 2.0;
    var s: Stone;
    var along: f32;
    var across: f32;
    var width: f32;
    if (g.along_t) {
        let n = max(1.0, round(f.size.y / unit));
        width = f.size.y / n;
        let row = min(floor(f.uv.y / width), n - 1.0);
        let x = f.uv.x + select(0.0, length * 0.5, (i32(row) & 1) == 1);
        let seg = floor(x / length);
        along = x - seg * length;
        across = f.uv.y - row * width;
        s = stone_in(vec2<f32>(along, across), vec2<f32>(length, width), vec2<i32>(i32(seg), i32(row)));
    } else {
        let n = max(1.0, round(f.size.x / unit));
        width = f.size.x / n;
        let row = min(floor(f.uv.x / width), n - 1.0);
        let y = f.uv.y + select(0.0, length * 0.5, (i32(row) & 1) == 1);
        let seg = floor(y / length);
        along = y - seg * length;
        across = f.uv.x - row * width;
        s = swapped(stone_in(vec2<f32>(along, across), vec2<f32>(length, width), vec2<i32>(i32(seg), i32(row))));
    }
    let detail = 1.0 - smoothstep(0.002, 0.01, footprint);
    // The weave: fine ridges across the mat, a stripe every few, faint lengthwise warp.
    let weave = sin(along * 6.2832 / 0.012) * detail;
    let warp = noise(vec2<f32>(across * 40.0, along * 2.0));
    let rush = (0.94 + 0.12 * s.id.x) * (1.0 + 0.05 * weave + 0.04 * warp);
    // Borders: dark cloth along the long sides.
    let border_w = 0.045;
    let edge_long = min(across, width - across);
    let border = 1.0 - smoothstep(border_w - footprint, border_w + footprint, edge_long);
    var color = vec3<f32>(rush) * mix(vec3<f32>(1.0), vec3<f32>(1.03, 1.0, 0.9), s.id.y);
    color = mix(color, vec3<f32>(0.13, 0.12, 0.11), border);
    // The joint between mats.
    let joint = line_coverage(s.edge, 0.002, footprint);
    color = color * (1.0 - 0.6 * joint);
    let lean = select(vec2<f32>(0.0, weave * 0.05), vec2<f32>(weave * 0.05, 0.0), g.along_t);
    d.tone = color;
    d.tilt = lean * (1.0 - border);
    d.occlusion = 1.0 - 0.4 * joint;
    d.roughness = -0.05 * border;
    d.glow = 1.0;
    d.bevel = 0.5;
    return d;
}

// Leaves: a dense mass of leaves `unit` across (crops in a bed, a hedge), each its own tone, hue
// and tilt, dark gaps between them, in clumps; sides darker towards their foot.
fn leaves(f: Face, unit: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane / unit;
    let pixel = footprint / unit;
    let detail = 1.0 - smoothstep(0.08, 0.4, pixel);
    let c = cells(q);
    let c2 = cells(q * 0.55 + vec2<f32>(3.3, 7.1));
    let gap = (1.0 - smoothstep(0.02, 0.14, min(c.border, c2.border * 1.8))) * detail;
    let clump = fbm(q * 0.12 + vec2<f32>(1.7, 4.2), 3);
    var tone = (0.72 + 0.5 * c.id) * (1.0 + 0.25 * clump);
    tone = mix(0.95 + 0.25 * clump, tone, detail);
    var color = vec3<f32>(tone) * mix(vec3<f32>(1.0), vec3<f32>(1.12, 1.06, 0.78), smoothstep(0.6, 1.0, c2.id) * 0.6);
    color = color * (1.0 - 0.6 * gap);
    if (f.up == 0.0) {
        color = color * mix(1.0, 0.55, smoothstep(0.0, 1.0, f.uv.y / max(f.size.y, 0.01)));
    }
    let facet = fract(c.id * vec2<f32>(17.31, 41.73)) - 0.5;
    d.tone = color;
    d.tilt = (facet * 0.9 - c.offset * 0.8) * detail;
    d.occlusion = mix(1.0, 0.45, gap) * mix(1.0, 0.85, 1.0 - detail);
    d.roughness = 0.0;
    d.glow = 1.0;
    d.bevel = 4.0;
    return d;
}

// Cloth hung or stretched (a door curtain, an awning): soft folds `unit` apart running down it, a fine
// weave up close, the dye faded by the sun towards its top and darker in the folds.
fn cloth(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let x = f.plane.x / unit + 0.35 * noise(vec2<f32>(f.plane.x * 1.3, f.plane.y * 0.6));
    let phase = x * 6.2832;
    let fold = sin(phase);
    let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.3, footprint);
    let weave_fade = 1.0 - smoothstep(0.0008, 0.003, footprint);
    let weave = (sin(f.plane.x * 2400.0) * sin(f.plane.y * 2400.0)) * weave_fade;
    let fade = exp(-f.uv.y / 0.8);
    var color = vec3<f32>((1.0 + 0.12 * fold * detail) * (1.0 + 0.04 * weave));
    color = mix(color, color * vec3<f32>(1.25, 1.2, 1.15) + vec3<f32>(0.03), fade * wear * 0.6 * select(0.0, 1.0, f.up == 0.0));
    d.tone = color;
    d.tilt = vec2<f32>(cos(phase) * 0.35 * detail, 0.0);
    d.occlusion = mix(1.0, 0.8, (0.5 - 0.5 * fold) * detail);
    d.roughness = 0.04 * weave;
    d.glow = 1.0;
    d.bevel = 2.5;
    return d;
}

// Natural rock: the one rock every surface is drawn with (a box of `rock`, the ground's rock
// layer: cliffs, outcrops, dug rock). Fractured into blocks `unit` across (on a side, beds wider
// than tall), each turned its own way, its own tone and hue, swelling a little over its face;
// cracks between them millimetres to two centimetres wide whatever the module, opening and
// closing along their length, the rock beside them rounding down into them; hairline fractures
// across the blocks up close; granular relief and crystals down to the pixel; tone clouds over
// metres. Sides: banded beds and dark streaks where water runs down. Tops: pale lichen; worn,
// moss creeps out of the cracks. Far away the blocks merge into their average.
fn rock(f: Face, unit: f32, wear: f32, footprint: f32, world: vec3<f32>) -> Dressing {
    var d: Dressing;
    let q = f.plane / unit;
    let pixel = footprint / unit;
    let side = f.up == 0.0;
    // Pieces: warped cells, so their borders wander rather than run straight. Where none can be made
    // out they, their cracks and the lips of those are not worked out, only their mean.
    let stretch = select(vec2<f32>(1.0), vec2<f32>(0.75, 1.45), side);
    let blocks = 1.0 - smoothstep(0.08, 0.35, pixel);
    let apart = blocks > 0.0;
    var c = Cell(vec2<f32>(0.0), 1.0, 0.5);
    var open = 0.65;
    if (apart) {
        let warp = vec2<f32>(noise(q * 1.9), noise(q * 1.9 + vec2<f32>(4.1, 7.3))) * 0.1;
        c = cells(q * stretch + warp);
        open = smoothstep(-0.3, 0.2, noise(q * 0.9 + vec2<f32>(5.3, 2.1)));
    }
    let facet = (fract(c.id * vec2<f32>(17.31, 41.73)) - 0.5) * select(0.1, 0.18, side) * blocks;
    let body = fbm_d(q * 1.6, 4, pixel * 1.6);
    // Joints: how far the point is from its block's edge, metres; the crack's half width there.
    let edge = c.border / max(stretch.y, 1.0) * unit;
    var width = 0.0;
    var crack = 0.0;
    if (apart) {
        width = (0.003 + 0.007 * (noise(q * 3.1) * 0.5 + 0.5) + 0.004 * wear) * open;
        crack = line_coverage(edge, width, footprint) * open;
    }
    // The lip is never narrower than a little of the block, so blocks still read as blocks from
    // across a course; grime gathers in a broader band along every joint (as masonry's does).
    let lip_width = max(0.025 + 0.02 * wear, unit * 0.018);
    let lip = (1.0 - smoothstep(width, width + lip_width, edge)) * open * (1.0 - smoothstep(lip_width * 0.4, lip_width * 1.6, footprint));
    let dirt = select(0.2, 1.0 - smoothstep(0.0, 0.06 + unit * 0.03, edge), apart) * mix(0.4, 1.0, open);
    // Micro: hairline fractures (where a fractal noise crosses zero, the distance estimated from
    // its gradient), granular relief and crystals, all in metres.
    var hair = 0.0;
    if (footprint < 0.03) {
        let k = 1.3;
        let jag = vec2<f32>(noise(f.plane * 7.0), noise(f.plane * 7.0 + vec2<f32>(3.7, 9.1))) * 0.04;
        let h = fbm_d(f.plane * k + jag + vec2<f32>(7.3, 2.9), 4, footprint * k);
        let away = abs(h.x) / max(length(h.yz) * k, 0.05);
        let patchy = smoothstep(0.6, 0.8, noise(f.plane * 0.45 + vec2<f32>(1.7, 8.2)) * 0.5 + 0.5) * smoothstep(0.1, 0.5, noise(f.plane * 2.1 + vec2<f32>(6.3, 0.4)));
        hair = line_coverage(away, 0.0008 + 0.0012 * patchy, footprint) * patchy * (1.0 - smoothstep(0.01, 0.03, footprint));
    }
    let grain = fbm_d(f.plane * 11.0 + c.id * 31.0, 3, footprint * 11.0);
    // Tone: the block's own (fading to the mean far away), its swell, the grain and crystals,
    // clouds over metres.
    let cloud = fbm_seen(f.plane * 0.17 + vec2<f32>(2.9, 6.1), 3, footprint * 0.17);
    let own = mix(1.0, 0.9 + 0.2 * c.id, blocks);
    let hue = mix(vec3<f32>(1.0), mix(vec3<f32>(0.97, 1.0, 1.04), vec3<f32>(1.05, 1.0, 0.93), fract(c.id * 7.13)), blocks);
    var tone = vec3<f32>(own * (1.0 + 0.12 * body.x + 0.06 * grain.x + fleck(f.plane, footprint)) * (1.0 + 0.1 * cloud)) * hue;
    tone = tone * (1.0 - 0.7 * crack) * (1.0 - 0.15 * lip) * (1.0 - 0.12 * dirt * (0.5 + wear)) * (1.0 - 0.45 * hair);
    var tilt = facet - body.yz * 0.16 - grain.yz * 0.025;
    // The rock beside a crack falls away into it: away from the block's middle.
    tilt = tilt - normalize(c.offset / stretch + vec2<f32>(1e-5)) * lip * 0.25;
    // Weather.
    let lichen = smoothstep(0.3, 0.65, fbm_seen(f.plane * 0.8 + vec2<f32>(3.3, 1.1), 3, footprint * 0.8) + 0.15) * select(0.25, 1.0, f.up > 0.0) * wear;
    let moss = smoothstep(0.25, 0.7, fbm_seen(f.plane * 0.5 + vec2<f32>(8.1, 2.6), 3, footprint * 0.5) + 0.45 * (crack + lip)) * wear * select(0.25, 1.0, f.up > 0.0);
    if (side) {
        // Beds, banded in tone; dark streaks down the fall line where water runs.
        let layer = world.y / unit * 2.4 + body.x * 0.7;
        let band = noise(vec2<f32>(layer, f.plane.x * 0.03 / unit));
        let warm = mix(vec3<f32>(0.96, 1.0, 1.05), vec3<f32>(1.06, 1.0, 0.92), band * 0.5 + 0.5);
        // (An octave of `fbm_seen` is half as strong as `noise`.)
        let streak = smoothstep(0.1, 0.7, 2.0 * fbm_seen(vec2<f32>(f.plane.x * 1.4, f.plane.y * 0.12), 1, footprint * 1.4));
        tone = tone * (1.0 + 0.1 * band) * warm * (1.0 - 0.2 * wear * streak);
    } else if (f.up > 0.0) {
        tone = tone * 1.06;
    } else {
        tone = tone * 0.82;
    }
    tone = mix(tone, tone * vec3<f32>(1.22, 1.22, 1.06) + vec3<f32>(0.015), lichen * 0.4 * (1.0 - crack));
    tone = mix(tone, tone * vec3<f32>(0.6, 0.72, 0.45), moss * 0.5);
    d.tone = tone;
    d.tilt = tilt * (1.0 - crack);
    d.occlusion = (1.0 - 0.55 * crack) * (1.0 - 0.2 * lip) * (1.0 - 0.3 * hair);
    d.roughness = 0.08 * crack + 0.06 * moss - 0.03 * lichen;
    d.glow = 1.0;
    d.bevel = 3.0;
    d.height = clamp(0.5 + 0.3 * body.x + 0.15 * (c.id - 0.5) * blocks - 0.45 * crack - 0.25 * lip, 0.0, 1.0);
    return d;
}

// ---- constructions of pieces ----------------------------------------------------------------------

// How a piece of stonework or brickwork is shaded at its joints: how much of the pixel is joint
// (box filtered; far away, where joints crowd a pixel, their average share `mean`), the lean of
// the piece's edge rounding down into the joint over `round_r` metres, and occlusion (dark in the
// joint, a little round its lips).
struct Work {
    in_joint: f32,
    tilt: vec2<f32>,
    occlusion: f32,
    detail: f32,
};

fn work(s: Stone, joint: f32, round_r: f32, footprint: f32, mean: f32) -> Work {
    var w: Work;
    let far = smoothstep(round_r * 3.0, round_r * 12.0, footprint);
    w.in_joint = mix(line_coverage(s.edge, joint, footprint), mean, far);
    w.detail = 1.0 - smoothstep(round_r * 0.4, round_r * 2.0, footprint);
    let k = clamp(1.0 - (s.edge - joint) / round_r, 0.0, 1.0) * (1.0 - w.in_joint);
    w.tilt = s.toward * (k * k * 0.75 * w.detail) * (1.0 - far);
    let lip = smoothstep(0.0, round_r * 1.6 + joint, s.edge - joint);
    w.occlusion = mix(mix(mix(0.62, 1.0, lip), 0.94, 1.0 - w.detail), 0.45, w.in_joint);
    return w;
}



// Stems of straw chopped into mud: short bright strokes a few centimetres long, each its own way,
// in metres on the face's plane; gone where they shrink below a pixel.
fn straw(q: vec2<f32>, footprint: f32) -> f32 {
    if (footprint > 0.004) {
        return 0.0;
    }
    let c = cells(q * 28.0);
    let a = c.id * 6.283;
    let dir = vec2<f32>(cos(a), sin(a));
    let along = dot(-c.offset, dir);
    let across = dot(-c.offset, vec2<f32>(-dir.y, dir.x));
    let stem = line_coverage(across / 28.0, 0.0007, footprint) * (1.0 - smoothstep(0.25, 0.4, abs(along))) * step(0.55, c.id);
    return stem * (1.0 - smoothstep(0.002, 0.004, footprint));
}

// Grit: sand grains and tiny stones a millimetre or two across, a tone offset; gone below a pixel.
fn grit(q: vec2<f32>, footprint: f32) -> f32 {
    let near = 1.0 - smoothstep(0.002, 0.008, footprint);
    return ((hash2(vec2<i32>(floor(q * 400.0))) - 0.5) * 0.7 + noise(q * 120.0) * 0.3) * near;
}

// ---- earthen walls -------------------------------------------------------------------------------

// Adobe: mud plaster smoothed by hand in soft swells and palm strokes, straw and grit in it, a net
// of shrinkage cracks where it has dried, eroded rough low on the wall.
fn adobe(f: Face, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane;
    let swell = cells(q * 1.7 + vec2<f32>(noise(q * 0.8), noise(q * 0.8 + vec2<f32>(5.0, 2.0))) * 0.4);
    let palm = 1.0 - smoothstep(0.0, 0.45, length(swell.offset));
    let cloud = fbm(q * 0.35 + vec2<f32>(1.3, 8.2), 4);
    let body = fbm_d(q * 6.0, 3, footprint * 6.0);
    let g = grit(q, footprint);
    let s = straw(q, footprint);
    // Shrinkage cracks: the borders of cells a hand across, open where the mud dried fastest.
    let net = cells(q * 3.2 + vec2<f32>(noise(q * 7.0), noise(q * 7.0 + vec2<f32>(3.0, 1.0))) * 0.15);
    let open = smoothstep(0.1, 0.6, noise(q * 0.6 + vec2<f32>(7.7, 2.2)) * 0.5 + 0.5) * (0.3 + wear);
    let crack = line_coverage(net.border / 3.2, 0.0006 + 0.0012 * open, footprint) * open;
    // Eroded low on a wall: rougher, grittier, the straw showing.
    let height = f.size.y - f.uv.y;
    let eroded = select(0.0, (1.0 - smoothstep(0.1, 0.6, height)) * wear, f.up == 0.0);
    var tone = (1.0 + 0.1 * cloud + 0.05 * palm + 0.06 * body.x + 0.12 * g * (0.5 + eroded)) * (1.0 - 0.45 * crack);
    var color = vec3<f32>(tone) * mix(vec3<f32>(1.0), vec3<f32>(1.04, 1.0, 0.93), smoothstep(-0.3, 0.3, cloud));
    color = mix(color, color * vec3<f32>(1.35, 1.25, 0.9), s * 0.7);
    d.tone = color;
    d.tilt = -swell.offset * 0.08 * palm - body.yz * (0.02 + 0.05 * eroded);
    d.occlusion = (1.0 - 0.5 * crack) * (1.0 - 0.06 * eroded);
    d.roughness = 0.05 + 0.1 * eroded;
    d.glow = 1.0;
    d.bevel = 3.0;
    return d;
}

// Rammed earth: lifts `unit` high, each in thin strata of slightly different earths, pebbles in
// the mix, a formwork joint between lifts with the putlog holes of the forms along it, fluted by
// rain down the face.
fn rammed(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane;
    let height = select(f.plane.y * -1.0, f.size.y - f.uv.y, f.size.y < 4000.0);
    let lifts = max(1.0, round(f.size.y / unit));
    let lift_h = select(unit, f.size.y / lifts, f.size.y < 4000.0);
    let lift = floor(height / lift_h);
    let in_lift = height - lift * lift_h;
    let lift_id = hash2(vec2<i32>(i32(lift), 23));
    // Strata: thin layers, wavering a little along the wall.
    let warp = noise(vec2<f32>(q.x * 0.4, lift * 3.1)) * 0.03;
    // Each band fades to its average where it narrows to a pixel or two.
    let strata = noise(vec2<f32>(q.x * 0.15, (in_lift + warp) * 34.0 + lift * 7.0)) * (1.0 - smoothstep(0.008, 0.03, footprint));
    let strata_fine = noise(vec2<f32>(q.x * 0.6, (in_lift + warp) * 120.0)) * (1.0 - smoothstep(0.003, 0.012, footprint));
    // The formwork joint and its putlog holes.
    let lifts_far = smoothstep(lift_h * 0.05, lift_h * 0.25, footprint);
    let joint = mix(line_coverage(in_lift, 0.004, footprint) + line_coverage(lift_h - in_lift, 0.004, footprint), 0.008 / lift_h, lifts_far);
    let hole_x = (fract(q.x / 1.2 + lift_id) - 0.5) * 1.2;
    let hole = (1.0 - smoothstep(0.025, 0.025 + footprint, abs(hole_x))) * (1.0 - smoothstep(0.025, 0.025 + footprint, abs(in_lift - 0.04))) * (1.0 - lifts_far);
    // Pebbles: a few, a centimetre or three, domed.
    let c = cells(q * 22.0);
    let pebble = (1.0 - smoothstep(0.22, 0.32, length(c.offset))) * step(0.72, c.id) * (1.0 - smoothstep(0.004, 0.015, footprint));
    // Rain flutes.
    let flute = noise_d(vec2<f32>(q.x * 7.0, height * 0.25));
    let fluting = wear * smoothstep(0.0, 1.0, height / max(f.size.y, 0.5));
    let g = grit(q, footprint);
    var tone = mix(0.92 + 0.16 * lift_id, 1.0, lifts_far) * (1.0 + 0.08 * strata + 0.05 * strata_fine + 0.1 * g) * (1.0 - 0.3 * min(joint, 1.0)) * (1.0 - 0.75 * hole);
    var color = vec3<f32>(tone) * mix(vec3<f32>(1.03, 1.0, 0.95), vec3<f32>(0.96, 1.0, 1.04), strata * 0.5 + 0.5);
    color = mix(color, color * vec3<f32>(0.85 + 0.4 * c.id, 0.85 + 0.35 * c.id, 0.8 + 0.3 * c.id), pebble);
    d.tone = color;
    d.tilt = vec2<f32>(flute.y * 0.08 * fluting, 0.0) - c.offset * pebble * 0.6 + vec2<f32>(0.0, strata * 0.02);
    d.occlusion = (1.0 - 0.3 * min(joint, 1.0)) * (1.0 - 0.7 * hole) * (1.0 - 0.1 * fluting * (flute.x * 0.5 + 0.5));
    d.roughness = 0.04 * strata;
    d.glow = 1.0;
    d.bevel = 2.5;
    return d;
}

// Sun-dried mud brick: bricks a module long in thick mud mortar eroded back, their arrises worn
// round, straw in both, each brick its own tone.
fn mudbrick(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    var s: Stone;
    if (f.up == 0.0) {
        s = bricks(f.uv, f.size, unit, unit * 0.42);
    } else {
        s = flags(f.uv, f.size, unit * 0.5, false);
    }
    let joint = 0.008 + 0.006 * wear;
    let w = work(s, joint, 0.02 + 0.025 * wear, footprint, 0.06);
    let q = f.plane;
    let body = fbm_d(q * 5.0 + s.id * 9.0, 3, footprint * 5.0);
    let g = grit(q, footprint);
    let st = straw(q, footprint);
    var brick = (0.85 + 0.3 * s.id.x) * (1.0 + 0.08 * body.x + 0.1 * g);
    var color = vec3<f32>(brick) * mix(vec3<f32>(1.04, 1.0, 0.94), vec3<f32>(0.96, 1.0, 1.03), s.id.y);
    color = mix(color, color * vec3<f32>(1.3, 1.2, 0.9), st * 0.6);
    // The mortar: the same mud, darker and recessed.
    color = mix(color, vec3<f32>(0.72 + 0.1 * g), w.in_joint);
    d.tone = color;
    d.tilt = (w.tilt - body.yz * 0.04) * (1.0 - w.in_joint) + (s.id - 0.5) * 0.04 * w.detail;
    d.occlusion = w.occlusion;
    d.roughness = 0.05 * w.in_joint;
    d.glow = 1.0;
    d.bevel = 3.0;
    return d;
}

// ---- stone ---------------------------------------------------------------------------------------

// Sandstone ashlar: warm blocks, fine bedding laminae, soft faces honeycombed and scalloped.
fn sandstone(f: Face, unit: f32, wear: f32, footprint: f32, world: vec3<f32>) -> Dressing {
    var d: Dressing;
    let s = ashlar(f, unit);
    let joint = 0.004 + 0.003 * wear;
    let w = work(s, joint, 0.008 + 0.03 * wear, footprint, 0.025);
    let q = f.plane;
    // Laminae: millimetre beds along the world's level, wavering.
    let bed = world.y * 70.0 + noise(q * 0.8 + s.id * 5.0) * 3.0;
    let laminae = noise(vec2<f32>(bed, s.id.x * 9.0)) * (1.0 - smoothstep(0.003, 0.012, footprint));
    let bands = noise(vec2<f32>(world.y * 6.0 + s.id.y * 4.0, q.x * 0.1));
    // Honeycomb: small hollows with thin rims, in patches, more low and with wear.
    let hc = cells(q * 30.0);
    let patch_ = smoothstep(0.45, 0.8, fbm(q * 0.9 + s.id * 3.0, 3) * 0.5 + 0.5 + 0.3 * wear);
    let hollow = smoothstep(0.1, 0.3, hc.border * 30.0 * 0.03) * patch_ * (1.0 - smoothstep(0.003, 0.012, footprint));
    let g = grit(q, footprint);
    let hue = mix(vec3<f32>(1.06, 0.98, 0.88), vec3<f32>(1.0, 0.94, 0.9), s.id.y) * mix(vec3<f32>(1.0), vec3<f32>(1.05, 0.95, 0.88), bands * 0.5 + 0.5);
    var tone = vec3<f32>((0.88 + 0.24 * s.id.x) * (1.0 + 0.05 * laminae + 0.06 * bands + 0.08 * g)) * hue;
    tone = tone * (1.0 - 0.25 * hollow);
    tone = mix(tone, vec3<f32>(0.5) * mix(vec3<f32>(1.0), tone, 0.4), w.in_joint);
    d.tone = tone;
    d.tilt = w.tilt + (s.id - 0.5) * 0.03 * w.detail - hc.offset * hollow * 0.5 + vec2<f32>(0.0, laminae * 0.03);
    d.occlusion = w.occlusion * (1.0 - 0.3 * hollow);
    d.roughness = 0.05 * hollow + 0.03 * bands;
    d.glow = 1.0;
    d.bevel = 1.8;
    return d;
}

// Coral stone: pale blocks pitted with pores of every size, showing the fossil coral's polyp cups
// and brain-like ridges in patches.
fn coral(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let s = ashlar(f, unit);
    let joint = 0.005 + 0.004 * wear;
    let w = work(s, joint, 0.012 + 0.03 * wear, footprint, 0.03);
    let q = f.plane + s.id * 17.0;
    // Pores at three sizes.
    var pore = 0.0;
    var lean = vec2<f32>(0.0);
    let scales = vec3<f32>(9.0, 26.0, 70.0);
    for (var i = 0; i < 3; i = i + 1) {
        let k = scales[i];
        let c = cells(q * k);
        let r = (0.08 + 0.14 * fract(c.id * 7.3)) * step(0.55 + 0.1 * f32(2 - i), c.id);
        let in_pore = (1.0 - smoothstep(r * 0.7, r, length(c.offset))) * (1.0 - smoothstep(0.3 / k, 1.2 / k, footprint));
        pore = max(pore, in_pore);
        lean = lean + c.offset * in_pore * 0.6;
    }
    // Fossil: brain coral meanders in some blocks, polyp cups in others.
    let kind = fract(s.id.x * 5.7);
    let meander = abs(fract(fbm(q * 3.0, 3) * 6.0) - 0.5);
    let ridge = (1.0 - smoothstep(0.08, 0.2, meander)) * step(0.6, kind) * (1.0 - smoothstep(0.003, 0.01, footprint));
    let cup = cells(q * 18.0);
    let ring = line_coverage(length(cup.offset) / 18.0 - 0.012, 0.002, footprint) * step(kind, 0.3);
    let g = grit(q, footprint);
    var tone = vec3<f32>((0.9 + 0.18 * s.id.y) * (1.0 + 0.1 * g + 0.08 * ridge + 0.06 * ring)) * mix(vec3<f32>(1.03, 1.0, 0.94), vec3<f32>(1.0, 1.0, 1.0), s.id.x);
    tone = tone * (1.0 - 0.38 * pore);
    tone = mix(tone, vec3<f32>(0.62) * mix(vec3<f32>(1.0), tone, 0.3), w.in_joint);
    d.tone = tone;
    d.tilt = w.tilt + lean - vec2<f32>(0.0, ridge * 0.1);
    d.occlusion = w.occlusion * (1.0 - 0.45 * pore);
    d.roughness = 0.1 * pore;
    d.glow = 1.0;
    d.bevel = 2.0;
    return d;
}

// Granite ashlar: big blocks, crisp joints, the stone a speckle of pale feldspar, grey quartz and
// black mica crystals, tooled with fine pick marks.
fn granite(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let s = ashlar(f, unit);
    let joint = 0.003 + 0.002 * wear;
    let w = work(s, joint, 0.005 + 0.015 * wear, footprint, 0.015);
    let q = f.plane + s.id * 31.0;
    let near = 1.0 - smoothstep(0.002, 0.008, footprint);
    let feld = cells(q * 120.0);
    let mica = cells(q * 260.0 + vec2<f32>(3.0, 7.0));
    var crystal = (feld.id - 0.5) * 0.35;
    crystal = crystal - 0.55 * step(0.86, mica.id) * (1.0 - smoothstep(0.25, 0.4, length(mica.offset)));
    crystal = crystal * near;
    let pink = step(0.7, feld.id) * near;
    let pick = cells(q * 40.0);
    let tooled = (1.0 - smoothstep(0.1, 0.25, length(pick.offset))) * (1.0 - smoothstep(0.004, 0.012, footprint));
    let cloud = fbm(f.plane * 0.4 + s.id * 4.0, 3);
    var tone = vec3<f32>((0.9 + 0.2 * s.id.x) * (1.0 + crystal + 0.06 * cloud) * (1.0 - 0.12 * tooled));
    tone = tone * mix(vec3<f32>(1.0), vec3<f32>(1.08, 0.97, 0.95), pink);
    tone = mix(tone, vec3<f32>(0.4) * mix(vec3<f32>(1.0), tone, 0.3), w.in_joint);
    d.tone = tone;
    d.tilt = w.tilt + (s.id - 0.5) * 0.015 * w.detail - pick.offset * tooled * 0.3;
    // Polished crystals catch the light: smoother where the mica and feldspar faces are.
    d.roughness = -0.08 * near * (feld.id - 0.5) + 0.05 * tooled;
    d.occlusion = w.occlusion * (1.0 - 0.15 * tooled);
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// Rubble: irregular stones a module across fitted without courses, domed, each its own tone; the
// gaps between them chinked with small stones or left dark and dry.
fn rubble(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane / unit;
    let stretch = select(vec2<f32>(1.0), vec2<f32>(0.8, 1.25), f.up == 0.0);
    let warp = vec2<f32>(noise(q * 1.7), noise(q * 1.7 + vec2<f32>(4.1, 7.3))) * 0.18;
    let c = cells(q * stretch + warp);
    let gap_m = c.border * unit;
    let gap = 0.012 + 0.012 * wear;
    // Chinking: small stones in the wider gaps.
    let small = cells(q * stretch * 4.5 + warp * 2.0 + vec2<f32>(9.0, 3.0));
    let chink = (1.0 - smoothstep(gap * 0.5, gap, gap_m)) * step(0.35, small.id);
    let small_body = 1.0 - smoothstep(0.25, 0.45, small.border * 0.0 + length(small.offset));
    let void_ = mix(line_coverage(gap_m, gap, footprint) * (1.0 - chink * small_body), gap * 2.0 / unit, smoothstep(0.15, 0.4, footprint / unit));
    let r = length(c.offset);
    let dome = 1.0 - smoothstep(0.0, 0.7, r);
    let blocks = 1.0 - smoothstep(0.08, 0.35, footprint / unit);
    let body = fbm_d(f.plane * 4.0 + c.id * 13.0, 3, footprint * 4.0);
    let g = grit(f.plane, footprint) + fleck(f.plane, footprint);
    let hue = mix(vec3<f32>(0.95, 1.0, 1.05), vec3<f32>(1.07, 1.0, 0.9), fract(c.id * 7.1));
    var tone = vec3<f32>(mix(1.0, 0.8 + 0.4 * c.id, blocks) * (1.0 + 0.1 * body.x + 0.08 * g) * (0.85 + 0.2 * dome)) * mix(vec3<f32>(1.0), hue, blocks);
    let small_tone = vec3<f32>(0.75 + 0.35 * small.id) * (0.9 + 0.1 * body.x);
    tone = mix(tone, small_tone, chink * small_body * blocks);
    tone = mix(tone, vec3<f32>(0.16), void_);
    let far = 1.0 - blocks;
    tone = mix(tone, vec3<f32>(0.82), far * 0.25);
    d.tone = tone;
    d.tilt = (-c.offset * 0.9 * dome * blocks - body.yz * 0.08) * (1.0 - void_);
    d.occlusion = mix(1.0 - 0.25 * (1.0 - dome), 0.25, void_) * mix(1.0, 0.85, far);
    d.roughness = 0.05 * body.x + 0.1 * void_;
    d.glow = 1.0;
    d.bevel = 3.0;
    d.height = clamp(0.5 + 0.4 * dome - 0.5 * void_, 0.0, 1.0);
    return d;
}

// Painted plaster with fresco bands: plaster washed in its colour, a frieze of painted bands under
// its top (scrolls between two stripes) and a dado over its foot, the paint flaking with wear.
fn fresco(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d = plaster(f, wear, footprint);
    if (f.up != 0.0) {
        return d;
    }
    let from_top = f.uv.y;
    let height = f.size.y - f.uv.y;
    let x = f.plane.x;
    let fp = footprint;
    // The frieze: a band `unit` tall a little under the top, a stripe either side.
    let top0 = unit * 0.25;
    let in_frieze = smoothstep(top0 - fp, top0 + fp, from_top) * (1.0 - smoothstep(top0 + unit - fp, top0 + unit + fp, from_top));
    let stripes = line_coverage(from_top - top0, unit * 0.04, fp) + line_coverage(from_top - top0 - unit, unit * 0.04, fp);
    // Running scrolls: a wave along it, its crests curling.
    let v = (from_top - top0) / unit - 0.5;
    let phase = x / unit * 6.2832;
    let wave = line_coverage(v - 0.25 * sin(phase), 0.05, fp / unit);
    let curl_at = vec2<f32>(fract(x / unit) - 0.25, v - 0.18);
    let curl = line_coverage(length(curl_at) - 0.15, 0.04, fp / unit) * step(0.0, curl_at.y);
    let motif = max(wave, curl) * in_frieze;
    // The dado: a darker field up to `unit` from the foot, a stripe over it.
    let in_dado = 1.0 - smoothstep(unit * 0.9 - fp, unit * 0.9 + fp, height);
    let dado_stripe = line_coverage(height - unit * 0.9, unit * 0.03, fp);
    // Flaking: the paint lost in patches back to the plaster.
    let flake = smoothstep(0.55, 0.7, fbm(f.plane * 3.0 + vec2<f32>(4.0, 9.0), 4) * 0.5 + 0.5 + 0.25 * wear) * (1.0 - smoothstep(0.004, 0.02, fp));
    let paint = (1.0 - flake);
    var tone = d.tone;
    tone = mix(tone, tone * vec3<f32>(0.62, 0.36, 0.26), in_frieze * paint * 0.85);
    tone = mix(tone, tone * vec3<f32>(0.95, 0.85, 0.5), motif * paint);
    tone = mix(tone, tone * vec3<f32>(0.2, 0.25, 0.35), min(stripes + dado_stripe, 1.0) * paint);
    tone = mix(tone, tone * vec3<f32>(0.5, 0.42, 0.36), in_dado * paint * 0.8);
    tone = mix(tone, tone * 1.06, flake * (in_frieze + in_dado));
    d.tone = tone;
    d.roughness = d.roughness - 0.08 * (in_frieze + in_dado) * paint;
    return d;
}

// ---- roofs ---------------------------------------------------------------------------------------

// Slate: thin slates `unit` wide in courses from the eaves up, half a slate's offset each course,
// lapping over the next with a ragged lower edge and its shadow under it; each its own tone and
// sheen, cleaved in fine layers.
fn slate(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let height = unit * 0.9;
    let course = floor(rise / height);
    let x = f.uv.x + select(0.0, unit * 0.5, (i32(course) & 1) == 1);
    let col = floor(x / unit);
    let id = hash2(vec2<i32>(i32(col), i32(course)));
    let id2 = hash2(vec2<i32>(i32(col) + 7, i32(course) * 3 + 1));
    let ragged = 0.03 * noise(vec2<f32>(x * 9.0, course * 3.0)) * unit;
    let fc = (rise - course * height + ragged) / height;
    let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.25, footprint);
    let side = line_coverage((fract(x / unit) - 0.5) * unit, unit * 0.5 - 0.003, footprint);
    let gap = 1.0 - side;
    let lip = line_coverage(fc * height, 0.006, footprint) * detail;
    let under = smoothstep(0.75, 1.0, fc) * detail;
    let cleave = noise(vec2<f32>(x * 3.0 + id * 9.0, rise * 140.0)) * (1.0 - smoothstep(0.002, 0.008, footprint));
    var tone = (0.82 + 0.3 * id) * (1.0 + 0.05 * cleave) * (1.0 - 0.4 * under) * (1.0 - 0.5 * gap * detail) * (1.0 - 0.25 * lip);
    tone = mix(0.95, tone, detail);
    let hue = mix(vec3<f32>(0.96, 0.99, 1.05), vec3<f32>(1.04, 1.0, 0.96), id2);
    d.tone = vec3<f32>(tone) * mix(vec3<f32>(1.0), hue, detail);
    d.tilt = vec2<f32>((id2 - 0.5) * 0.06, 0.12 + 0.04 * (id - 0.5)) * detail;
    d.tilt = mix(d.tilt, vec2<f32>(0.0, 1.1), lip);
    d.occlusion = mix(1.0, 0.45, under) * (1.0 - 0.4 * gap * detail) * mix(1.0, 0.85, 1.0 - detail);
    d.roughness = (id2 - 0.5) * 0.2 + 0.1 * under - 0.05;
    d.glow = 1.0;
    d.bevel = 0.8;
    return d;
}

// Wooden shingles: split shakes of uneven widths about `unit` in courses from the eaves up, grain
// down them, the butts' shadows, silvering and curling with age.
fn shingles(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let height = unit * 1.3;
    let course = floor(rise / height);
    let fc = rise / height - course;
    // Uneven widths: each course split where a noise along it crosses steps.
    let x = f.uv.x + hash2(vec2<i32>(i32(course), 3)) * unit * 3.0;
    let warp = x / unit + 0.35 * noise(vec2<f32>(x / unit * 0.7, course * 5.0));
    let col = floor(warp);
    let p = warp - col;
    let id = hash2(vec2<i32>(i32(col), i32(course) + 101));
    let id2 = hash2(vec2<i32>(i32(col) + 9, i32(course) * 7));
    let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.3, footprint);
    let gap = line_coverage(min(p, 1.0 - p) * unit, 0.003, footprint) * detail;
    let grain = noise_d(vec2<f32>(x * 60.0 + id * 40.0, rise * 2.0));
    let fine = noise(vec2<f32>(x * 300.0, rise * 6.0)) * (1.0 - smoothstep(0.001, 0.004, footprint));
    let lip = line_coverage(fc * height, 0.008, footprint) * detail;
    let under = smoothstep(0.7, 1.0, fc) * detail;
    // Curl at the butt's corners.
    let curl = (1.0 - smoothstep(0.0, 0.25, fc)) * abs(p - 0.5) * 2.0 * wear * detail;
    var tone = (0.78 + 0.4 * id) * (1.0 + 0.12 * grain.x + 0.06 * fine) * (1.0 - 0.45 * under) * (1.0 - 0.6 * gap) * (1.0 - 0.2 * lip);
    tone = mix(0.95, tone, detail);
    var color = vec3<f32>(tone);
    // Silvered with age (the older courses, the open slope).
    let silver = clamp(wear * (0.6 + 0.6 * id2) - 0.2, 0.0, 1.0);
    color = mix(color, vec3<f32>(luminance(color)) * vec3<f32>(1.25, 1.27, 1.32), silver * 0.7);
    d.tone = color;
    d.tilt = vec2<f32>(-grain.y * 0.004 + (p - 0.5) * curl * 0.6, 0.1 + 0.4 * curl) * detail;
    d.tilt = mix(d.tilt, vec2<f32>(0.0, 1.1), lip);
    d.occlusion = mix(1.0, 0.45, under) * (1.0 - 0.6 * gap) * mix(1.0, 0.85, 1.0 - detail);
    d.roughness = 0.06 * grain.x + 0.1 * silver;
    d.glow = 1.0;
    d.bevel = 1.5;
    return d;
}

// Round clay tiles: each course a run of waves (a pan curving into a roll) `unit` wide, laid from
// the eaves up, each tile's lower end following the wave, lapping over the course below.
fn kawara(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let height = unit * 1.0;
    let col_f = f.uv.x / unit;
    let col = floor(col_f);
    let p = col_f - col;
    // The wave: a pan (low) then a roll (high); its slope across.
    let h = 0.5 - 0.5 * cos(6.2832 * p);
    let slope = 3.14159 * sin(6.2832 * p);
    let wave = rise / height + 0.12 * h;
    let course = floor(wave);
    let fc = wave - course;
    let id = hash2(vec2<i32>(i32(col), i32(course)));
    let id2 = hash2(vec2<i32>(i32(col) + 13, i32(course) * 5 + 2));
    let detail = 1.0 - smoothstep(unit * 0.06, unit * 0.3, footprint);
    let lip = line_coverage(fc * height, 0.012, footprint) * detail;
    let under = smoothstep(0.65, 1.0, fc) * detail * mix(1.0, 0.6, h);
    var tilt = vec2<f32>(slope * 0.35, 0.12 + 0.04 * (id2 - 0.5)) * detail;
    tilt = mix(tilt, vec2<f32>(0.0, 1.2), lip);
    let trough = (1.0 - h) * detail;
    var tone = (0.88 + 0.24 * id) * (1.0 - 0.45 * under) * (1.0 - 0.3 * lip) * (1.0 - 0.25 * trough);
    tone = mix(0.8, tone, detail);
    let speck = noise(f.plane * 60.0) * (1.0 - smoothstep(0.002, 0.008, footprint));
    // Lichen and grime in the troughs, towards the eaves.
    let grime = smoothstep(0.1, 0.6, fbm(f.plane * 0.4 + vec2<f32>(2.0, 6.0), 3) + 0.5 * exp(-rise / 2.5) - 0.3) * wear * mix(0.5, 1.0, trough);
    var color = vec3<f32>(tone * (1.0 + 0.05 * speck));
    color = mix(color, color * vec3<f32>(0.62, 0.68, 0.5), grime * 0.7);
    d.tone = color;
    d.tilt = tilt;
    d.occlusion = mix(1.0, 0.4, under) * mix(1.0, 0.7, trough) * mix(1.0, 0.85, 1.0 - detail);
    // Glaze pools in the troughs and wears off the rolls.
    d.roughness = -0.12 * (id2 - 0.3) + 0.08 * h * wear + 0.2 * grime + 0.1 * under;
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// An eave's front under round tiles: the bottom course's ends, a wave of tile edges over dark
// hollows under each roll, over the board they rest on.
fn kawara_ends(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let rise = f.size.y - f.uv.y;
    let p = fract(f.uv.x / unit);
    let fp = max(footprint, 1e-4);
    let board = 0.1;
    let r = unit * 0.3;
    let h = 0.5 - 0.5 * cos(6.2832 * p);
    let edge = board + r * (0.25 + 0.9 * h);
    let thick = 0.018;
    let detail = 1.0 - smoothstep(r * 0.15, r * 0.6, footprint);
    let on_board = 1.0 - smoothstep(board - fp, board + fp, rise);
    let hollow = (1.0 - smoothstep(edge - thick - fp, edge - thick + fp, rise)) * (1.0 - on_board);
    let tile_edge = line_coverage(rise - edge + thick * 0.5, thick * 0.5, fp);
    var tone = 0.85;
    tone = mix(tone, 0.38, on_board);
    tone = mix(tone, 0.2, hollow);
    tone = mix(tone, 1.0, tile_edge);
    tone = mix(0.6, tone, detail);
    let streak = smoothstep(-0.1, 0.6, noise(vec2<f32>(f.plane.x * 3.0, 1.7))) * wear * (1.0 - smoothstep(0.05, 0.2, footprint));
    d.tone = vec3<f32>(tone * (1.0 - 0.25 * streak));
    d.tilt = vec2<f32>(0.0, 0.3 * tile_edge) * detail;
    d.occlusion = mix(mix(1.0, 0.3, hollow), 0.55, on_board);
    d.roughness = 0.1 * hollow;
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// ---- wood and plants -----------------------------------------------------------------------------

// Bamboo: culms `unit` across side by side along the grain, each round (the normal turning across
// it), ringed by nodes, polished, streaked lengthwise, each its own green to straw.
fn bamboo(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    var along: f32;
    var across: f32;
    var across_size: f32;
    if (f.along_t) {
        along = f.uv.x;
        across = f.uv.y;
        across_size = f.size.y;
    } else {
        along = f.uv.y;
        across = f.uv.x;
        across_size = f.size.x;
    }
    let n = max(1.0, round(across_size / unit));
    let w = across_size / n;
    let k = min(floor(across / w), n - 1.0);
    let x = (across - k * w) / w * 2.0 - 1.0;
    let id = hash2(vec2<i32>(i32(k), 61));
    let id2 = hash2(vec2<i32>(i32(k), 67));
    // Nodes every few modules along it, each culm its own spacing.
    let spacing = unit * (5.0 + 4.0 * id);
    let a = along + id2 * spacing;
    let node_d = (fract(a / spacing) - 0.5) * spacing;
    let ring = line_coverage(node_d, 0.004 + 0.002 * wear, footprint);
    let swell = 1.0 - smoothstep(0.004, 0.02, abs(node_d));
    let detail = 1.0 - smoothstep(w * 0.08, w * 0.4, footprint);
    let gap = line_coverage((1.0 - abs(x)) * w * 0.5, 0.002, footprint) * detail;
    let streak = noise(vec2<f32>(a * 1.5, (across - k * w) * 160.0 + id * 30.0)) * (1.0 - smoothstep(0.001, 0.005, footprint));
    let round_ = sqrt(max(1.0 - x * x, 0.0));
    var tone = (0.85 + 0.3 * id) * (1.0 + 0.06 * streak) * (1.0 - 0.3 * ring) * mix(1.0, 0.75 + 0.25 * round_, detail) * (1.0 - 0.7 * gap);
    tone = mix(0.92, tone, detail);
    let hue = mix(vec3<f32>(0.92, 1.04, 0.86), vec3<f32>(1.06, 1.0, 0.86), clamp(id2 + wear * 0.5, 0.0, 1.0));
    d.tone = vec3<f32>(tone) * mix(vec3<f32>(1.0), hue, detail);
    let across_lean = x * 0.85 * detail;
    let along_lean = sign(node_d) * swell * 0.3 * detail;
    d.tilt = select(vec2<f32>(across_lean, along_lean), vec2<f32>(along_lean, across_lean), f.along_t);
    d.occlusion = mix(1.0, 0.6, gap) * mix(1.0, 0.8 + 0.2 * round_, detail);
    d.roughness = -0.2 + 0.15 * wear + 0.1 * ring;
    d.glow = 1.0;
    d.bevel = 2.0;
    return d;
}

// Woven reed or rattan: strands `unit` wide over and under in a basket weave, each rounded across,
// in shade where it dips under the next, fine fibres along it.
fn wicker(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane / unit;
    let cell = floor(q);
    let p = q - cell;
    let over_t = ((i32(cell.x) + i32(cell.y)) & 1) == 0;
    // Across the strand on top (0..1), and along it.
    let across = select(p.x, p.y, over_t);
    let along = select(p.y, p.x, over_t);
    let round_ = sqrt(max(1.0 - (across * 2.0 - 1.0) * (across * 2.0 - 1.0), 0.0));
    let dip = 1.0 - smoothstep(0.0, 0.35, min(along, 1.0 - along));
    let detail = 1.0 - smoothstep(unit * 0.05, unit * 0.3, footprint);
    let gap = (1.0 - smoothstep(0.0, 0.08, min(across, 1.0 - across))) * detail;
    let id = hash2(vec2<i32>(cell) + vec2<i32>(select(0, 50, over_t), 3));
    let fibre = noise(vec2<f32>(along * 3.0 + id * 9.0, across * 40.0)) * (1.0 - smoothstep(0.0008, 0.004, footprint));
    var tone = (0.85 + 0.25 * id) * (1.0 + 0.1 * fibre) * mix(1.0, 0.7 + 0.3 * round_, detail) * (1.0 - 0.35 * dip * detail) * (1.0 - 0.7 * gap);
    tone = mix(0.8, tone, detail);
    d.tone = vec3<f32>(tone);
    let lean_across = (across * 2.0 - 1.0) * 0.8 * detail;
    let lean_along = (along - 0.5) * 2.0 * dip * 0.5 * detail;
    d.tilt = select(vec2<f32>(lean_across, lean_along), vec2<f32>(lean_along, lean_across), over_t);
    d.occlusion = (1.0 - 0.4 * dip * detail) * (1.0 - 0.6 * gap);
    d.roughness = 0.05 * fibre - 0.05;
    d.glow = 1.0;
    d.bevel = 1.5;
    return d;
}

// Carved and lacquered wood: panels `unit` across in a frame, carved in low relief (swirling
// clouds and waves), lacquered glossy, the lacquer worn through on what stands proud.
fn carved(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let frame_w = unit * 0.14;
    let cell = vec2<f32>(unit, unit * 1.2);
    let qp = f.uv / cell;
    let pc = floor(qp);
    let p = (qp - pc) * cell;
    let to_rail = min(min(p.x, cell.x - p.x), min(p.y, cell.y - p.y));
    let in_panel = smoothstep(frame_w - footprint, frame_w + footprint, to_rail);
    let bead = line_coverage(to_rail - frame_w, 0.004, footprint);
    // Relief: contours of a swirling field, carved down between them.
    let r = (p - cell * 0.5) / unit;
    let swirl = fbm_d(r * 3.0 + vec2<f32>(hash2(vec2<i32>(pc)) * 9.0, 2.0) + vec2<f32>(atan2(r.y, r.x) * 0.3, 0.0), 4, footprint / unit * 3.0);
    let level = fract(swirl.x * 2.5 + length(r) * 2.0);
    let detail = 1.0 - smoothstep(0.002, 0.01, footprint);
    let cut = (1.0 - smoothstep(0.0, 0.18, abs(level - 0.5))) * in_panel * detail;
    let proud = smoothstep(0.6, 0.9, level) * in_panel + (1.0 - in_panel) * smoothstep(0.0, 0.01, frame_w - to_rail);
    // The lacquer rubbed through to the black undercoat where proud, and on the frame's arrises.
    let rubbed = smoothstep(0.55, 0.85, proud * (0.4 + wear) + 0.3 * noise(f.plane * 25.0)) * wear;
    var tone = vec3<f32>(1.0 - 0.45 * cut) * (1.0 - 0.35 * bead);
    tone = mix(tone, vec3<f32>(0.25), rubbed);
    d.tone = tone;
    d.tilt = -swirl.yz * 0.15 * cut + vec2<f32>(0.0, 0.2 * bead);
    d.occlusion = (1.0 - 0.4 * cut) * (1.0 - 0.3 * bead);
    d.roughness = -0.2 + 0.25 * rubbed + 0.1 * cut;
    d.glow = 1.0;
    d.bevel = 1.2;
    return d;
}

// ---- ground --------------------------------------------------------------------------------------

// A boardwalk: planks `unit` wide with open gaps, nail heads over the joists, worn pale down the
// middle of the walk, silvered with age.
fn boardwalk(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    var g = f;
    g.along_t = f.size.x >= f.size.y;
    var grain = vec2<f32>(0.0);
    let s = boards(g, unit, &grain);
    let gap = 0.006 + 0.006 * wear;
    let w = work(s, gap, 0.006 + 0.01 * wear, footprint, gap * 2.0 / unit);
    // Far away, where boards crowd a pixel, each board's own tone and grain settle to the mean.
    let far = smoothstep(unit * 0.1, unit * 0.4, footprint);
    let id = mix(s.id.x, 0.5, far);
    let streak = fbm(vec2<f32>(grain.x * 0.5, grain.y * 18.0 + s.id.x * 31.0), 3) * (1.0 - far);
    let fine = noise(vec2<f32>(grain.x * 2.0, grain.y * 90.0 + id * 17.0)) * (1.0 - smoothstep(0.002, 0.008, footprint));
    // Nail heads: a pair over each joist, every 0.6 m along.
    let joist = (fract(grain.x / 0.6) - 0.5) * 0.6;
    let nail_y = min(s.p.y, s.size.y - s.p.y) - s.size.y * 0.2;
    let nail = (1.0 - smoothstep(0.004, 0.004 + footprint, length(vec2<f32>(joist, nail_y)))) * step(0.0, grain.x);
    // Worn down the middle of the walk.
    let across = select(f.uv.x / max(f.size.x, 0.01), f.uv.y / max(f.size.y, 0.01), g.along_t);
    let middle = select(1.0, 1.0 - smoothstep(0.15, 0.4, abs(across - 0.5)), f.up > 0.0 && f.size.x < 4000.0);
    let trodden = middle * wear;
    var tone = (0.8 + 0.4 * id) * (1.0 + 0.3 * streak + 0.08 * fine);
    var color = vec3<f32>(tone) * mix(vec3<f32>(1.04, 1.0, 0.94), vec3<f32>(0.94, 1.0, 1.06), mix(s.id.y, 0.5, far));
    color = mix(color, vec3<f32>(luminance(color)) * vec3<f32>(1.2, 1.22, 1.26), clamp(wear * 0.8 + 0.2 * trodden, 0.0, 1.0) * 0.6);
    color = color * (1.0 + 0.15 * trodden);
    color = mix(color, vec3<f32>(0.18, 0.17, 0.17), nail);
    // The gap: dark, open to the shade underneath.
    color = mix(color, vec3<f32>(0.04), w.in_joint);
    d.tone = color;
    d.tilt = (w.tilt + (s.id - 0.5) * 0.03 + vec2<f32>(0.0, fine * 0.02)) * (1.0 - w.in_joint);
    d.occlusion = mix(w.occlusion, 0.1, w.in_joint);
    d.roughness = 0.06 * streak - 0.08 * trodden - 0.2 * nail;
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// Cobbles: rounded stones `unit` across set in sand, each domed and its own tone, polished on its
// crown by feet, gritty sand between them.
fn cobbles(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane / unit;
    let warp = vec2<f32>(noise(q * 2.1), noise(q * 2.1 + vec2<f32>(3.3, 8.1))) * 0.15;
    let c = cells(q + warp);
    let blocks = 1.0 - smoothstep(0.08, 0.35, footprint / unit);
    let r = length(c.offset) / max(0.3 + c.border, 0.1);
    let stone = 1.0 - smoothstep(0.85, 1.0, r + 0.12 * (1.0 - smoothstep(0.0, 0.08, c.border)));
    let sand = 1.0 - stone;
    let crown = 1.0 - smoothstep(0.0, 0.6, r);
    let g = grit(f.plane, footprint) + fleck(f.plane, footprint);
    let hue = mix(vec3<f32>(0.95, 1.0, 1.06), vec3<f32>(1.08, 1.0, 0.9), fract(c.id * 5.3));
    var tone = vec3<f32>((0.75 + 0.45 * c.id) * (1.0 + 0.08 * g) * (0.85 + 0.2 * crown)) * hue;
    let sand_tone = vec3<f32>(0.62 + 0.25 * g) * vec3<f32>(1.05, 1.0, 0.9);
    tone = mix(tone, sand_tone, sand * blocks);
    tone = mix(vec3<f32>(0.85), tone, blocks * 0.8 + 0.2);
    d.tone = tone;
    d.tilt = -c.offset * 1.4 * stone * (1.0 - crown * 0.5) * blocks;
    d.occlusion = mix(1.0, 0.55, sand * blocks) * mix(1.0, 0.9, 1.0 - blocks);
    d.roughness = -0.15 * crown * wear * stone + 0.15 * sand;
    d.glow = 1.0;
    d.bevel = 2.0;
    d.height = clamp(0.3 + 0.6 * stone * (0.5 + 0.5 * crown), 0.0, 1.0);
    return d;
}

// Flagstones: irregular flags `unit` across inside a kerb of long stones, a gutter channel inside
// the kerb along the longer sides; coursed stone on the sides.
fn flagstones(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    if (f.up <= 0.0) {
        let s = ashlar(f, unit);
        let w = work(s, 0.005 + 0.003 * wear, 0.01 + 0.02 * wear, footprint, 0.03);
        d.tone = vec3<f32>((0.88 + 0.24 * s.id.x) * (1.0 + fleck(f.plane, footprint))) * (1.0 - 0.55 * w.in_joint);
        d.tilt = w.tilt + (s.id - 0.5) * 0.04 * w.detail;
        d.occlusion = w.occlusion;
        d.roughness = 0.0;
        d.glow = 1.0;
        d.bevel = 1.0;
        return d;
    }
    let size = f.size;
    let kerb = select(0.0, unit * 0.45, min(size.x, size.y) > unit * 4.0);
    let gutter = select(0.0, unit * 0.3, kerb > 0.0);
    // The walk runs along its longer side; the gutters lie along it, inside the kerb.
    let long_x = size.x >= size.y;
    let across_uv = select(f.uv.x, f.uv.y, long_x);
    let across_size = select(size.x, size.y, long_x);
    let along_uv = select(f.uv.y, f.uv.x, long_x);
    let along_size = select(size.y, size.x, long_x);
    let across_edge = min(across_uv, across_size - across_uv);
    let along_edge = min(along_uv, along_size - along_uv);
    var s: Stone;
    var in_gutter = 0.0;
    var gutter_x = 0.0;
    if (kerb > 0.0 && (across_edge < kerb || along_edge < kerb)) {
        s = flags(f.uv, size, unit * 1.6, true);
    } else if (kerb > 0.0 && across_edge < kerb + gutter) {
        in_gutter = 1.0;
        gutter_x = (across_edge - kerb) / gutter * 2.0 - 1.0;
        s = stone_in(vec2<f32>(0.5, across_edge - kerb), vec2<f32>(1.0, gutter), vec2<i32>(0));
    } else {
        let inset = select(vec2<f32>(kerb + gutter, kerb), vec2<f32>(kerb, kerb + gutter), long_x);
        let inner = max(size - 2.0 * inset, vec2<f32>(unit));
        let q = f.uv - inset;
        // Joints wander a little: the flags are hand-cut, not sawn (more would bend them).
        let wobble = vec2<f32>(noise(q * 1.1 + vec2<f32>(5.0, 1.0)), noise(q * 1.1 + vec2<f32>(2.0, 9.0))) * unit * 0.022;
        s = flags(q + wobble, inner, unit, false);
    }
    let joint = 0.006 + 0.004 * wear;
    let w = work(s, joint, 0.01 + 0.025 * wear, footprint, 0.03);
    let g = grit(f.plane, footprint) + fleck(f.plane, footprint);
    let blotch = fbm(f.plane * 0.3 + vec2<f32>(3.0, 1.0), 3);
    var tone = vec3<f32>((0.86 + 0.28 * s.id.x) * (1.0 + 0.08 * g + 0.08 * blotch)) * mix(vec3<f32>(0.96, 1.0, 1.05), vec3<f32>(1.06, 1.0, 0.92), s.id.y);
    tone = mix(tone, vec3<f32>(0.32) * mix(vec3<f32>(1.0), tone, 0.3), w.in_joint * (1.0 - in_gutter));
    // The gutter: a smooth channel, darker and damp in its bottom; its sides lean in towards it.
    let channel = 1.0 - gutter_x * gutter_x;
    tone = mix(tone, tone * (0.6 + 0.2 * (1.0 - channel)), in_gutter);
    let away = select(-1.0, 1.0, across_uv < across_size * 0.5);
    let lean = away * -gutter_x * 0.5;
    var tilt = mix(w.tilt + (s.id - 0.5) * 0.04 * w.detail, select(vec2<f32>(lean, 0.0), vec2<f32>(0.0, lean), long_x), in_gutter);
    d.tone = tone;
    d.tilt = tilt;
    d.occlusion = mix(w.occlusion, 0.8 + 0.2 * (1.0 - channel), in_gutter);
    d.roughness = -0.2 * in_gutter * channel + 0.05 * blotch;
    d.glow = 1.0;
    d.bevel = 1.0;
    return d;
}

// Packed earth: trodden earth with grit and small stones, shallow wheel ruts along the face's
// longer side a module apart either side of its middle, damp in their bottoms.
fn earth(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let q = f.plane;
    let cloud = fbm(q * 0.4 + vec2<f32>(6.0, 2.0), 4);
    let body = fbm_d(q * 3.0, 4, footprint * 3.0);
    let g = grit(q, footprint) + fleck(q, footprint);
    let c = cells(q * 14.0);
    let stone = (1.0 - smoothstep(0.2, 0.32, length(c.offset))) * step(0.78, c.id) * (1.0 - smoothstep(0.005, 0.02, footprint));
    var rut = 0.0;
    d.tilt = vec2<f32>(0.0);
    if (f.up > 0.0) {
        // Across the way from its middle (a box's top), or in world metres (a mesh's).
        let long_x = f.size.x >= f.size.y;
        let fitted = f.size.x < 4000.0;
        let across = select(select(q.x, q.y, long_x), select(f.uv.x - f.size.x * 0.5, f.uv.y - f.size.y * 0.5, long_x), fitted);
        let along = select(q.y, q.x, long_x);
        let a = across + 0.08 * noise(vec2<f32>(along * 0.2, 3.0));
        let off = abs(a) - unit * 0.5;
        rut = (1.0 - smoothstep(0.0, 0.14, abs(off))) * (0.5 + 0.5 * wear);
        // The groove's sides lean in towards its bottom.
        let side = smoothstep(0.0, 0.03, abs(off)) * (1.0 - smoothstep(0.08, 0.14, abs(off)));
        let lean = -sign(off) * sign(a) * side * 0.35 * (0.5 + 0.5 * wear);
        d.tilt = select(vec2<f32>(lean, 0.0), vec2<f32>(0.0, lean), long_x);
    }
    var tone = (1.0 + 0.12 * cloud + 0.08 * body.x + 0.1 * g) * (1.0 - 0.25 * rut);
    var color = vec3<f32>(tone) * mix(vec3<f32>(1.0), vec3<f32>(1.05, 1.0, 0.9), smoothstep(-0.3, 0.3, cloud));
    color = mix(color, vec3<f32>(0.75 + 0.4 * c.id) * vec3<f32>(1.0, 0.98, 0.95), stone);
    d.tone = color;
    d.tilt = d.tilt - body.yz * 0.06 - c.offset * stone * 0.8;
    d.occlusion = (1.0 - 0.1 * rut) * (1.0 - 0.2 * stone * (1.0 - smoothstep(0.0, 0.3, length(c.offset))));
    d.roughness = -0.15 * rut * wear;
    d.glow = 1.0;
    d.bevel = 3.0;
    d.height = clamp(0.4 + 0.2 * body.x + 0.4 * stone - 0.3 * rut, 0.0, 1.0);
    return d;
}

// Canvas stretched taut: seams `unit` apart along it (a doubled stitch line), sagging a little
// between them, a coarse weave up close, water stains and fading by the sun on top.
fn canvas(f: Face, unit: f32, wear: f32, footprint: f32) -> Dressing {
    var d: Dressing;
    let x = f.plane.x;
    let panel = floor(x / unit);
    let p = x / unit - panel;
    let seam_d = min(p, 1.0 - p) * unit;
    let far = smoothstep(unit * 0.05, unit * 0.2, footprint);
    let seam = mix(line_coverage(seam_d, 0.006, footprint), 0.012 / unit, far);
    let stitch = line_coverage(seam_d - 0.012, 0.0008, footprint) * step(0.5, fract(f.plane.y * 120.0)) * (1.0 - smoothstep(0.001, 0.003, footprint));
    let sag = mix(sin(3.14159 * p), 0.64, far);
    let weave_fade = 1.0 - smoothstep(0.0012, 0.004, footprint);
    let weave = sin(f.plane.x * 1500.0) * sin(f.plane.y * 1500.0) * weave_fade;
    let slub = noise(vec2<f32>(f.plane.x * 400.0, f.plane.y * 20.0)) * weave_fade;
    // Water stains: tide lines of dried rings.
    let stain_f = fbm(f.plane * 0.8 + vec2<f32>(3.0, 3.0), 4);
    let tide = line_coverage(fract(stain_f * 3.0) - 0.5, 0.03, max(footprint * 3.0, 0.01)) * smoothstep(0.0, 0.3, stain_f) * wear;
    let id = mix(hash2(vec2<i32>(i32(panel), 5)), 0.5, far);
    var tone = (0.95 + 0.1 * id) * (1.0 + 0.05 * weave + 0.04 * slub) * (1.0 - 0.08 * sag) * (1.0 - 0.15 * seam) * (1.0 - 0.3 * stitch) * (1.0 - 0.15 * tide);
    var color = vec3<f32>(tone);
    let fade = select(exp(-f.uv.y / 1.0), 1.0, f.up > 0.0);
    color = mix(color, color * vec3<f32>(1.2, 1.18, 1.12) + vec3<f32>(0.02), fade * wear * 0.5);
    d.tone = color;
    d.tilt = (vec2<f32>(cos(3.14159 * p) * 0.12, 0.0) + vec2<f32>(0.0, 0.3 * seam)) * (1.0 - far);
    d.occlusion = 1.0 - 0.1 * sag - 0.15 * seam;
    d.roughness = 0.05 * weave;
    d.glow = 1.0;
    d.bevel = 2.0;
    return d;
}

// The dressings after cloth (`dress` hands them here).
fn dress_more(pattern: u32, f: Face, unit: f32, wear: f32, footprint: f32, world: vec3<f32>) -> Dressing {
    switch (pattern) {
        case 13u: { return adobe(f, wear, footprint); }
        case 14u: { return rammed(f, unit, wear, footprint); }
        case 15u: { return mudbrick(f, unit, wear, footprint); }
        case 16u: { return sandstone(f, unit, wear, footprint, world); }
        case 17u: { return coral(f, unit, wear, footprint); }
        case 18u: { return granite(f, unit, wear, footprint); }
        case 19u: { return rubble(f, unit, wear, footprint); }
        case 20u: { return fresco(f, unit, wear, footprint); }
        case 21u: { return slate(f, unit, wear, footprint); }
        case 22u: { return shingles(f, unit, wear, footprint); }
        case 23u: {
            if (f.up == 0.0 && !f.boxed) {
                return kawara_ends(f, unit, wear, footprint);
            }
            return kawara(f, unit, wear, footprint);
        }
        case 24u: { return bamboo(f, unit, wear, footprint); }
        case 25u: { return wicker(f, unit, wear, footprint); }
        case 26u: { return carved(f, unit, wear, footprint); }
        case 27u: { return boardwalk(f, unit, wear, footprint); }
        case 28u: { return cobbles(f, unit, wear, footprint); }
        case 29u: { return flagstones(f, unit, wear, footprint); }
        case 30u: { return earth(f, unit, wear, footprint); }
        default: { return canvas(f, unit, wear, footprint); }
    }
}

fn dress(pattern: u32, f: Face, unit: f32, wear: f32, footprint: f32, world: vec3<f32>) -> Dressing {
    var d: Dressing;
    d.tone = vec3<f32>(1.0);
    d.tilt = vec2<f32>(0.0);
    d.occlusion = 1.0;
    d.roughness = 0.0;
    d.glow = 1.0;
    d.bevel = 1.0;
    if (pattern >= PATTERN_ADOBE) {
        return dress_more(pattern, f, unit, wear, footprint, world);
    }
    if (pattern == PATTERN_PLASTER) {
        return plaster(f, wear, footprint);
    }
    if (pattern == PATTERN_TILES) {
        if (f.up == 0.0 && !f.boxed) {
            return tile_ends(f, unit, wear, footprint);
        }
        return tiles(f, unit, wear, footprint);
    }
    if (pattern == PATTERN_THATCH) {
        return thatch(f, unit, wear, footprint);
    }
    if (pattern == PATTERN_MATTING) {
        return matting(f, unit, footprint);
    }
    if (pattern == PATTERN_LEAVES) {
        return leaves(f, unit, footprint);
    }
    if (pattern == PATTERN_CLOTH) {
        return cloth(f, unit, wear, footprint);
    }
    if (pattern == PATTERN_LATTICE) {
        // A paper screen: a frame round the face, slender bars across it fitted to whole
        // cells (taller than wide), raised a little, the paper between them faintly fibrous
        // and shadowed beside them. Thin faces (a screen's edges) are all frame.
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
        // Beside a bar the paper is in its shade; the bar's sides lean away from its middle.
        let near = min(abs(off.x), abs(off.y));
        let shade = 1.0 - 0.12 * (1.0 - smoothstep(w, w * 3.5, near)) * (1.0 - rim);
        let fibre = fbm(f.plane * 14.0, 2) * (1.0 - smoothstep(0.002, 0.01, footprint));
        let paper = vec3<f32>((1.0 + 0.05 * fibre) * shade);
        let timber = vec3<f32>(0.42, 0.37, 0.31);
        d.tone = mix(paper, timber, wood);
        let lean_x = select(-1.0, 1.0, off.x > 0.0) * line_coverage(abs(off.x), w, footprint);
        let lean_y = select(-1.0, 1.0, off.y > 0.0) * line_coverage(abs(off.y), w, footprint);
        d.tilt = vec2<f32>(lean_x, lean_y) * 0.25 * (1.0 - rim);
        d.occlusion = mix(1.0, 0.85, wood * (1.0 - rim));
        d.roughness = 0.12 * (1.0 - wood) - 0.1 * wood;
        d.glow = 1.0 - wood;
        return d;
    }
    if (pattern == PATTERN_ROCK) {
        return rock(f, unit, wear, footprint, world);
    }

    // Constructions of pieces: boards, flags, ashlar.
    var tone = vec3<f32>(1.0);
    var tilt = vec2<f32>(0.0);
    var occlusion = 1.0;
    var roughness = 0.0;
    var s: Stone;
    var grain = vec2<f32>(0.0);
    var wood = false;
    var joint = 0.0055 + 0.004 * wear;
    if (pattern == PATTERN_PLANKS) {
        s = boards(f, unit, &grain);
        wood = true;
        joint = 0.0035 + 0.002 * wear;
    } else if (f.up == 0.0) {
        s = coursed(f.uv, f.size, unit);
    } else {
        s = flags(f.uv, f.size, unit, pattern == PATTERN_PAVING && f.up > 0.0);
    }
    let in_joint = line_coverage(s.edge, joint, footprint);
    // Each piece's edge rounds down into the joint; fades out where it would be sub-pixel.
    let round_r = mix(0.006, 0.028, wear) * select(1.0, 0.5, wood);
    let detail = 1.0 - smoothstep(round_r * 0.4, round_r * 2.0, footprint);
    let k = clamp(1.0 - (s.edge - joint) / round_r, 0.0, 1.0) * (1.0 - in_joint);
    tilt = s.toward * (k * k * 0.75 * detail);
    // Each piece sits a little askew; its face has a fine grain.
    tilt = tilt + (s.id - 0.5) * select(0.05, 0.02, wood);
    let g = fbm_d(f.plane * 3.0, 4, footprint * 3.0);
    tone = tone * (1.0 + 0.06 * g.x);
    if (wood) {
        // Boards: their own tone, grain streaks along the board, end grain darker.
        // Far away, where boards crowd a pixel, their mean.
        let far = smoothstep(unit * 0.1, unit * 0.4, footprint);
        let id = mix(s.id.x, 0.5, far);
        tone = tone * (0.78 + 0.44 * id) * mix(vec3<f32>(1.04, 1.0, 0.94), vec3<f32>(0.94, 1.0, 1.06), mix(s.id.y, 0.5, far));
        if (grain.x >= 0.0) {
            let streak = fbm(vec2<f32>(grain.x * 0.5, grain.y * 18.0 + id * 31.0), 3);
            let fine = noise(vec2<f32>(grain.x * 2.0, grain.y * 90.0 + id * 17.0)) * (1.0 - smoothstep(0.002, 0.008, footprint));
            // Knots, now and then: a dark eye the grain swirls round.
            let knot_cell = floor(vec2<f32>(grain.x / (unit * 3.0), grain.y / unit + id * 7.0));
            let knot_at = (knot_cell + vec2<f32>(0.5)) * vec2<f32>(unit * 3.0, unit);
            let kd = length((vec2<f32>(grain.x, grain.y + id * 7.0 * unit) - knot_at) / vec2<f32>(2.2, 1.0));
            let has_knot = step(0.82, hash2(vec2<i32>(knot_cell) + vec2<i32>(i32(id * 97.0), 3)));
            let knot = has_knot * (1.0 - smoothstep(unit * 0.05, unit * 0.12, kd));
            let swirl = has_knot * (1.0 - smoothstep(unit * 0.1, unit * 0.4, kd));
            tone = tone * (1.0 + 0.34 * streak * (1.0 - 0.5 * swirl) + 0.08 * fine) * (1.0 - 0.45 * knot);
            tilt = tilt + vec2<f32>(0.0, fine * 0.02);
            roughness = roughness + 0.06 * streak;
        } else {
            tone = tone * 0.78;
            roughness = roughness + 0.1;
        }
        // Weathered timber outside: silvered and drier where the rain stains it.
        tone = tone * stains(f, wear * 0.6);
    } else {
        // Stone: each its own tone and hue (from cool grey to buff), clouded within, flecked
        // with crystals up close, weathered in broad patches and dirtier towards its joints.
        let variation = (s.id.x - 0.5) * 0.24;
        let hue = mix(vec3<f32>(0.96, 1.0, 1.05), vec3<f32>(1.06, 1.0, 0.92), s.id.y);
        let mottle = fbm(f.plane * 1.3 + s.id * 13.0, 3);
        let blotch = fbm(f.plane * 0.22 + vec2<f32>(3.7, 1.9), 3);
        let dirt = 1.0 - smoothstep(0.0, 0.09, s.edge - joint);
        tone = tone * (1.0 + variation + 0.14 * mottle + fleck(f.plane, footprint)) * hue;
        tone = tone * (1.0 - 0.16 * smoothstep(-0.1, 0.4, blotch) * (0.5 + wear)) * (1.0 - 0.12 * dirt * wear);
        // Moss in the joints and on the stones near them, on tops and low on the sides.
        let mossy = smoothstep(0.15, 0.6, fbm(f.plane * 0.5 + vec2<f32>(8.1, 2.6), 3) + 0.3 * dirt) * wear
            * select(0.5, 1.0, f.up > 0.0);
        tone = mix(tone, tone * vec3<f32>(0.6, 0.72, 0.45), mossy * 0.55);
        tilt = tilt - g.yz * 0.06;
        roughness = roughness + (s.id.y - 0.5) * 0.1 + 0.05 * blotch;
    }
    // Joints: recessed (mortar, or a dark gap between boards), occluded around their lips.
    let joint_tone = select(0.36, 0.2, wood);
    tone = mix(tone, vec3<f32>(joint_tone) * mix(vec3<f32>(1.0), tone, 0.3), in_joint);
    let lip = smoothstep(0.0, round_r * 1.6 + joint, s.edge - joint);
    let lip_ao = mix(mix(0.62, 1.0, lip), 0.94, 1.0 - detail);
    occlusion = occlusion * mix(lip_ao, select(0.55, 0.35, wood), in_joint);
    tilt = tilt * (1.0 - in_joint);
    roughness = roughness + 0.08 * in_joint;
    // Grime: sides stain under their top edges and darken towards the ground; undersides darker.
    if (f.up == 0.0) {
        let streak = noise(vec2<f32>(f.plane.x * 3.0, f.uv.y * 0.35)) * 0.5 + 0.5;
        let below = smoothstep(0.0, 0.5, f.uv.y) * (0.6 + 0.4 * smoothstep(0.3, 1.0, f.uv.y / max(f.size.y, 0.01)));
        tone = tone * (1.0 - wear * 0.22 * streak * below);
    } else if (f.up < 0.0) {
        tone = tone * 0.8;
    }
    d.tone = tone;
    d.tilt = tilt;
    d.occlusion = occlusion;
    d.roughness = roughness;
    return d;
}
