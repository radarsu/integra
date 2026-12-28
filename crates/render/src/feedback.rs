//! Headless checks of what makes a blow land: its light on the figure it strikes, blows landing and being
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

/// A ball half a metre round, of `color`, its middle a metre up.
fn ball(renderer: &mut Renderer, color: &str) -> crate::ModelId {
    renderer.upload_model(&baked_ball(color))
}

fn baked_ball(color: &str) -> integra_model::Baked {
    let recipe = format!(
        r##"{{ "name": "ball", "resolution": 0.02,
        "bones": [ {{ "name": "hips", "at": [0, 1, 0] }} ],
        "materials": {{ "skin": {{ "color": "{color}", "roughness": 0.7 }} }},
        "parts": [ {{ "name": "ball", "bone": "hips", "material": "skin",
                     "shape": {{ "sphere": {{ "c": [0, 0, 0], "r": 0.5 }} }} }} ] }}"##
    );
    let read = |p: &str| (p == "ball.json").then(|| recipe.to_string());
    integra_model::bake(&integra_model::load("ball.json", &read).expect("recipe")).expect("bakes")
}

/// `model` where it was made, unposed.
fn still(model: crate::ModelId, flash: crate::Accent) -> ModelInstance {
    ModelInstance {
        model,
        transform: IDENTITY,
        bones: Shared::EMPTY,
        tints: Tints::NONE,
        cloth: Shared::EMPTY,
        flash,
        dissolve: ModelInstance::SOLID,
    }
}

fn drawn(renderer: &mut Renderer, model: crate::ModelId, flash: crate::Accent) -> Vec<u8> {
    renderer.render_image(&frame(&[], &[still(model, flash)])).expect("draws")
}

/// A blow lights the body where it lands, that far and no further, on the side it came from; the
/// hardest one leaves the body its colour and its shading.
#[test]
fn a_blow_lights_the_body_where_it_lands_and_never_whites_it_out() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let model = ball(renderer, "#a05030");
    let hit = |at: [f32; 3], push: [f32; 3], reach: f32, amount: f32| crate::Hit { at, push, reach, amount };
    let white = [1.0, 1.0, 1.0];
    let into = [0.0, 0.0, -1.0];
    let off = drawn(renderer, model, ModelInstance::NO_FLASH);
    assert_eq!(off, drawn(renderer, model, crate::Accent::hit(white, hit([0.0, 1.0, 0.5], into, 0.2, 0.0))), "none");
    let nan = hit([f32::NAN, 1.0, 0.5], into, 0.2, 1.0);
    assert_eq!(off, drawn(renderer, model, crate::Accent::hit(white, nan)), "nor of one that is nowhere");

    // Light, on the middle of its front; the ball's edge on the middle row is 24 pixels out.
    let c = SIZE as i32 / 2;
    let light = drawn(renderer, model, crate::Accent::hit(white, hit([0.0, 1.0, 0.5], into, 0.15, 1.0)));
    let (at_off, at_lit) = (mean(&off, c, c, 1), mean(&light, c, c, 1));
    assert!(luma(at_lit) > luma(at_off) + 25.0, "lit where it lands: {at_off:?} → {at_lit:?}");
    for (x, y) in [(c + 14, c), (c - 14, c), (c, c - 14), (4, 4)] {
        let (a, b) = (mean(&off, x, y, 1), mean(&light, x, y, 1));
        assert!(change(a, b) <= 1.5, "and not {:?} away: {a:?} → {b:?}", (x - c, y - c));
    }

    // The hardest there is, over the whole near side.
    let heavy = drawn(renderer, model, crate::Accent::hit(white, hit([0.0, 1.0, 0.5], into, 1.5, 1.0)));
    let (front, side) = (mean(&heavy, c, c, 3), mean(&heavy, c - 20, c, 1));
    assert!(luma(front) > luma(at_off) + 25.0, "{front:?}");
    assert!(luma(front) > luma(side) + 15.0, "it keeps its shape: {front:?} against {side:?}");
    for (what, lit) in [("light", at_lit), ("heavy", front)] {
        assert!(lit[0] < 252.0 && lit[0] > lit[2] + 25.0, "{what}: still its own colour: {lit:?}");
    }

    // From behind it, its near side stays as it was; and two blows show at once.
    let behind = drawn(renderer, model, crate::Accent::hit(white, hit([0.0, 1.0, -0.5], [0.0, 0.0, 1.0], 0.6, 1.0)));
    assert!(change(mean(&off, c, c, 2), mean(&behind, c, c, 2)) <= 1.5, "a blow in its back");
    let mut two = crate::Accent::hit(white, hit([-0.3, 1.0, 0.4], into, 0.15, 1.0));
    two.hits[1] = hit([0.3, 1.0, 0.4], into, 0.15, 1.0);
    let two = drawn(renderer, model, two);
    for x in [c - 14, c + 14] {
        assert!(luma(mean(&two, x, c, 1)) > luma(mean(&off, x, c, 1)) + 15.0, "each where it lands");
    }
    assert!(renderer.take_errors().is_empty());
}

/// A figure that stands out is brighter along the side the key light stands on, and hardly changed
/// anywhere else.
#[test]
fn a_figure_that_stands_out_catches_the_scene_s_light_down_one_side() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let model = ball(renderer, "#201c1a");
    let off = drawn(renderer, model, ModelInstance::NO_FLASH);
    let on = drawn(renderer, model, crate::Accent { stands_out: 1.0, ..crate::Accent::NONE });
    let c = SIZE as i32 / 2;
    let gain = |x: i32, y: i32| luma(mean(&on, x, y, 0)) - luma(mean(&off, x, y, 0));
    // The studio's key stands to the right of the eye.
    let (near, middle, far) = (gain(c + 22, c - 4), gain(c, c), gain(c - 22, c + 4));
    assert!(near > 4.0 && near > middle * 1.5 && near > far * 1.5, "{near} against {middle} and {far}");
    assert!(middle >= 0.0 && far >= 0.0);
    assert!(change(mean(&off, 4, 4, 2), mean(&on, 4, 4, 2)) <= 1.0, "nothing round it");
    assert!(renderer.take_errors().is_empty());
}

/// Effects' lights add so much to what a place holds and no more, however bright they are and
/// however many, falling off as widely; a lamp lights as it is.
#[test]
fn effects_lights_never_bleach_what_they_fall_on() {
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    let boxes = wall();
    let light = |intensity: f32| crate::PointLight {
        position: [0.0, 1.0, -0.5],
        radius: 4.0,
        color: [1.0, 1.0, 1.0],
        intensity,
    };
    let c = SIZE as i32 / 2;
    let draw = |renderer: &mut Renderer, lights: &[crate::PointLight], lamps: &[crate::Lamp]| {
        let effects = Effects { lights, lamps, ..Effects::NONE };
        let image = renderer.render_image(&Frame { effects, ..frame(&boxes, &[]) }).expect("draws");
        (luma(mean(&image, c, c, 2)), luma(mean(&image, 8, c, 2)))
    };
    let (off, off_far) = draw(renderer, &[], &[]);
    let (faint, _) = draw(renderer, &[light(0.4)], &[]);
    let (strong, _) = draw(renderer, &[light(40.0)], &[]);
    let (blinding, blinding_far) = draw(renderer, &[light(4000.0)], &[]);
    let (crowd, _) = draw(renderer, &[light(4000.0); 6], &[]);
    let (lamp, _) = draw(renderer, &[], &[crate::Lamp::bare(light(40.0))]);
    assert!(faint > off + 3.0, "a faint one shows: {off} → {faint}");
    assert!(strong > faint && blinding < 250.0, "{faint} {strong} {blinding}");
    assert!(blinding - strong < 25.0 && crowd - blinding < 4.0, "it levels off: {strong} {blinding} {crowd}");
    assert!(blinding_far > off_far + 3.0 && blinding_far <= blinding, "into a wide pool: {off_far} → {blinding_far}");
    assert!(lamp > strong + 10.0, "a lamp is the scene's own: {lamp} against {strong}");
    assert!(renderer.take_errors().is_empty());
}

/// A lamp beside black fur shows its strands, most on the side it stands on; an effect's light
/// shows them too and never bleaches them.
#[test]
fn a_lamp_lights_fur_from_the_side_it_stands_on() {
    use integra_model::hair::{Groom, Lock, Pass};
    let Some(mut renderer) = renderer() else { return };
    let renderer = &mut renderer;
    // Short locks combed down all over the ball: a coat (no scalp).
    let lock = |i: usize| {
        let y = 1.0 - 2.0 * (i as f32 + 0.5) / 900.0;
        let (r, a) = ((1.0 - y * y).sqrt(), i as f32 * 2.399_963);
        let out = [r * a.cos(), y, r * a.sin()];
        let across = [-a.sin(), 0.0, a.cos()];
        let down = [y * a.cos(), -r, y * a.sin()];
        let at = |along: f32, lift: f32| -> [f32; 3] {
            std::array::from_fn(|k| [0.0, 1.0, 0.0][k] + out[k] * (0.5 + lift) + down[k] * along)
        };
        Lock {
            points: vec![at(0.0, 0.0).into(), at(0.03, 0.012).into(), at(0.06, 0.016).into()],
            across: vec![across.into(); 3],
            out: vec![out.into(); 3],
            width: 0.045,
            taper: 0.3,
            clump: 0.2,
            round: 0.3,
            wave: 0.0,
            stagger: 0.2,
            count: 40,
            depth: 1.0,
            random: 0.5,
            root: [0.012; 3],
            tip: [0.02; 3],
            root_bone: 0,
            tip_bone: 0,
            blend: [0.0; 2],
            pass: Pass::Free,
            outer: vec![1.0; 3],
        }
    };
    let coat = Groom {
        material: 0,
        scalp: None,
        width: 0.001,
        detail: 1.0,
        segment: 0.03,
        locks: (0..900).map(lock).collect(),
        cover: None,
    };
    let mut baked = baked_ball("#050505");
    baked.groom = Some(coat);
    let model = renderer.upload_model(&baked);
    let draw = |renderer: &mut Renderer, lights: &[crate::PointLight], lamps: &[crate::Lamp]| {
        let effects = Effects { lights, lamps, ..Effects::NONE };
        let studio = Lighting::studio();
        let night =
            Lighting { sun: crate::DirectionalLight { intensity: 0.05, ..studio.sun }, lights: [None; 3], ..studio };
        let instance = still(model, ModelInstance::NO_FLASH);
        renderer.render_image(&Frame { effects, lighting: night, ..frame(&[], &[instance]) }).expect("draws")
    };
    let light = |intensity: f32| crate::PointLight {
        position: [1.4, 1.2, 0.9],
        radius: 6.0,
        color: [1.0, 0.7, 0.4],
        intensity,
    };
    let c = SIZE as i32 / 2;
    let off = draw(renderer, &[], &[]);
    let gain = |image: &[u8], x: i32| luma(mean(image, x, c, 2)) - luma(mean(&off, x, c, 2));
    let lamp = draw(renderer, &[], &[crate::Lamp::bare(light(30.0))]);
    let (near, far) = (gain(&lamp, c + 14), gain(&lamp, c - 14));
    assert!(near > 12.0 && near > far * 1.5, "lit from its side: {near} against {far}");
    let behind = crate::PointLight { position: [0.0, 1.2, -1.4], ..light(30.0) };
    let behind = gain(&draw(renderer, &[], &[crate::Lamp::bare(behind)]), c);
    assert!(behind.abs() < 3.0, "what it grows on is in the way of one behind it: {behind}");
    let blinding = draw(renderer, &[light(4000.0)], &[]);
    let lit = mean(&blinding, c + 14, c, 2);
    assert!(gain(&blinding, c + 14) > 3.0 && luma(lit) < 200.0, "an effect's: {lit:?}");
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
    let built = crate::Built {
        pattern: crate::Pattern::Plain,
        unit: 1.0,
        roughness: 0.8,
        emissive: 0.0,
        weathering: crate::WeatheringId::NONE,
        along_level: true,
        seed: 0,
        ground: -1.0,
    };
    let boards = corners.map(|p @ [x, y, _]| built.vertex(p, [0.0, 0.0, 1.0], red, x, y + 1.0, 4.0, [x + 2.0, 2.0 - x]));
    // A prop's, and a building's (a kit's still parts: a banner's pole).
    let sheets = [
        renderer.upload_mesh(&vertices, &[0, 1, 2, 0, 2, 3], Shading::Plain),
        renderer.upload_built(&boards, &[0, 1, 2, 0, 2, 3]),
    ];
    for mesh in sheets {
        clears(renderer, mesh);
    }
    assert!(renderer.take_errors().is_empty());
}

/// Holds `mesh`, a sheet across the whole view between the eye and its target, to clearing the line there.
fn clears(renderer: &mut Renderer, mesh: crate::MeshId) {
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
    let unasked = draw(renderer, whole.giving_way(), Clearing::NONE);
    let furthest = unasked.iter().zip(&solid).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(furthest <= Some(1), "no clearing: whole, to the rounding: {furthest:?}");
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
