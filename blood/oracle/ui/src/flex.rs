//! Random trees of boxes in every style a document can give, laid out by taffy.
use crate::H;
use integra_math::random::Rng;
use taffy::prelude::*;
use taffy::{LengthPercentage, LengthPercentageAuto, Rect};

const SIZES: [f32; 12] = [0.0, 3.0, 7.5, 12.0, 20.0, 33.3, 48.0, 64.0, 90.25, 120.0, 200.0, 333.0];
const SHARES: [f32; 8] = [0.0, 0.1, 0.25, 0.333, 0.5, 0.75, 1.0, 1.2];

/// One of: nothing, pixels or a share, `likely` in 16 of not being nothing.
enum L { No, Px(f32), Of(f32) }
fn len(r: &mut Rng, likely: u32) -> L {
    if r.below(16) >= likely { return L::No }
    if r.below(3) > 0 { L::Px(SIZES[r.below(12) as usize]) } else { L::Of(SHARES[r.below(8) as usize]) }
}
fn auto(l: L) -> LengthPercentageAuto {
    match l { L::No => LengthPercentageAuto::auto(), L::Px(x) => LengthPercentageAuto::length(x), L::Of(x) => LengthPercentageAuto::percent(x) }
}
fn plain(l: L) -> LengthPercentage {
    match l { L::No => LengthPercentage::length(0.0), L::Px(x) => LengthPercentage::length(x), L::Of(x) => LengthPercentage::percent(x) }
}
fn dim(l: L) -> Dimension {
    match l { L::No => Dimension::auto(), L::Px(x) => Dimension::length(x), L::Of(x) => Dimension::percent(x) }
}
fn align(k: u32) -> AlignItems {
    [AlignItems::FLEX_START, AlignItems::FLEX_END, AlignItems::CENTER, AlignItems::STRETCH, AlignItems::BASELINE][k as usize]
}
fn sides<T>(r: &mut Rng, likely: u32, of: fn(L) -> T) -> Rect<T> {
    let mut side = || of(len(r, likely));
    let (left, right, top, bottom) = (side(), side(), side(), side());
    Rect { left, right, top, bottom }
}
fn pair<T>(r: &mut Rng, likely: u32, of: fn(L) -> T) -> Size<T> {
    let (width, height) = (of(len(r, likely)), of(len(r, likely)));
    Size { width, height }
}

fn style(r: &mut Rng, plainness: u32) -> Style {
    let rare = |r: &mut Rng, n: u32| r.below(16) < n / (1 + plainness);
    let mut s = Style {
        display: if rare(r, 1) { Display::None } else { Display::Flex },
        position: if rare(r, 4) { Position::Absolute } else { Position::Relative },
        ..Style::default()
    };
    let inset = if s.position == Position::Absolute { 8 } else { 1 };
    s.inset = sides(r, inset, auto);
    s.size = pair(r, 6, dim);
    s.min_size = pair(r, 3 / (1 + plainness), auto);
    s.max_size = pair(r, 3 / (1 + plainness), auto);
    if rare(r, 3) { s.aspect_ratio = Some([0.5, 1.0, 1.5, 2.0][r.below(4) as usize]) }
    s.flex_direction = [FlexDirection::Row, FlexDirection::Column, FlexDirection::RowReverse, FlexDirection::ColumnReverse]
        [(r.below(2) + if r.below(4) == 0 { 2 } else { 0 }) as usize];
    s.justify_content = [AlignContent::FLEX_START, AlignContent::FLEX_END, AlignContent::CENTER, AlignContent::SPACE_BETWEEN,
        AlignContent::SPACE_AROUND, AlignContent::SPACE_EVENLY][r.below(6) as usize];
    s.align_items = align(r.below(5));
    if r.below(4) == 0 { s.align_self = Some(align(r.below(5))) }
    let gap = |l: &L| match *l { L::No => L::No, L::Px(x) => L::Px(x), L::Of(x) => L::Of(x) };
    let g = len(r, 5);
    s.gap = Size { width: plain(gap(&g)), height: plain(g) };
    s.padding = sides(r, 3, plain);
    // No margin where there is none, and one that springs now and then.
    let springs = rare(r, 4);
    s.margin = sides(r, if springs { 8 } else { 3 }, if springs { auto } else { |l| match l {
        L::No => LengthPercentageAuto::length(0.0), l => auto(l),
    } });
    s.flex_grow = [0.0, 0.0, 0.0, 1.0, 2.0, 0.3][r.below(6) as usize];
    s.flex_shrink = [1.0, 1.0, 1.0, 0.0, 2.0, 0.4][r.below(6) as usize];
    s
}

type Tree = TaffyTree<[f32; 2]>;
struct Case { tree: Tree, ids: Vec<NodeId>, texts: Vec<usize> }
fn text(r: &mut Rng) -> [f32; 2] { [r.range(0.0, 160.0), r.range(8.0, 40.0)] }

fn node(c: &mut Case, r: &mut Rng, depth: u32, plainness: u32) -> NodeId {
    let i = c.ids.len();
    c.ids.push(NodeId::new(0));
    let s = style(r, plainness);
    let id = if depth > 0 && r.below(3) == 0 {
        c.texts.push(i);
        let size = text(r);
        c.tree.new_leaf_with_context(s, size).unwrap()
    } else {
        let id = c.tree.new_leaf(s).unwrap();
        let most = if depth == 0 { 6 } else if depth < 4 { 5 } else { 1 };
        for _ in 0..r.below(most) {
            let child = node(c, r, depth + 1, plainness);
            c.tree.add_child(id, child).unwrap();
        }
        id
    };
    c.ids[i] = id;
    id
}

pub fn lay_out(tree: &mut Tree, root: NodeId, w: f32, h: f32) {
    let available = Size { width: AvailableSpace::Definite(w), height: AvailableSpace::Definite(h) };
    tree.compute_layout_with_measure(root, available, |inputs, _, context, style| {
        taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |known, _| {
            let [w, h] = context.map_or([0.0, 0.0], |c| *c);
            Size { width: known.width.unwrap_or(w), height: known.height.unwrap_or(h) }
        })
    }).unwrap();
}

fn hash(c: &Case, h: &mut H) {
    for &id in &c.ids {
        let l = c.tree.layout(id).unwrap();
        for x in [l.location.x, l.location.y, l.size.width, l.size.height, l.padding.left, l.padding.right, l.padding.top, l.padding.bottom] { h.f(x) }
    }
}

/// A tree laid out, then again after each of a few of its texts and styles changes.
pub fn case(n: usize, show: bool) -> u64 {
    let r = &mut Rng::seeded(n as u64);
    let mut c = Case { tree: Tree::new(), ids: Vec::new(), texts: Vec::new() };
    let plainness = r.below(3);
    let root = node(&mut c, r, 0, plainness);
    let mut h = H::new();
    let (w, tall) = (100.0 + r.below(900) as f32, 80.0 + r.below(700) as f32);
    lay_out(&mut c.tree, root, w, tall);
    hash(&c, &mut h);
    if show { print(&c) }
    for _ in 0..4 {
        if !c.texts.is_empty() {
            let i = c.texts[r.below(c.texts.len() as u32) as usize];
            let size = text(r);
            c.tree.set_node_context(c.ids[i], Some(size)).unwrap();
        }
        if r.below(2) == 0 {
            let i = r.below(c.ids.len() as u32) as usize;
            let s = style(r, plainness);
            c.tree.set_style(c.ids[i], s).unwrap();
        }
        lay_out(&mut c.tree, root, w, tall);
        hash(&c, &mut h);
        if show { print(&c) }
    }
    h.0.finish()
}

fn print(c: &Case) {
    for (i, &id) in c.ids.iter().enumerate() {
        let l = c.tree.layout(id).unwrap();
        println!("{i}: {} {} {} {}", l.location.x, l.location.y, l.size.width, l.size.height);
        let l = c.tree.unrounded_layout(id);
        println!("#{i} {} {} {} {} pad {:?}", l.location.x, l.location.y, l.size.width, l.size.height, l.padding);
    }
    println!();
}

pub fn show(n: usize) {
    let r = &mut Rng::seeded(n as u64);
    let mut c = Case { tree: Tree::new(), ids: Vec::new(), texts: Vec::new() };
    let plainness = r.below(3);
    let root = node(&mut c, r, 0, plainness);
    let _ = root;
    for (i, &id) in c.ids.iter().enumerate() {
        let s = c.tree.style(id).unwrap();
        println!("{i} in {:?}: {s:?}\n", c.tree.parent(id).and_then(|p| c.ids.iter().position(|&x| x == p)));
    }
    case(n, true);
}
