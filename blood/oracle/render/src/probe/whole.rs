//! Scene files ([`scene`]) drawn and timed by the Rust, and what it drew set beside what the port did.
use super::*;
use super::scene::{Ask, Call, Plain, calls};

/// The tier and settings a scene is drawn at instead of the ones it was recorded with. (`fallback` is chosen by
/// `ORACLE_TIER`, which `build.rs` has the renderer ask; `vertex` is High without compute
/// skinning, `unpacked` High with every attribute of a mesh 32-bit.)
fn at(mode: &str, ask: Ask) -> Ask {
    let settings = match mode {
        "high" | "fallback" => ask.settings,
        "flat" => Settings { flat: true, ..ask.settings },
        "vertex" => Settings { compute_skinning: false, ..ask.settings },
        "unpacked" => Settings { packed_vertices: false, ..ask.settings },
        _ => panic!("no way to draw it: {mode} (high | vertex | unpacked | fallback | flat)"),
    };
    let samples = std::env::var("SAMPLES").map_or(settings.image_samples, |n| n.parse().unwrap());
    Ask { settings: Settings { image_samples: samples, gpu_timing: false, ..settings }, ..ask }
}

fn open(mode: &str, ask: &Ask) -> Renderer {
    if matches!(mode, "fallback" | "flat") { unsafe { std::env::set_var("ORACLE_TIER", "fallback") } }
    let r = pollster::block_on(Renderer::headless(ask.size.0, ask.size.1, at(mode, ask.clone()).settings)).unwrap();
    r.capture_errors();
    r
}

/// Which of the frames are looked at: every still, and of frames drawn on after each other the last and each eighth.
fn looked_at(calls: &[Call], i: usize, live: usize) -> bool {
    live % 8 == 7 || calls.get(i + 1).and_then(Call::ask).is_none_or(|a| a.still)
}

/// Draws a scene file's frames into `out`: each picture its width, its height and its texels.
pub fn run(file: &str, mode: &str, out: &str) {
    let bytes = std::fs::read(file).unwrap();
    let calls = calls(&bytes);
    let Some(first) = calls.iter().find_map(Call::ask) else { return println!("no frames: {file}") };
    let mut r = open(mode, &first);
    let (mut pictures, mut live, mut settings) = (Vec::new(), 0, at(mode, first).settings);
    for (i, call) in calls.iter().enumerate() {
        let Some(ask) = call.ask() else { call.play(&mut r); continue };
        let ask = at(mode, ask);
        r.resize(ask.size.0, ask.size.1);
        if ask.settings != settings {
            settings = ask.settings;
            pollster::block_on(r.set_settings(settings));
        }
        let picture = call.frame().with(|f| {
            if ask.still { return Some(r.render_image(f).unwrap()) }
            r.draw(f).unwrap();
            live += 1;
            looked_at(&calls, i, live - 1).then(|| r.read_image().unwrap())
        });
        let Some(picture) = picture else { continue };
        [ask.size.0, ask.size.1].put(&mut pictures);
        pictures.extend(picture);
    }
    for e in r.take_errors() { eprintln!("{e:?}"); }
    std::fs::write(out, pictures).unwrap();
}

fn pictures(file: &str) -> Vec<((u32, u32), Vec<u8>)> {
    let bytes = std::fs::read(file).unwrap_or_default();
    let (mut from, mut found) = (&bytes[..], Vec::new());
    while !from.is_empty() {
        let [w, h] = <[u32; 2]>::get(&mut from);
        found.push(((w, h), scene::take(&mut from, (w * h * 4) as usize).to_vec()));
    }
    found
}

/// The last picture a scene file's frames come to, at High, Fallback and Flat after each other, for the port's golden
/// tests: each its width, its height and its texels without their alpha.
pub fn golden(file: &str, out: &str) {
    let mut all = Vec::new();
    for mode in ["high", "fallback", "flat"] {
        run(file, mode, out);
        let ((w, h), texels) = pictures(out).pop().expect("a picture");
        [w, h].put(&mut all);
        texels.chunks(4).for_each(|t| all.extend_from_slice(&t[..3]));
    }
    std::fs::write(out, all).unwrap();
}

/// How far apart two files of pictures are, a line each; the picture furthest apart onto `sheet`: the first's, the
/// second's, and their difference eight times over.
pub fn compare(a: &str, b: &str, sheet: Option<&str>) {
    let (rust, blood) = (pictures(a), pictures(b));
    if rust.len() != blood.len() { return println!("{a}: {} pictures and {}", rust.len(), blood.len()) }
    let mut worst = (-1.0, 0);
    let mut line = Vec::new();
    for (i, ((size, p), (other, q))) in rust.iter().zip(&blood).enumerate() {
        assert_eq!(size, other);
        let apart = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / p.len() as f64;
        let most = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        let far = p.chunks(4).zip(q.chunks(4)).filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > 16)).count();
        line.push(format!("{apart:.3}/{most}/{:.2}%", far as f64 * 400.0 / p.len() as f64));
        if apart > worst.0 { worst = (apart, i) }
    }
    println!("{} worst {:.3} | {}", std::path::Path::new(a).file_stem().unwrap().display(), worst.0, line.join(" "));
    let Some(sheet) = sheet else { return };
    let Some(((w, h), p)) = rust.get(worst.1) else { return };
    let q = &blood[worst.1].1;
    let (w, h) = (*w as usize, *h as usize);
    let mut rows = Vec::with_capacity(w * h * 12);
    for y in 0..h {
        let row = y * w * 4..(y + 1) * w * 4;
        let (p, q) = (&p[row.clone()], &q[row]);
        rows.extend_from_slice(p);
        rows.extend_from_slice(q);
        for (i, (x, y)) in p.iter().zip(q).enumerate() {
            rows.push(if i % 4 == 3 { 255 } else { (x.abs_diff(*y) as u32 * 8).min(255) as u8 });
        }
    }
    write_png(sheet, w * 3, h, &rows);
}

pub fn write_png(file: &str, w: usize, h: usize, rgba: &[u8]) {
    let mut png = png::Encoder::new(std::fs::File::create(file).unwrap(), w as u32, h as u32);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    let opaque: Vec<u8> = rgba.iter().enumerate().map(|(i, v)| if i % 4 == 3 { 255 } else { *v }).collect();
    png.write_header().unwrap().write_image_data(&opaque).unwrap();
}

/// What a scene's last frame costs the CPU, drawn over and over: the medians of `prepare` (all of its steps) and of
/// everything after it but the submission, of that, and of the time this thread had a CPU for all of it, milliseconds.
pub fn cost(file: &str, mode: &str) {
    let bytes = std::fs::read(file).unwrap();
    let calls = calls(&bytes);
    let last = calls.iter().filter(|c| c.ask().is_some()).last().unwrap();
    let ask = at(mode, last.ask().unwrap());
    let mut r = open(mode, &ask);
    calls.iter().filter(|c| c.ask().is_none()).for_each(|c| c.play(&mut r));
    let frame = last.frame();
    let on_cpu = || -> u64 {
        let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
        text.split(' ').next().unwrap().parse().unwrap()
    };
    let mut steps: [Vec<f32>; 4] = Default::default();
    for k in 0..70 {
        let since = on_cpu();
        frame.with(|f| r.draw(f).unwrap());
        let mut took = [0.0, 0.0, 0.0, (on_cpu() - since) as f32 / 1e6];
        r.finish().unwrap();
        if k < 20 { continue }
        for step in &r.cpu_timings().phases {
            took[if step.pass.starts_with("prepare") { 0 } else if step.pass == "submit" { 2 } else { 1 }] += step.ms;
        }
        steps.iter_mut().zip(took).for_each(|(all, ms)| all.push(ms));
    }
    let [prepare, encode, submit, thread] = steps.map(|mut all| {
        all.sort_by(f32::total_cmp);
        all[25]
    });
    let name = std::path::Path::new(file).file_stem().unwrap().display().to_string();
    println!(
        "{name} {mode}: prepare {prepare:.3} ms, encode {encode:.3} ms, submit {submit:.3} ms, on the CPU {thread:.3} ms in all"
    );
}

/// A scene file with only its last `frames` frames, everything given in between as it was.
pub fn trim(file: &str, frames: usize, out: &str) {
    let bytes = std::fs::read(file).unwrap();
    let calls = calls(&bytes);
    let all = calls.iter().filter(|c| c.ask().is_some()).count();
    let (mut kept, mut seen) = (Vec::new(), 0);
    for call in &calls {
        if call.ask().is_some() {
            seen += 1;
            if seen + frames <= all { continue }
        }
        call.write(&mut kept);
    }
    std::fs::write(out, kept).unwrap();
}
