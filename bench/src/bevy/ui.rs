//! Bevy's side of the `ui.*` cases: `bevy_text`'s pipeline (parley shaping, swash rasterising
//! into its font atlases) on `ui.text`'s strings; and, for a game's document ([`frame`]: Shinobi
//! Society's arena's `ui.frame`), `bevy_ui`'s layout (taffy, as integra-ui's) over the same tree,
//! with `bevy_text` measuring and laying out its text.
//!
//! bevy_ui has no counterpart of integra-ui's painting into quads in this headless subset (that
//! is bevy_ui_render's extraction), so a document's frame times Bevy's layout and text systems only.

use std::collections::{BTreeMap, HashSet};

use bevy_app::{App, HierarchyPropagatePlugin, PostUpdate, PropagateSet, TaskPoolPlugin};
use bevy_asset::Assets;
use bevy_camera::{Camera, Camera2d, ComputedCameraValues, RenderTargetInfo, Viewport};
use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryState;
use bevy_ecs::schedule::SingleThreadedExecutor;
use bevy_ecs::system::RunSystemOnce;
use bevy_image::Image;
use bevy_math::{UVec2, Vec2};
use bevy_text::{
    ComputedTextBlock, Font, FontAtlasSet, FontCx, FontHinting, FontSize, FontSource, Justify, LayoutCx, LetterSpacing,
    LineBreak, LineHeight, RemSize, ScaleCx, TextBounds, TextColor, TextElement, TextFont, TextIterScratch, TextLayout,
    TextLayoutInfo, TextPipeline, detect_text_needs_rerender, load_font_assets_into_font_collection,
};
use bevy_ui::prelude::*;
use bevy_ui::ui_surface::UiSurface;
use bevy_ui::update::propagate_ui_target_cameras;
use bevy_ui::widget::{measure_text_system, text_system};
use bevy_ui::{
    ComputedNode, ComputedUiRenderTargetInfo, ComputedUiTargetCamera, sync_font_size_to_em_size, ui_layout_system,
};
use serde_json::Value;

use crate::cases::ui::{self as int, Document, FONT, SCREEN, TEXT, TEXT_SIZES};
use crate::{Workload, fixture};

pub fn workload(id: &str, _p: &Value) -> Option<Box<dyn Workload>> {
    Some(match id {
        "ui.text" => Box::new(Text::new()),
        _ => return None,
    })
}

// ---- documents ---------------------------------------------------------------------------------

/// Bevy's side of a document every frame (integra's: `cases::ui::frame`): its tree spawned as
/// bevy_ui nodes, then every frame the host's new text where a value it shows changed and bars as
/// wide as their value, and bevy_ui's layout and text systems. The check is how many nodes with an
/// id were laid out with a size.
pub fn frame(document: Document) -> Box<dyn Workload> {
    Box::new(Frame::new(document))
}

/// A node the document gave an `id`.
#[derive(Component)]
struct Named;

/// A text node: its template and the values it reads.
#[derive(Component)]
struct Bound {
    template: String,
    holes: Vec<String>,
}

/// A bar's fill (a child node as wide as its value), and the value it shows.
#[derive(Component)]
struct BarFill(String);

struct Frame {
    app: App,
    values: BTreeMap<String, Value>,
    live: fn(u64) -> Vec<(&'static str, Value)>,
    frame: u64,
    texts: QueryState<(&'static Bound, &'static mut bevy_ui::widget::Text)>,
    bars: QueryState<(&'static BarFill, &'static mut Node)>,
    laid_out: QueryState<&'static ComputedNode, With<Named>>,
}

impl Frame {
    fn new(document: Document) -> Frame {
        let mut app = App::new();
        app.add_plugins(TaskPoolPlugin::default());
        app.add_plugins(HierarchyPropagatePlugin::<ComputedUiTargetCamera>::new(PostUpdate));
        app.add_plugins(HierarchyPropagatePlugin::<ComputedUiRenderTargetInfo>::new(PostUpdate));
        app.init_resource::<UiScale>()
            .init_resource::<UiSurface>()
            .init_resource::<TextPipeline>()
            .init_resource::<FontCx>()
            .init_resource::<LayoutCx>()
            .init_resource::<ScaleCx>()
            .init_resource::<RemSize>()
            .init_resource::<FontAtlasSet>()
            .init_resource::<TextIterScratch>()
            .insert_resource(Assets::<Font>::default())
            .insert_resource(Assets::<Image>::default());
        // bevy_ui's own order (UiPlugin, build_text_interop), single-threaded.
        app.add_systems(
            PostUpdate,
            (
                ApplyDeferred,
                propagate_ui_target_cameras,
                load_font_assets_into_font_collection,
                detect_text_needs_rerender,
                measure_text_system,
                sync_font_size_to_em_size,
                ui_layout_system,
                text_system,
            )
                .chain(),
        );
        app.configure_sets(
            PostUpdate,
            PropagateSet::<ComputedUiTargetCamera>::default()
                .after(propagate_ui_target_cameras)
                .before(ui_layout_system),
        );
        app.configure_sets(
            PostUpdate,
            PropagateSet::<ComputedUiRenderTargetInfo>::default()
                .after(propagate_ui_target_cameras)
                .before(ui_layout_system),
        );
        app.edit_schedule(PostUpdate, |s| {
            s.set_executor(SingleThreadedExecutor::new());
        });

        let world = app.world_mut();
        let size = UVec2::new(SCREEN[0] as u32, SCREEN[1] as u32);
        world.spawn((
            Camera2d,
            Camera {
                computed: ComputedCameraValues {
                    target_info: Some(RenderTargetInfo { physical_size: size, scale_factor: 1.0 }),
                    ..Default::default()
                },
                viewport: Some(Viewport { physical_size: size, ..Default::default() }),
                ..Default::default()
            },
        ));
        let font = (document.read)(document.font).expect("the document's face");
        let font = world.resource_mut::<Assets<Font>>().add(Font::from_bytes(font));
        let tree = document.tree();
        let values = document.values;
        let root = Node { width: Val::Px(SCREEN[0]), height: Val::Px(SCREEN[1]), ..node(&tree["style"]) };
        let root = world.spawn(root).id();
        for child in tree["children"].as_array().into_iter().flatten() {
            spawn(world, child, root, &font, &values);
        }

        let texts = world.query();
        let bars = world.query();
        let laid_out = world.query_filtered();
        let mut frame = Frame { app, values, live: document.live, frame: 0, texts, bars, laid_out };
        // The first frame builds the layout tree and measures and rasterises every text.
        frame.run();
        frame
    }
}

/// Spawn `json` (an expanded document node) under `parent`, as bevy_ui nodes.
fn spawn(
    world: &mut World,
    json: &Value,
    parent: Entity,
    font: &bevy_asset::Handle<Font>,
    values: &BTreeMap<String, Value>,
) {
    let mut e = world.spawn((node(&json["style"]), ChildOf(parent)));
    if json.get("id").is_some() {
        e.insert(Named);
    }
    if let Some(template) = json.get("text").and_then(Value::as_str) {
        let px = json.get("size").and_then(Value::as_f64).unwrap_or(16.0).round().max(1.0) as f32;
        let justify = match json.get("align").and_then(Value::as_str) {
            Some("center") => Justify::Center,
            Some("right") => Justify::Right,
            _ => Justify::Left,
        };
        e.insert((
            bevy_ui::widget::Text::new(int::fill(template, values)),
            TextFont { font: FontSource::Handle(font.clone()), font_size: FontSize::Px(px), ..Default::default() },
            TextLayout::new(justify, LineBreak::NoWrap),
            Bound { template: template.to_owned(), holes: int::holes(template) },
        ));
    }
    let id = e.id();
    if json.get("kind").and_then(Value::as_str) == Some("bar") {
        let name = json["value"].as_str().unwrap_or_default().trim_start_matches('$').to_owned();
        let fraction = values.get(&name).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let fill = Node { width: Val::Percent(fraction * 100.0), height: Val::Percent(100.0), ..Default::default() };
        world.spawn((fill, BarFill(name), ChildOf(id)));
    }
    for child in json["children"].as_array().into_iter().flatten() {
        spawn(world, child, id, font, values);
    }
}

/// A document `style` as a bevy_ui `Node` (its reference height is the screen's: one reference
/// pixel is one pixel).
fn node(style: &Value) -> Node {
    let val = |v: &Value| match v {
        Value::Number(n) => Val::Px(n.as_f64().unwrap_or(0.0) as f32),
        Value::String(s) if s == "auto" => Val::Auto,
        Value::String(s) => Val::Percent(s.trim_end_matches('%').trim().parse().unwrap_or(0.0)),
        _ => Val::Auto,
    };
    let get = |name: &str| style.get(name).map(val);
    let edges = |name: &str| -> UiRect {
        let lens: Vec<Val> = match style.get(name) {
            None => return UiRect::ZERO,
            Some(Value::Array(items)) => items.iter().map(val).collect(),
            Some(one) => vec![val(one)],
        };
        let zero = |v: Val| if v == Val::Auto { Val::ZERO } else { v };
        match lens[..] {
            [a] => UiRect::all(zero(a)),
            [v, h] => UiRect::axes(zero(h), zero(v)),
            [t, r, b, l] => UiRect::new(zero(l), zero(r), zero(t), zero(b)),
            _ => UiRect::ZERO,
        }
    };
    let align = |name: &str| match style.get(name).and_then(Value::as_str) {
        Some("start") => Some(AlignItems::FlexStart),
        Some("end") => Some(AlignItems::FlexEnd),
        Some("center") => Some(AlignItems::Center),
        Some("stretch") => Some(AlignItems::Stretch),
        Some("baseline") => Some(AlignItems::Baseline),
        _ => None,
    };
    let mut node = Node {
        display: if style.get("display").and_then(Value::as_str) == Some("none") {
            Display::None
        } else {
            Display::Flex
        },
        position_type: if style.get("position").and_then(Value::as_str) == Some("absolute") {
            PositionType::Absolute
        } else {
            PositionType::Relative
        },
        left: get("left").unwrap_or(Val::Auto),
        right: get("right").unwrap_or(Val::Auto),
        top: get("top").unwrap_or(Val::Auto),
        bottom: get("bottom").unwrap_or(Val::Auto),
        width: get("width").unwrap_or(Val::Auto),
        height: get("height").unwrap_or(Val::Auto),
        min_width: get("min_width").unwrap_or(Val::Auto),
        min_height: get("min_height").unwrap_or(Val::Auto),
        max_width: get("max_width").unwrap_or(Val::Auto),
        max_height: get("max_height").unwrap_or(Val::Auto),
        aspect_ratio: style.get("aspect_ratio").and_then(Value::as_f64).map(|a| a as f32),
        flex_direction: match style.get("flex_direction").and_then(Value::as_str) {
            Some("column") => FlexDirection::Column,
            Some("row_reverse") => FlexDirection::RowReverse,
            Some("column_reverse") => FlexDirection::ColumnReverse,
            _ => FlexDirection::Row,
        },
        padding: edges("padding"),
        margin: edges("margin"),
        flex_grow: style.get("flex_grow").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        flex_shrink: style.get("flex_shrink").and_then(Value::as_f64).unwrap_or(1.0) as f32,
        ..Default::default()
    };
    if let Some(gap) = get("gap") {
        let gap = if gap == Val::Auto { Val::ZERO } else { gap };
        node.row_gap = gap;
        node.column_gap = gap;
    }
    if let Some(a) = align("align_items") {
        node.align_items = a;
    }
    if let Some(a) = align("align_self") {
        node.align_self = match a {
            AlignItems::FlexStart => AlignSelf::FlexStart,
            AlignItems::FlexEnd => AlignSelf::FlexEnd,
            AlignItems::Center => AlignSelf::Center,
            AlignItems::Baseline => AlignSelf::Baseline,
            _ => AlignSelf::Stretch,
        };
    }
    if let Some(j) = style.get("justify_content").and_then(Value::as_str) {
        node.justify_content = match j {
            "end" => JustifyContent::FlexEnd,
            "center" => JustifyContent::Center,
            "space_between" => JustifyContent::SpaceBetween,
            "space_around" => JustifyContent::SpaceAround,
            "space_evenly" => JustifyContent::SpaceEvenly,
            _ => JustifyContent::FlexStart,
        };
    }
    node
}

impl Workload for Frame {
    fn run(&mut self) -> f64 {
        self.frame += 1;
        let mut changed = HashSet::new();
        for (name, value) in (self.live)(self.frame) {
            if self.values.get(name) != Some(&value) {
                self.values.insert(name.to_owned(), value);
                changed.insert(name);
            }
        }
        let world = self.app.world_mut();
        // The host's side: new text where a value it shows changed, bars as wide as their value.
        for (bound, mut text) in self.texts.iter_mut(world) {
            if bound.holes.iter().any(|h| changed.contains(h.as_str())) {
                let new = int::fill(&bound.template, &self.values);
                if text.0 != new {
                    text.0 = new;
                }
            }
        }
        for (bar, mut node) in self.bars.iter_mut(world) {
            if changed.contains(bar.0.as_str()) {
                let fraction = self.values.get(&bar.0).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                node.width = Val::Percent(fraction * 100.0);
            }
        }
        self.app.update();
        let world = self.app.world();
        self.laid_out.iter(world).filter(|n| n.size.x > 0.0 || n.size.y > 0.0).count() as f64
    }
}

// ---- ui.text --------------------------------------------------------------------------------

/// bevy_text's pipeline with its contexts, as `Text2d`'s systems drive it, one text block at a time.
struct Text {
    fonts: Assets<Font>,
    images: Assets<Image>,
    font_cx: FontCx,
    layout_cx: LayoutCx,
    scale_cx: ScaleCx,
    pipeline: TextPipeline,
    atlases: FontAtlasSet,
    computed: ComputedTextBlock,
    info: TextLayoutInfo,
    sizes: Vec<TextFont>,
}

impl Text {
    fn new() -> Text {
        let mut world = World::new();
        world.init_resource::<FontCx>();
        let mut fonts = Assets::<Font>::default();
        let handle = fonts.add(Font::from_bytes(fixture::bytes(FONT)));
        world.insert_resource(fonts);
        world.run_system_once(load_font_assets_into_font_collection).expect("the font registers");
        let fonts = world.remove_resource::<Assets<Font>>().expect("fonts");
        let font_cx = world.remove_resource::<FontCx>().expect("font context");
        let sizes = TEXT_SIZES
            .iter()
            .map(|&px| TextFont {
                font: FontSource::Handle(handle.clone()),
                font_size: FontSize::Px(px),
                ..Default::default()
            })
            .collect();
        Text {
            fonts,
            images: Assets::default(),
            font_cx,
            layout_cx: LayoutCx::default(),
            scale_cx: ScaleCx::default(),
            pipeline: TextPipeline::default(),
            atlases: FontAtlasSet::default(),
            computed: ComputedTextBlock::default(),
            info: TextLayoutInfo::default(),
            sizes,
        }
    }
}

impl Workload for Text {
    fn run(&mut self) -> f64 {
        // Start from empty atlases, as integra's side does (their textures go with them).
        for atlas in self.atlases.values().flatten() {
            self.images.remove_untracked(atlas.texture.id());
        }
        self.atlases.clear();
        let color = TextColor::default().0;
        let mut glyphs = 0;
        for font in &self.sizes {
            for text in TEXT {
                let element = TextElement::Text {
                    text,
                    font,
                    color,
                    line_height: LineHeight::default(),
                    letter_spacing: LetterSpacing::default(),
                };
                self.pipeline
                    .update_buffer(
                        &self.fonts,
                        std::iter::once((Entity::PLACEHOLDER, 0, element)),
                        LineBreak::NoWrap,
                        Justify::Left,
                        TextBounds::UNBOUNDED,
                        1.0,
                        &mut self.computed,
                        &mut self.font_cx,
                        &mut self.layout_cx,
                        Vec2::new(SCREEN[0], SCREEN[1]),
                        RemSize::default(),
                    )
                    .expect("text shapes");
                self.pipeline
                    .update_text_layout_info(
                        &mut self.info,
                        &mut self.atlases,
                        &mut self.images,
                        &mut self.computed,
                        &mut self.scale_cx,
                        TextBounds::UNBOUNDED,
                        Justify::Left,
                        FontHinting::Disabled,
                    )
                    .expect("text rasterises");
                glyphs += self.info.glyphs.len();
            }
        }
        glyphs as f64
    }
}
