//! Headless checks of what makes a blow land: the hit flash on a model, blows landing and being
//! struck from one side in the composite, and the camera's roll; and a model dissolving in.

use super::*;

const SIZE: u32 = 128;

fn renderer() -> Option<Renderer> {
    match pollster::block_on(Renderer::headless(SIZE, SIZE, crate::Settings::default())) {
        Ok(mut renderer) => {
            let mut settings = renderer.settings();
            settings.shadow_resolution = 64;
            settings.image_samples = 1;
            pollster::block_on(renderer.set_settings(settings));
            renderer.capture_errors();
            Some(renderer)
        }
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

fn frame<'a>(boxes: &'a [Instance], models: &'a [ModelInstance]) -> Frame<'a> {
    Frame {
        vfx: crate::Vfx::NONE,
        camera: Camera {
            eye: [0.0, 1.0, 3.0],
            target: [0.0, 1.0, 0.0],
            fov_y: 0.8,
            near: 0.1,
            far: 50.0,
            up: Camera::UP,
        },
        models,
        boxes,
        box_sets: &[],
        spheres: &[],
        meshes: &[],
        blades: Blades::NONE,
        particles: &[],
        effects: Effects::NONE,
        guides: Guides::NONE,
        lighting: Lighting::studio(),
        outlines: false,
        ui: None,
        time: 0.0,
        wind: [0.0; 2],
        speed: Speed::NONE,
        engulf: Engulf::NONE,
        slow: Slow::NONE,
        impacts: [ImpactPulse::NONE; 2],
        edge: EdgePulse::NONE,
        weather: Weather::NONE,
        lens: crate::Lens { exposure: crate::Exposure::OFF, focus: None },
        clearing: crate::Clearing::NONE,
        tags: crate::Tags::NONE,
        handover: Handover::NONE,
    }
}

/// A grey wall filling the view, a metre behind the camera's target.
fn wall() -> [Instance; 1] {
    [Instance::new([0.0, 1.0, -1.0], [6.0, 6.0, 0.05], [0.35, 0.35, 0.35]).with_pattern(Pattern::Plain, 1.0)]
}

/// The mean RGB (0..255) of the pixels within `r` of `(x, y)`.
fn mean(image: &[u8], x: i32, y: i32, r: i32) -> [f32; 3] {
    let mut sum = [0.0; 3];
    let mut n = 0.0;
    for dy in -r..=r {
        for dx in -r..=r {
            let (px, py) = ((x + dx).clamp(0, SIZE as i32 - 1), (y + dy).clamp(0, SIZE as i32 - 1));
            let i = ((py as u32 * SIZE + px as u32) * 4) as usize;
            for c in 0..3 {
                sum[c] += image[i + c] as f32;
            }
            n += 1.0;
        }
    }
    sum.map(|s| s / n)
}

fn change(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// A `const NAME: f32 = value;` of a shader.
fn shader_const(source: &str, name: &str) -> f32 {
    let line = source.lines().find(|l| l.starts_with(&format!("const {name}: f32 = "))).expect(name);
    line.rsplit("= ").next().unwrap().trim_end_matches(';').parse().expect(name)
}

#[test]
fn a_hit_flash_never_pushes_all_the_way_to_flat_colour() {
    let source = include_str!("shaders/model.wgsl");
    for name in ["FLASH_FILL_PUSH", "FLASH_MOST_PUSH"] {
        let push = shader_const(source, name);
        assert!((0.0..1.0).contains(&push), "{name} = {push}");
    }
}

#[test]
fn the_axes_are_the_drawn_view_s_and_survive_an_unusable_up() {
    let camera =
        |target: [f32; 3], up: [f32; 3]| Camera { eye: [0.0, 5.0, 0.0], target, fov_y: 1.0, near: 0.1, far: 50.0, up };
    let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);
    for c in [
        camera([0.0, 4.0, -3.0], Camera::UP),
        camera([1.0, 4.0, -3.0], [0.3, 1.0, 0.1]),
        // Straight down, along `up`: the renderer's own reference.
        camera([0.0, 0.0, 0.0], Camera::UP),
    ] {
        let axes = c.axes();
        let view = Mat4::look_at(c.eye, c.target, axes.up);
        // The view's rows are the axes: right, up, and backwards.
        assert!(close([view.0[0][0], view.0[1][0], view.0[2][0]], axes.right), "{axes:?}");
        assert!(close([view.0[0][1], view.0[1][1], view.0[2][1]], axes.up), "{axes:?}");
        assert!(close([-view.0[0][2], -view.0[1][2], -view.0[2][2]], axes.forward), "{axes:?}");
    }
    // An up of no usable length falls back as a zero one does: never NaN.
    let level = camera([0.0, 4.0, -3.0], Camera::UP).axes();
    for up in [[0.0, f32::INFINITY, 0.0], [f32::NAN, 1.0, 0.0], [0.0, 0.0, 0.0], [1e30, 1e30, 0.0]] {
        let axes = camera([0.0, 4.0, -3.0], up).axes();
        assert!(axes.right.iter().chain(&axes.up).all(|v| v.is_finite()), "{up:?}: {axes:?}");
        if up[0] != 1e30 {
            assert_eq!(axes, level, "{up:?}");
        }
    }
}

#[test]
fn a_hit_flash_pushes_the_rim_furthest_and_keeps_a_darker_core() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let recipe = r##"{ "name": "ball", "resolution": 0.02,
        "bones": [ { "name": "hips", "at": [0, 1, 0] } ],
        "materials": { "skin": { "color": "#9a9a9a", "roughness": 0.7 } },
        "parts": [ { "name": "ball", "bone": "hips", "material": "skin",
                     "shape": { "sphere": { "c": [0, 0, 0], "r": 0.5 } } } ] }"##;
    let read = |p: &str| (p == "ball.json").then(|| recipe.to_string());
    let baked = integra_model::bake(&integra_model::load("ball.json", &read).expect("recipe")).expect("bakes");
    let model = renderer.upload_model(&baked);
    let draw = |renderer: &mut Renderer, flash: [f32; 4]| {
        let instance = ModelInstance {
            model,
            transform: IDENTITY,
            bones: Shared::EMPTY,
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash,
            dissolve: ModelInstance::SOLID,
        };
        renderer.render_image(&frame(&[], &[instance])).expect("draws")
    };
    let off = draw(renderer, ModelInstance::NO_FLASH);
    let red = draw(renderer, [1.0, 0.1, 0.05, 1.0]);
    let white = draw(renderer, [1.0, 1.0, 1.0, 1.0]);
    let none = draw(renderer, [1.0, 0.1, 0.05, 0.0]);
    assert_eq!(off, none, "no amount, no flash");
    // A point just inside the ball's silhouette, on the middle row (the ball's radius at this
    // camera and `SIZE`).
    let (c, edge) = (SIZE as i32 / 2, SIZE as i32 / 2 + 23);
    let (core_off, rim_off) = (mean(&off, c, c, 2), mean(&off, edge, c, 0));
    let (core_red, rim_red) = (mean(&red, c, c, 2), mean(&red, edge, c, 0));
    let redder = |on: [f32; 3], off: [f32; 3]| (on[0] - off[0]) - (on[1] - off[1]);
    assert!(redder(core_red, core_off) > 10.0, "the core takes the flash too: {core_off:?} → {core_red:?}");
    assert!(
        redder(rim_red, rim_off) > redder(core_red, core_off),
        "the rim more than the core: rim {rim_off:?} → {rim_red:?}, core {core_off:?} → {core_red:?}"
    );
    let (core_white, rim_white) = (mean(&white, c, c, 2), mean(&white, edge, c, 0));
    assert!(luma(core_white) > luma(core_off) + 10.0, "a white flash brightens: {core_off:?} → {core_white:?}");
    assert!(luma(core_white) < luma(rim_white), "a darker core: {core_white:?} against {rim_white:?}");
    assert!(core_white.iter().all(|v| *v < 250.0), "never flat white: {core_white:?}");
    assert!(change(mean(&red, 4, 4, 2), mean(&off, 4, 4, 2)) <= 1.0, "only the model flashes");
    assert!(renderer.take_errors().is_empty());
}

/// A dissolved model leaves out that share of its pixels in every pass, evenly over it: all of
/// it gone draws the picture as if it were not there (its shadow and depth too), half of it
/// leaves about half its pixels showing what is behind it.
#[test]
fn a_dissolved_model_leaves_out_its_share_of_pixels_in_every_pass() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let recipe = r##"{ "name": "ball", "resolution": 0.02,
        "bones": [ { "name": "hips", "at": [0, 1, 0] } ],
        "materials": { "skin": { "color": "#c03020", "roughness": 0.7 } },
        "parts": [ { "name": "ball", "bone": "hips", "material": "skin",
                     "shape": { "sphere": { "c": [0, 0, 0], "r": 0.5 } } } ] }"##;
    let read = |p: &str| (p == "ball.json").then(|| recipe.to_string());
    let baked = integra_model::bake(&integra_model::load("ball.json", &read).expect("recipe")).expect("bakes");
    let model = renderer.upload_model(&baked);
    let boxes = wall();
    let draw = |renderer: &mut Renderer, dissolve: f32| {
        let instance = ModelInstance {
            model,
            transform: IDENTITY,
            bones: Shared::EMPTY,
            tints: Tints::NONE,
            cloth: Shared::EMPTY,
            flash: ModelInstance::NO_FLASH,
            dissolve,
        };
        renderer.render_image(&frame(&boxes, &[instance])).expect("draws")
    };
    let empty = renderer.render_image(&frame(&boxes, &[])).expect("draws");
    let solid = draw(renderer, ModelInstance::SOLID);
    assert_ne!(solid, empty, "the ball is seen");
    assert_eq!(draw(renderer, 1.0), empty, "all of it dissolved: as if it were not there");
    assert_eq!(draw(renderer, f32::NAN), solid, "not a share: solid");
    let half = draw(renderer, 0.5);
    // Inside the ball's silhouette (its radius at this camera and `SIZE`): each pixel is nearer
    // the solid ball or the wall behind it.
    let (c, r) = (SIZE as i32 / 2, 12);
    let (mut shown, mut all) = (0, 0);
    for y in c - r..=c + r {
        for x in c - r..=c + r {
            let (h, s, e) = (mean(&half, x, y, 0), mean(&solid, x, y, 0), mean(&empty, x, y, 0));
            shown += usize::from(change(h, s) < change(h, e));
            all += 1;
        }
    }
    let share = shown as f32 / all as f32;
    assert!((0.3..0.7).contains(&share), "about half of it shows: {share}");
    assert!(renderer.take_errors().is_empty());
}

/// An instance that gives way dissolves, most of the way, round the line from the eye to the
/// frame's clearing, and stands whole away from that line; one that does not give way, and any
/// with no clearing, is drawn whole.
#[test]
fn what_gives_way_clears_the_line_to_the_subject_and_stands_beside_it() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    // A red sheet across the whole view, halfway between the eye and its target.
    let red = [0.8, 0.1, 0.05];
    let corners = [[-2.0, -1.0, 1.5], [2.0, -1.0, 1.5], [2.0, 3.0, 1.5], [-2.0, 3.0, 1.5]];
    let vertices = corners.map(|p| MeshVertex::new(p, [0.0, 0.0, 1.0], red));
    let mesh = renderer.upload_mesh(&vertices, &[0, 1, 2, 0, 2, 3], Shading::Plain);
    let boxes = wall();
    let whole = MeshInstance { transform: IDENTITY, color: [1.0, 1.0, 1.0, 0.0] };
    let clearing = Clearing { toward: [0.0, 1.0, 0.0], radius: 0.6 };
    let draw = |renderer: &mut Renderer, instance: MeshInstance, clearing: Clearing| {
        let instances = [instance];
        let meshes = [MeshBatch::Transient { mesh, instances: &instances }];
        renderer.render_image(&Frame { meshes: &meshes, clearing, ..frame(&boxes, &[]) }).expect("draws")
    };
    let empty = renderer.render_image(&frame(&boxes, &[])).expect("draws");
    let solid = draw(renderer, whole, Clearing::NONE);
    assert_ne!(solid, empty, "the sheet is seen");
    assert_eq!(draw(renderer, whole, clearing), solid, "what does not give way is drawn whole");
    assert_eq!(draw(renderer, whole.giving_way(), Clearing::NONE), solid, "no clearing: whole");
    let cleared = draw(renderer, whole.giving_way(), clearing);
    // Round the middle of the picture (the line, seen end on): each pixel is nearer the sheet or
    // the wall behind it.
    let (c, r) = (SIZE as i32 / 2, 10);
    let (mut shown, mut all) = (0, 0);
    for y in c - r..=c + r {
        for x in c - r..=c + r {
            let (h, s, e) = (mean(&cleared, x, y, 0), mean(&solid, x, y, 0), mean(&empty, x, y, 0));
            shown += usize::from(change(h, s) < change(h, e));
            all += 1;
        }
    }
    let share = shown as f32 / all as f32;
    assert!((0.05..0.3).contains(&share), "a faint screen of it stays on the line: {share}");
    // In a corner, further from the line than the clearing reaches, it is as it was.
    assert!(change(mean(&cleared, 4, 4, 2), mean(&solid, 4, 4, 2)) <= 1.0, "it stands whole beside the line");
    assert!(renderer.take_errors().is_empty());
}

#[test]
fn a_blow_lights_up_where_it_lands_and_nowhere_else() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let boxes = wall();
    let plain = renderer.render_image(&frame(&boxes, &[])).expect("draws");
    let at = [0.3, 0.4];
    let pulse = ImpactPulse { at, radius: 0.25, amount: 1.0, tint: [1.0, 0.6, 0.2], ring: 0.0, chroma: 0.0 };
    let struck =
        renderer.render_image(&Frame { impacts: [pulse, ImpactPulse::NONE], ..frame(&boxes, &[]) }).expect("draws");
    let px = |uv: [f32; 2]| ((uv[0] * SIZE as f32) as i32, (uv[1] * SIZE as f32) as i32);
    let (x, y) = px(at);
    let (before, after) = (mean(&plain, x, y, 1), mean(&struck, x, y, 1));
    assert!(luma(after) > luma(before) + 20.0, "it lights up where it lands: {before:?} → {after:?}");
    assert!(after[0] - before[0] > after[2] - before[2], "in its tint: {before:?} → {after:?}");
    let (fx, fy) = px([0.85, 0.85]);
    assert!(change(mean(&plain, fx, fy, 2), mean(&struck, fx, fy, 2)) <= 2.0, "far away, nothing");

    // Its ring: a bright edge out at its front, and the picture bent there.
    let ring = ImpactPulse { ring: 0.5, chroma: 1.0, ..pulse };
    let rippled =
        renderer.render_image(&Frame { impacts: [ImpactPulse::NONE, ring], ..frame(&boxes, &[]) }).expect("draws");
    let front = (x + (0.5 * 0.25 * SIZE as f32) as i32, y);
    assert!(
        luma(mean(&rippled, front.0, front.1, 0)) > luma(mean(&struck, front.0, front.1, 0)) + 3.0,
        "the ring's edge shows"
    );
    assert!(change(mean(&plain, fx, fy, 2), mean(&rippled, fx, fy, 2)) <= 2.0, "far away, nothing");
    assert!(renderer.take_errors().is_empty());
}

#[test]
fn a_blow_from_the_left_darkens_the_left_rim_only() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let boxes = wall();
    let plain = renderer.render_image(&frame(&boxes, &[])).expect("draws");
    let edge = EdgePulse { direction: [-1.0, 0.0], amount: 1.0, tint: [0.4, 0.0, 0.0] };
    let struck = renderer.render_image(&Frame { edge, ..frame(&boxes, &[]) }).expect("draws");
    let (mid, far) = (SIZE as i32 / 2, SIZE as i32 - 3);
    let (before, after) = (mean(&plain, 2, mid, 1), mean(&struck, 2, mid, 1));
    assert!(luma(after) < luma(before) - 10.0, "the left rim darkens: {before:?} → {after:?}");
    assert!(after[0] - before[0] > after[1] - before[1], "towards its tint: {before:?} → {after:?}");
    for (x, y, what) in
        [(far, mid, "the right rim"), (mid, 2, "the top"), (mid, far, "the bottom"), (mid, mid, "the middle")]
    {
        assert!(change(mean(&plain, x, y, 1), mean(&struck, x, y, 1)) <= 2.0, "{what} stays as it was");
    }
    assert!(renderer.take_errors().is_empty());
}

#[test]
fn rolling_the_camera_turns_the_picture() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let boxes = wall();
    let marker = [boxes[0], Instance::new([0.6, 1.0, 0.0], [0.12, 0.12, 0.12], [1.0, 0.2, 0.1]).with_emissive(2.0)];
    // Where the marker shows: the centre of its red pixels (not its shadow on the wall).
    let centre = |renderer: &mut Renderer, up: [f32; 3]| {
        let f = frame(&marker, &[]);
        let image = renderer.render_image(&Frame { camera: Camera { up, ..f.camera }, ..f }).expect("draws");
        let (mut sum, mut n) = ([0.0f32; 2], 0.0);
        for y in 0..SIZE as i32 {
            for x in 0..SIZE as i32 {
                let [r, g, _] = mean(&image, x, y, 0);
                if r - g > 60.0 {
                    sum = [sum[0] + x as f32, sum[1] + y as f32];
                    n += 1.0;
                }
            }
        }
        assert!(n > 10.0, "the marker shows");
        [sum[0] / n / SIZE as f32 - 0.5, sum[1] / n / SIZE as f32 - 0.5]
    };
    let level = centre(renderer, Camera::UP);
    assert!(level[0] > 0.15 && level[1].abs() < 0.03, "level: right of the middle, {level:?}");
    let scaled = centre(renderer, [0.0, 3.0, 0.0]);
    assert!((scaled[0] - level[0]).abs() < 1e-3 && (scaled[1] - level[1]).abs() < 1e-3, "up's length does not matter");
    // Up along +X: world +X is up the picture.
    let rolled = centre(renderer, [1.0, 0.0, 0.0]);
    assert!(rolled[1] < -0.15 && rolled[0].abs() < 0.03, "rolled a quarter turn: above the middle, {rolled:?}");
    // Looking along up falls back to a level picture rather than none.
    let f = frame(&boxes, &[]);
    renderer.render_image(&Frame { camera: Camera { up: [0.0, 0.0, -1.0], ..f.camera }, ..f }).expect("draws");
    assert!(renderer.take_errors().is_empty());
}

/// A stark guide ([`Tint::stark`]) reads on ground of any lightness: where its fire has passed there is
/// a line much brighter than its charred edges, on pale sand (where a plain guide of a warm hue all but
/// vanishes) and on dark ground alike, and where it is still to come it smoulders, off the ground
/// either way; in a studio, at noon and by moonlight. `INTEGRA_FEEDBACK_IMAGES` names a directory to
/// write the pictures into, stark beside plain on each ground at each hour.
#[test]
fn a_stark_guide_reads_light_on_dark_on_pale_ground_and_on_dark() {
    const WIDE: u32 = 384;
    // As near as the game's camera shows a zone round its player's feet, at this picture's size.
    const EYE: [f32; 3] = [0.0, 3.4, 3.4];
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(WIDE, WIDE, crate::Settings::default())) else {
        eprintln!("skipped: no adapter");
        return;
    };
    let mut settings = renderer.settings();
    settings.shadow_resolution = 64;
    settings.image_samples = 1;
    pollster::block_on(renderer.set_settings(settings));
    renderer.capture_errors();
    let flat = |_: f32, _: f32| Some(0.0);
    let hot = [0.48, 0.005, 0.042];
    let at = |sun: f32| {
        let bearing = |elevation: f32| crate::Bearing { elevation, azimuth: 130.0 };
        Lighting::outdoors(&crate::Outdoors::fair(crate::Daytime {
            sun: bearing(sun),
            moon: bearing(45.0),
            moon_light: 0.6,
        }))
    };
    let hours = [("studio", Lighting::studio()), ("noon", at(60.0)), ("night", at(-40.0))];
    let grounds = [("sand", [0.87, 0.69, 0.37]), ("terracotta", [0.39, 0.07, 0.02]), ("moss", [0.08, 0.14, 0.02])];
    let mut pictures = Vec::new();
    let mut problems = Vec::new();
    for ((hour, lighting), (ground, colour)) in hours.iter().flat_map(|hour| grounds.map(|ground| (hour, ground))) {
        let boxes = [Instance::new([0.0, -0.5, 0.0], [30.0, 0.5, 30.0], colour).with_pattern(Pattern::Plain, 1.0)];
        for stark in [true, false] {
            let tint = Tint::new(hot, 1.5, 1.0);
            let tint = if stark { tint.stark() } else { tint };
            let mut mesh = GuideMesh::new(EYE);
            mesh.disc([-1.6, 0.0, 0.0], 1.4, &flat, Ring::new(0.17, 0.0).progress(0.6), &tint);
            mesh.sector([0.4, 0.0, 1.2], [0.6, 0.0, -1.0], 2.6, 35.0, &flat, Edge::new(0.18).progress(0.5), &tint);
            // A thin dashed ring with no fill, as a faint warning is drawn: it keeps its hue.
            mesh.disc([1.5, 0.0, -1.2], 0.8, &flat, Ring::new(0.03, 0.0).dashed(12.0), &tint.faded(0.6));
            let camera = Camera { eye: EYE, target: [0.0, 0.0, 0.0], fov_y: 0.8, near: 0.1, far: 80.0, up: Camera::UP };
            let image = renderer
                .render_image(&Frame { camera, guides: mesh.guides(), lighting: *lighting, ..frame(&boxes, &[]) })
                .expect("draws");
            if stark {
                // Across the disc's rim, from the ground outside it to well inside it: the ground first,
                // then its rim. On its near side its fire has passed; its far side is still to come.
                let pixel = |point: [f32; 3]| {
                    let (uv, _) = camera.project(point, 1.0).expect("in view");
                    [uv[0] * WIDE as f32, uv[1] * WIDE as f32]
                };
                for (part, side, line) in [("burning", 1.0, 110.0), ("smouldering", -1.0, 45.0)] {
                    let (from, to) = (pixel([-1.6, 0.0, 1.9 * side]), pixel([-1.6, 0.0, 0.8 * side]));
                    let lumas: Vec<f32> = (0..=200)
                        .map(|k| {
                            let t = k as f32 / 200.0;
                            let (x, y) = (from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t);
                            let i = ((y as u32).min(WIDE - 1) * WIDE + (x as u32).min(WIDE - 1)) as usize * 4;
                            luma([image[i] as f32, image[i + 1] as f32, image[i + 2] as f32])
                        })
                        .collect();
                    let (darkest, brightest) =
                        lumas.iter().fold((f32::MAX, f32::MIN), |(lo, hi), l| (lo.min(*l), hi.max(*l)));
                    if brightest - darkest < line {
                        problems.push(format!(
                        "on {ground} ({hour}), {part}, its line does not stand off its edges: {darkest} to {brightest}"
                    ));
                    }
                    if brightest < lumas[0] + 25.0 && darkest > lumas[0] * 0.5 {
                        problems.push(format!(
                            "on {ground} ({hour}, {}), {part}, it does not stand off the ground: {darkest} to {brightest}",
                            lumas[0]
                        ));
                    }
                }
            }
            pictures.push((format!("guide-{hour}-{ground}-{}", if stark { "stark" } else { "plain" }), image));
        }
    }
    let named: Vec<(&str, &[u8])> = pictures.iter().map(|(name, image)| (name.as_str(), image.as_slice())).collect();
    crate::regression::write_images("INTEGRA_FEEDBACK_IMAGES", &named, WIDE, WIDE);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(renderer.take_errors().is_empty());
}

/// What lies on the ground lies under what stands on it: a ring running through a low stone the ground
/// itself is told to rise over (as a game's floor says of a plinth) is drawn on the ground either side
/// of it, and neither climbs it nor shows over its face.
#[test]
fn a_ring_on_the_ground_passes_behind_what_stands_on_it() {
    const WIDE: u32 = 256;
    const EYE: [f32; 3] = [0.0, 2.6, 4.2];
    const STONE: [f32; 3] = [0.3, 0.1, 0.3];
    let Ok(mut renderer) = pollster::block_on(Renderer::headless(WIDE, WIDE, crate::Settings::default())) else {
        eprintln!("skipped: no adapter");
        return;
    };
    renderer.capture_errors();
    let ground = Instance::new([0.0, -0.5, 0.0], [30.0, 0.5, 30.0], [0.5, 0.42, 0.3]).with_pattern(Pattern::Plain, 1.0);
    // Where the ring is nearest the eye, and where it is to one side.
    let (stone, open) = ([0.0, STONE[1], 1.5], [1.5, 0.0, 0.0]);
    let boxes = [ground, Instance::new(stone, STONE, [0.4, 0.4, 0.42]).with_pattern(Pattern::Plain, 1.0)];
    let floor = |x: f32, z: f32| {
        let on = (x - stone[0]).abs() < STONE[0] && (z - stone[2]).abs() < STONE[2];
        Some(if on { 2.0 * STONE[1] } else { 0.0 })
    };
    let camera = Camera { eye: EYE, target: [0.0, 0.0, 0.3], fov_y: 0.9, near: 0.1, far: 80.0, up: Camera::UP };
    let mut draw = |ringed: bool| {
        let mut mesh = GuideMesh::new(EYE);
        if ringed {
            let tint = Tint::new([0.48, 0.005, 0.042], 1.5, 1.0).stark();
            mesh.mark(crate::Mark::harm(1, 0.5), |mesh| mesh.disc([0.0; 3], 1.55, &floor, Ring::new(0.1, 0.0), &tint));
            // As wide as one far off is drawn, reaching up its face if it could.
            let spec = crate::MarkSpec { thinnest: 0.045, thickest: 0.045, share: 1.0, ..crate::MarkSpec::default() };
            let forward = [camera.target[0] - EYE[0], camera.target[1] - EYE[1], camera.target[2] - EYE[2]];
            mesh.settle(&spec, &crate::MarkView { eye: EYE, forward, fov_y: camera.fov_y, aspect: 1.0 });
        }
        // Twice: the prepass's depth the second frame is drawn against is known by then whatever runs first.
        let mut image = Vec::new();
        for _ in 0..2 {
            image =
                renderer.render_image(&Frame { camera, guides: mesh.guides(), ..frame(&boxes, &[]) }).expect("draws");
        }
        image
    };
    let (bare, ringed) = (draw(false), draw(true));
    crate::regression::write_images("INTEGRA_FEEDBACK_IMAGES", &[("ring-behind-stone", &ringed)], WIDE, WIDE);
    let changed = |point: [f32; 3]| {
        let (uv, _) = camera.project(point, 1.0).expect("in view");
        let (x, y) = ((uv[0] * WIDE as f32) as i32, (uv[1] * WIDE as f32) as i32);
        let at = |image: &[u8], x: i32, y: i32| {
            let i = ((y as u32 * WIDE + x as u32) * 4) as usize;
            [image[i] as f32, image[i + 1] as f32, image[i + 2] as f32]
        };
        (-3..=3)
            .flat_map(|dy| (-3..=3).map(move |dx| (x + dx, y + dy)))
            .map(|(x, y)| change(at(&bare, x, y), at(&ringed, x, y)))
            .fold(0.0f32, f32::max)
    };
    assert!(changed(open) > 40.0, "beside it, the ring shows: {}", changed(open));
    let top = [stone[0], 2.0 * STONE[1], stone[2]];
    let face = [stone[0], STONE[1], stone[2] + STONE[2]];
    for (what, at) in [("top", top), ("face", face)] {
        assert!(changed(at) < 6.0, "nothing on its {what}: {}", changed(at));
    }
    assert!(renderer.take_errors().is_empty());
}
