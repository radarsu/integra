//! `integra ui render`: lay out an integra-ui document with values, draw it into a PNG on the CPU
//! ([`integra_ui::raster`], the renderer's UI shader in software: no GPU is touched), and report
//! where every node landed and what is wrong with it.
//!
//! Values come from `--values`, or from the game itself (`Presenter::ui_values`) for a player who just
//! joined a fresh world, live or in the game's scripted preview, with `--patch` laid over them (one
//! state of one part of the HUD, the rest as the game has it); pictures the game draws itself
//! (`Presenter::ui_images`: a minimap) from that world too.

use std::path::{Path, PathBuf};

use integra_kernel::{ActorId, Event, Game, Partition, Presenter, TickInput};
use integra_math::color::hex_linear;
use integra_ui::{Ui, Values, raster};
use serde_json::{Value, json};

use crate::model;

pub struct RenderArgs {
    pub doc: PathBuf,
    pub out: Option<PathBuf>,
    /// CSS pixels.
    pub width: u32,
    pub height: u32,
    /// Pixels of the PNG to a CSS pixel.
    pub density: f32,
    /// A JSON file or inline JSON object of values.
    pub values: Option<String>,
    /// The game's scripted preview at this many seconds.
    pub preview: Option<f32>,
    /// A JSON file or inline JSON object laid over the game's own values, object by object.
    pub patch: Option<String>,
    /// `#rrggbb`, sRGB.
    pub background: String,
    /// Seconds of frames run before the one drawn, so eased and trailing values settle.
    pub settle: f32,
}

const ACTOR: ActorId = ActorId(1);
/// The most seconds `--settle` runs.
const MOST_SETTLED: f32 = 600.0;

pub fn render<P: Presenter>(args: RenderArgs) -> Result<Value, String> {
    let doc = args.doc.to_string_lossy().replace('\\', "/");
    let mut ui = Ui::load(&doc, &|path| std::fs::read(path).ok()).map_err(|e| e.to_string())?;
    if let Some(src) = ui.missing_icons().next() {
        return Err(format!("{doc}: icon {src} not found"));
    }
    if args.settle.is_nan() || args.settle > MOST_SETTLED {
        return Err(format!("--settle: at most {MOST_SETTLED} seconds"));
    }
    // Linear, as `raster::draw` takes it.
    let background = hex_linear(&args.background).map_err(|e| format!("background {:?}: {e}", args.background))?;

    // A world with one player who just joined, for the game's own values.
    let mut partition: Partition<P::Game> = Partition::new(1);
    let mut join = TickInput::new(partition.tick());
    join.events.push(Event::join(ACTOR));
    partition.step(&join);
    for _ in 0..<P::Game as Game>::TICK_HZ {
        partition.step(&TickInput::new(partition.tick()));
    }

    let read = |source: &String, what: &str| -> Result<Value, String> {
        let text = if Path::new(source).is_file() {
            std::fs::read_to_string(source).map_err(|e| format!("{source}: {e}"))?
        } else {
            source.clone()
        };
        serde_json::from_str(&text).map_err(|e| format!("{what}: {e}"))
    };
    let fixed = match &args.values {
        Some(source) => Some(Values::from_json(&read(source, "values")?)?),
        None => None,
    };
    let patch = args.patch.as_ref().map(|source| read(source, "patch")).transpose()?;
    let values_at = |t: f32| -> Result<Values, String> {
        match &fixed {
            Some(values) => Ok(values.clone()),
            None => match P::ui_values(partition.world(), ACTOR, args.preview.map(|p| p + t)) {
                Value::Null => Ok(Values::new()),
                mut json => {
                    if let Some(patch) = &patch {
                        lay_over(&mut json, patch);
                    }
                    Values::from_json(&json)
                }
            },
        }
    };
    for image in P::ui_images(partition.world(), ACTOR) {
        ui.set_image(&image.name, image.width, image.height, &image.rgba);
    }
    let [width, height] = [args.width, args.height].map(|side| (side as f32 * args.density).round() as u32);
    let (w, h) = (width as f32, height as f32);
    ui.set_density(args.density);
    let dt = 1.0 / 60.0;
    let frames = (args.settle / dt).round() as i32;
    for i in -frames..0 {
        ui.frame(w, h, &values_at(i as f32 * dt)?, dt);
    }
    let values = values_at(0.0)?;

    let paint = ui.frame(w, h, &values, dt);
    let pixels = raster::draw(&paint, width, height, background);
    let out = args.out.unwrap_or_else(|| args.doc.with_extension("png"));
    model::write_png(&out, width, height, &pixels)?;
    let report = ui.report();
    let smallest = ui.texts().into_iter().min_by(|a, b| a.size.total_cmp(&b.size));
    Ok(json!({
        "ok": report.warnings.is_empty(),
        "out": out.display().to_string(),
        "smallest_text": smallest.map(|text| json!({
            "node": text.node,
            "text": text.text,
            "css_px": text.size / args.density,
        })),
        "report": report,
    }))
}

/// `over` on top of `into`: objects key by key, anything else replaced.
fn lay_over(into: &mut Value, over: &Value) {
    match (into, over) {
        (Value::Object(into), Value::Object(over)) => {
            for (key, value) in over {
                lay_over(into.entry(key.clone()).or_insert(Value::Null), value);
            }
        }
        (into, over) => *into = over.clone(),
    }
}
