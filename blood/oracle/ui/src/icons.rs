//! The game's pictures as resvg draws them.
use integra_math::hash::fnv64;
use resvg::{tiny_skia, usvg};
use std::path::{Path, PathBuf};
use std::time::Instant;

const FOLDERS: [&str; 5] = ["ui/icons", "characters/decals", "props/models", "props/models/secrets", "props/models/villages"];
/// How wide each of the game's is drawn.
const SIDE: u32 = 64;
/// And how large each of those made for the tests: odd sizes, and of another shape than they are.
const MADE: [(u32, u32); 3] = [(37, 29), (64, 48), (111, 71)];

/// Writes to `out` a line for every picture under `data` and in the folder `made`: how large it is drawn, the
/// hash of its premultiplied RGBA and its path. For `model/vector/golden_tests.blood`.
pub fn digest(data: &str, made: &str, out: &str) {
    let mut all = String::new();
    let mut add = |name: &str, tree: &usvg::Tree, w: u32, h: u32| all += &format!("{w} {h} {:016x} {name}\n", fnv64(&draw(tree, w, h)));
    for path in game(data) {
        let tree = read(&path);
        let name = path.strip_prefix(data).unwrap().to_str().unwrap();
        add(name, &tree, SIDE, height(&tree, SIDE));
    }
    for path in svgs(made) {
        let tree = read(&path);
        for (w, h) in MADE { add(path.file_name().unwrap().to_str().unwrap(), &tree, w, h) }
    }
    std::fs::write(out, all).unwrap();
}

/// Writes the premultiplied RGBA of one picture, `w` by `h`.
pub fn pixels(path: &str, w: u32, h: u32, out: &str) { std::fs::write(out, draw(&read(Path::new(path)), w, h)).unwrap() }

/// What reading and drawing all of the game's pictures cost, the least of `rounds`.
pub fn cost(data: &str, rounds: usize) {
    let files: Vec<_> = game(data).iter().map(|p| std::fs::read(p).unwrap()).collect();
    let parse = |b: &Vec<u8>| usvg::Tree::from_data(b, &usvg::Options::default()).unwrap();
    let least = |of: &mut dyn FnMut()| (0..rounds).map(|_| { let start = Instant::now(); of(); start.elapsed().as_secs_f64() * 1e3 }).fold(f64::INFINITY, f64::min);
    let reading = least(&mut || for f in &files { std::hint::black_box(parse(f)); });
    let trees: Vec<_> = files.iter().map(parse).collect();
    let drawing = least(&mut || for t in &trees { std::hint::black_box(draw(t, SIDE, height(t, SIDE))); });
    println!("{} pictures: read {reading:.1} ms, drawn {drawing:.1} ms", files.len());
}

fn game(data: &str) -> Vec<PathBuf> { FOLDERS.iter().flat_map(|f| svgs(&format!("{data}/{f}"))).collect() }
pub fn svgs(folder: &str) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "svg")).collect();
    paths.sort();
    paths
}
pub fn read(path: &Path) -> usvg::Tree { usvg::Tree::from_data(&std::fs::read(path).unwrap(), &usvg::Options::default()).unwrap() }

/// How high a picture `w` wide is.
pub fn height(tree: &usvg::Tree, w: u32) -> u32 { (tree.size().height() / tree.size().width() * w as f32).round().max(1.0) as u32 }
pub fn draw(tree: &usvg::Tree, w: u32, h: u32) -> Vec<u8> {
    let of = tree.size();
    let mut map = tiny_skia::Pixmap::new(w, h).unwrap();
    resvg::render(tree, tiny_skia::Transform::from_scale(w as f32 / of.width(), h as f32 / of.height()), &mut map.as_mut());
    map.take()
}
