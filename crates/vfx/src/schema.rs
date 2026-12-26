//! The JSON Schema of an effect file ([`schema`]), for whoever writes one with a tool that reads
//! schemas (an editor, an agent's structured output, a validator). Made from the format's own
//! types ([`crate::format`]: their fields, their doc comments as descriptions), with the forms
//! read by hand written by hand here; a test holds the two together, so the schema cannot say a
//! field the format does not read, nor leave one out.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde_json::{Map, Value, json};

use crate::color::{Color, Gradient};
use crate::curve::{Curve, EASES, Range};
use crate::eval::Quality;
use crate::format::*;

impl JsonSchema for Curve {
    fn schema_name() -> Cow<'static, str> {
        "Curve".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A value over 0..1 (a particle's life, a layer's window, a ribbon from head to tail): one number; a list of numbers evenly spaced from 0 to 1; keys at times; or an easing from one value to another. Linear between keys, held past the ends.",
            "anyOf": [
                { "type": "number" },
                { "type": "array", "items": { "type": "number" }, "minItems": 1 },
                {
                    "type": "object",
                    "properties": {
                        "keys": {
                            "description": "[t, value] pairs, in order of t (0..1).",
                            "type": "array",
                            "minItems": 1,
                            "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }
                        }
                    },
                    "required": ["keys"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "properties": {
                        "ease": { "description": "linear; smooth (slow at both ends); in_* (slow, then fast), out_* (fast, then slow), in_out_* of quad, cubic, expo.", "enum": EASES },
                        "from": { "type": "number" },
                        "to": { "type": "number" }
                    },
                    "required": ["ease", "from", "to"],
                    "additionalProperties": false
                }
            ]
        })
    }
}

impl JsonSchema for Range {
    fn schema_name() -> Cow<'static, str> {
        "Range".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A value picked once for each particle: one number, or [least, most].",
            "anyOf": [
                { "type": "number" },
                { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }
            ]
        })
    }
}

impl JsonSchema for Color {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Linear RGB light (HDR: above 1 is brighter than white): [r, g, b]; \"#rrggbb\" or \"#rgb\" (sRGB, as a colour picker shows it); or \"<kelvin>K\" (a black body's colour at that temperature: \"1800K\" an ember, \"6500K\" white). A string may end in *<gain>: \"2200K*4\".",
            "anyOf": [
                { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                { "type": "string", "pattern": "^\\s*(#[0-9a-fA-F]{3}|#[0-9a-fA-F]{6}|[0-9.]+\\s*[Kk])\\s*(\\*\\s*[0-9.]+\\s*)?$" }
            ]
        })
    }
}

/// An input's colour as a file names it: `"$name"`, with a gain (`"$tint*3"`).
fn input_colour() -> Value {
    json!({
        "type": "string",
        "pattern": "^\\s*\\$[A-Za-z_][A-Za-z0-9_]*\\s*(\\*\\s*[0-9.]+\\s*)?$",
        "description": "A colour input's colour (the effect's `inputs`: what its player hands over as it plays, else its default), with a gain: \"$tint\", \"$tint*3\"."
    })
}

impl JsonSchema for crate::color::PaintFile {
    fn schema_name() -> Cow<'static, str> {
        "Paint".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let color = generator.subschema_for::<Color>();
        json_schema!({
            "description": "A colour, or a colour input's (\"$tint\", \"$tint*3\": what the effect's player hands over as it plays).",
            "anyOf": [color, input_colour()]
        })
    }
}

impl JsonSchema for AmountFile {
    fn schema_name() -> Cow<'static, str> {
        "Amount".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A number, or \"=expression\" naming the effect's number inputs, worked out as each instance plays (\"=24 * progress\").",
            "anyOf": [{ "type": "number" }, { "type": "string", "pattern": "^=" }]
        })
    }
}

impl JsonSchema for Gradient {
    fn schema_name() -> Cow<'static, str> {
        "Gradient".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let color = generator.subschema_for::<crate::color::PaintFile>();
        json_schema!({
            "description": "A colour over 0..1 (a particle's life): one colour; a list of colours evenly spaced from 0 to 1; or keys at times. Linear between keys, held past the ends. A colour among them may be a colour input's (\"$tint\").",
            "anyOf": [
                color,
                { "type": "array", "items": color, "minItems": 1 },
                {
                    "type": "object",
                    "properties": {
                        "keys": {
                            "description": "[t, colour] pairs, in order of t (0..1).",
                            "type": "array",
                            "minItems": 1,
                            "items": { "type": "array", "prefixItems": [{ "type": "number" }, color], "minItems": 2, "maxItems": 2 }
                        }
                    },
                    "required": ["keys"],
                    "additionalProperties": false
                }
            ]
        })
    }
}

impl JsonSchema for Roles {
    fn schema_name() -> Cow<'static, str> {
        "Roles".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let role = generator.subschema_for::<Role>();
        let weight = json!({ "type": "number", "minimum": 0 });
        json_schema!({
            "description": "What a layer is for, so what a lower quality may leave out: one role, or shares of several as weights ({ \"gameplay\": 1, \"identity\": 2, \"cosmetic\": 6 }). An emitter spawns the shares of the roles a quality draws and thins them to what those roles keep; a layer drawn whole or not at all (ribbon, mesh, light, fog, volume, decal) is its highest role's.",
            "anyOf": [
                role,
                {
                    "type": "object",
                    "properties": { "gameplay": weight, "identity": weight, "cosmetic": weight },
                    "minProperties": 1,
                    "additionalProperties": false
                }
            ]
        })
    }
}

impl JsonSchema for FramesFile {
    fn schema_name() -> Cow<'static, str> {
        "Frames".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "anyOf": [{ "const": "life" }, { "type": "number" }] })
    }
}

/// A formula over the effect's number inputs.
fn formula() -> Value {
    json!({ "type": "string", "pattern": "^=", "description": "\"=expression\" naming the effect's number inputs, worked out as each instance plays." })
}

/// The fields every layer has, as properties (a kind's own of the same name is put over them: a
/// mesh's and a volume's `scale`, a light's `intensity`).
fn common(generator: &mut SchemaGenerator) -> Map<String, Value> {
    let roles = generator.subschema_for::<Roles>().to_value();
    let quality = generator.subschema_for::<Quality>().to_value();
    let described = |schema: Value, description: &str| {
        let mut schema = match schema {
            // A reference keeps its own description: said beside it.
            Value::Object(fields) if fields.contains_key("$ref") => json!({ "allOf": [fields] }),
            other => other,
        };
        schema["description"] = Value::from(description);
        schema
    };
    let fields = [
        ("name", described(json!({ "type": "string" }), "What it is called in errors, reports and lint.")),
        ("role", described(roles, "What it is for: what a lower quality may leave out. Absent: identity.")),
        ("start", described(json!({ "type": "number", "minimum": 0 }), "When its window opens, seconds into the effect.")),
        (
            "end",
            described(
                json!({ "type": "number" }),
                "When its window closes (emitters stop spawning; what they spawned lives on). Absent: the effect's end.",
            ),
        ),
        (
            "period",
            described(
                json!({ "type": "number", "exclusiveMinimum": 0 }),
                "Seconds its window's curves run over, again and again, instead of once over the window: how a layer that never ends (an aura's) moves. Write the curves to end where they begin. Absent: once over its window; a window that never ends reads them at 0. Not a `sprites` layer's.",
            ),
        ),
        (
            "offset",
            described(
                json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }),
                "Where it is from the effect's origin, metres in the effect's frame: x right, y up, z forward. A place, not a size: an instance's scale and a `use`'s fitting move it, the layer's own `scale` does not.",
            ),
        ),
        (
            "scale",
            described(
                json!({ "anyOf": [{ "type": "number", "exclusiveMinimum": 0 }, formula()] }),
                "Its size, a multiple, for this layer alone: every length of it (sizes, radii, widths, lengths, wavelengths, speeds, its wander, `soft`, how far a ribbon's material is drawn out, how far a distortion bends). Not times and rates, not `gravity`, and not how much of it there is (that is `intensity`). A mesh's and a volume's `scale` is a curve over its window instead. Or \"=expression\" naming the effect's number inputs, worked out as it plays (for a mesh or a volume, in place of its curve).",
            ),
        ),
        (
            "intensity",
            described(
                json!({ "anyOf": [{ "type": "number", "minimum": 0 }, formula()] }),
                "Its brightness and how much of it there is, a multiple. A light's `intensity` is a curve over its window instead. Or \"=expression\" naming the effect's number inputs, worked out as it plays (\"=0.4 + 0.6 * progress\"; for a light, in place of its curve).",
            ),
        ),
        ("at_least", described(quality.clone(), "Drawn at this quality and finer.")),
        ("below", described(quality, "Drawn only at qualities coarser than this.")),
        (
            "without",
            described(
                json!({ "enum": Without::ALL.map(Without::name) }),
                "Drawn only where the renderer does not draw this: the stand-in for a `volume` layer (`volumes`), a `fog` layer (`fog`), what a simulated layer draws (`simulation`: what its events spawn, where nothing simulates), or a `decal` layer (`decals`: where the renderer draws no decals).",
            ),
        ),
    ];
    fields.into_iter().map(|(name, schema)| (name.to_string(), schema)).collect()
}

/// A layer of `kind`: the common fields and its kind's own (`T`'s) as one object.
fn layer<T: JsonSchema>(kind: &str, generator: &mut SchemaGenerator) -> Value {
    let own = T::json_schema(generator).to_value();
    let mut properties = common(generator);
    properties.insert("kind".into(), json!({ "const": kind }));
    for (name, schema) in own["properties"].as_object().into_iter().flatten() {
        // A kind's own `intensity` or `scale` curve may be a formula over its inputs, as the
        // common ones may.
        let schema = if name == "intensity" || name == "scale" {
            let mut curve = schema.clone();
            let description = curve.as_object_mut().and_then(|c| c.remove("description")).unwrap_or_default();
            let said = format!("{} Or \"=expression\" naming the effect's number inputs, worked out as it plays, in place of the curve.", description.as_str().unwrap_or_default());
            json!({ "anyOf": [curve, formula()], "description": said.trim() })
        } else {
            schema.clone()
        };
        properties.insert(name.clone(), schema);
    }
    let mut required = vec![Value::from("kind")];
    required.extend(own["required"].as_array().into_iter().flatten().cloned());
    json!({
        "title": format!("{kind} layer"),
        "description": own["description"],
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// A `use` layer: another effect's layers put here.
fn use_layer(generator: &mut SchemaGenerator) -> Value {
    let role = generator.subschema_for::<Role>().to_value();
    let roles = generator.subschema_for::<Roles>().to_value();
    let quality = generator.subschema_for::<Quality>().to_value();
    let simulate = generator.subschema_for::<crate::sim::SimulateFile>().to_value();
    let number = json!({ "type": "number" });
    json!({
        "title": "use layer",
        "description": "Another effect's layers put here in this layer's place: named \"<name>/<layer>\", started at `start`, moved by `offset`, fitted to this effect's `size` (or to `size` metres, or `scale` times as authored: every length and place of it, as if it were played that many times as big), its params set by `with`. A used effect may use others.",
        "type": "object",
        "properties": {
            "use": { "type": "string", "description": "The effect used, by name (any effect file; those made for it are marked `\"part\": true`)." },
            "with": { "type": "object", "description": "Its params set: name to value, worked out in this effect's scope (so `\"$mine\"` and `\"=size * 2\"` are this effect's)." },
            "name": { "type": "string", "description": "What its layers are named under. Absent: the used effect's name." },
            "start": { "type": "number", "description": "Seconds its layers' windows are moved by." },
            "end": { "type": "number", "description": "No window of it runs past this, seconds into this effect." },
            "offset": { "type": "array", "items": number, "minItems": 3, "maxItems": 3, "description": "Where its origin is from this effect's, metres in this effect's frame." },
            "size": { "type": "number", "exclusiveMinimum": 0, "description": "The size it is fitted to, metres. Absent: this effect's `size`. Not with `scale`." },
            "scale": { "type": "number", "exclusiveMinimum": 0, "description": "How many times its authored size it is, instead of fitting it. Not with `size`." },
            "intensity": { "type": "number", "minimum": 0, "description": "Its brightness, a multiple." },
            "role": { "allOf": [role], "description": "The highest role its layers may have: what is above becomes this (`cosmetic` demotes everything in it). Not those `roles` names." },
            "roles": { "type": "object", "additionalProperties": roles, "description": "What layers of the used effect are for here, whatever they are there: a layer's name in the used effect (or the name of a `use` of its own, for every layer that brought) to a role or shares. How a variant built on a part says which of its layers the player must see (`{ \"core\": \"gameplay\" }`)." },
            "at_least": { "allOf": [quality], "description": "Drawn at this quality and finer (and only where its own layers say)." },
            "below": { "allOf": [quality], "description": "Drawn only at qualities coarser than this." },
            "without": { "enum": Without::ALL.map(Without::name), "description": "Drawn only where the renderer does not draw volumes (`volumes`), fog (`fog`), simulations (`simulation`) or decals (`decals`)." },
            "simulate": { "type": "object", "additionalProperties": simulate, "description": "Layers of the used effect simulated here: a sprite layer's name in the used effect (or a `use` of its own's, for every layer that brought) to its `simulate`, whose events name layers as this effect names them. How an existing spark shower becomes bouncing sparks in one line." }
        },
        "required": ["use"],
        "additionalProperties": false,
    })
}

/// The JSON Schema (2020-12) of an effect file, `data/vfx/effects/<name>.json`, as it is
/// written: its params and `use` layers included.
pub fn schema() -> Value {
    let mut generator = SchemaGenerator::default();
    let beat = generator.subschema_for::<BeatFile>();
    let layers = vec![
        layer::<EmitterFile>("sprites", &mut generator),
        layer::<RibbonFile>("ribbon", &mut generator),
        layer::<MeshFile>("mesh", &mut generator),
        layer::<LightFile>("light", &mut generator),
        layer::<FogFile>("fog", &mut generator),
        layer::<VolumeFile>("volume", &mut generator),
        layer::<crate::debris::DebrisFile>("debris", &mut generator),
        layer::<DecalFile>("decal", &mut generator),
        use_layer(&mut generator),
    ];
    let definitions = generator.take_definitions(true);
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Effect file",
        "description": "One effect: layers over its life, each a window, a role and one kind of thing to draw. Anywhere in `duration`, `size` and `layers`, any value may instead be the string \"$name\" (that param's value whole: a number, a name, a colour, a curve, a list) and any number the string \"=expression\" (arithmetic over the effect's numeric params, its own `size` and `duration`, and pi: + - * / ^, brackets, min max clamp mix pow sqrt abs floor ceil round, sin and cos in degrees; a whole result is an integer). This schema describes the file with those worked out.",
        "type": "object",
        "properties": {
            "about": { "type": "string", "description": "What it is and what it must look like, for whoever reads the file." },
            "duration": { "type": "number", "exclusiveMinimum": 0, "description": "How long it plays, seconds. Absent: as long as whoever plays it keeps it (an aura)." },
            "size": { "type": "number", "exclusiveMinimum": 0, "description": "The size it is authored at, metres (a shot's half width, a burst's reach): whoever plays it scales it by the size it plays it for over this. Absent: 1." },
            "part": { "type": "boolean", "description": "Made to be used by other effects (`use`): listed as a part in the catalogue. Otherwise an effect like any other." },
            "hides": { "type": "boolean", "description": "Meant to hide whoever stands in it: a smoke grenade, a veil, what a body goes up in. `preview` finds fault with any other effect that covers a fighter for longer than a flash (`covers-body`)." },
            "params": {
                "type": "object",
                "description": "What a `use` of it may set by `with`: name to default, or to { \"default\": value, \"about\": \"what it is for\" }.",
                "additionalProperties": {
                    "anyOf": [
                        { "type": "object", "properties": { "default": true, "about": { "type": "string" } }, "required": ["default"], "additionalProperties": false },
                        true
                    ]
                }
            },
            "inputs": {
                "type": "object",
                "description": "What its player may hand over as it plays (at most 8, its parts' among them): name to default (a number or a colour), or to { \"default\": value, \"about\": \"what it is for\", \"range\": [least, most] (a number's: what its cost is held to; absent, 0 to 1 and its default) }. A colour input is named where a colour is written (\"$tint\", \"$tint*3\": a sprite's `color` over its life, a trail's, a ribbon's, a mesh's, a light's); a number input in an \"=expression\" written for a layer's `intensity` or `scale` or an emitter's `spawn.rate`, worked out as each instance plays.",
                "propertyNames": { "pattern": "^[A-Za-z_][A-Za-z0-9_]*$" },
                "additionalProperties": {
                    "anyOf": [
                        { "type": "number" },
                        { "$ref": "#/$defs/Color" },
                        {
                            "type": "object",
                            "properties": {
                                "default": true,
                                "about": { "type": "string" },
                                "range": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 }
                            },
                            "required": ["default"],
                            "additionalProperties": false
                        }
                    ]
                }
            },
            "layers": { "type": "array", "items": { "oneOf": layers } },
            "beats": {
                "type": "array",
                "items": beat,
                "description": "Its visual target over time: each beat names what must dominate the picture (`lead`) over what (`over`, absent: every other layer) through a window. `integra vfx preview` measures each at every quality and over both backdrops, and a beat that loses is a finding with its moment, camera, numbers and a cropped frame. Not taken on by an effect that uses this one."
            },
            "low": {
                "type": "array",
                "items": { "type": "string" },
                "description": "What must still be seen at `low`: layers, or `use`s for every layer each brought, by name as `explain` lists them. `lint` warns of one `low` draws nothing of; `preview` of one drawn there that shows at no moment."
            },
            "reference": {
                "type": "string",
                "description": "The clip or picture it was matched against: a path, relative to the library's folder (`data/vfx/`) or absolute. `preview` puts a picture (PNG, JPEG) on every sheet unless `--reference` names others, and names a clip in its report."
            }
        },
        "required": ["layers"],
        "additionalProperties": false,
        "$defs": definitions,
    })
}

/// Whether an effect file fits `schema` (this module's [`schema()`], made once by the caller): as
/// written, or as a library works it out ([`crate::Effect::flat`]). It may hold only the fields the
/// schema names, and each of its layers only the fields its kind's schema names and all that kind
/// requires. `Err` says the first that does not.
pub fn fits_schema(schema: &Value, file: &Value) -> Result<(), String> {
    let root = file.as_object().ok_or("an effect file is a JSON object")?;
    if let Some(field) = root.keys().find(|field| schema["properties"].get(field.as_str()).is_none()) {
        return Err(format!("`{field}` is not a field the schema names"));
    }
    let described =
        schema["properties"]["layers"]["items"]["oneOf"].as_array().ok_or("the schema describes no layers")?;
    for layer in file["layers"].as_array().ok_or("no `layers`")? {
        let kind = match layer.get("use") {
            Some(_) => "use",
            None => layer["kind"].as_str().ok_or("a layer names no `kind` and `use`s nothing")?,
        };
        let title = format!("{kind} layer");
        let own =
            described.iter().find(|d| d["title"] == title).ok_or_else(|| format!("the schema has no {kind} layer"))?;
        let name = layer["name"].as_str().or(layer["use"].as_str()).unwrap_or(kind);
        let fields = layer.as_object().ok_or_else(|| format!("layer `{name}` is not a JSON object"))?;
        if let Some(field) = fields.keys().find(|field| own["properties"].get(field.as_str()).is_none()) {
            return Err(format!("layer `{name}`: `{field}` of a {kind} layer is not in the schema"));
        }
        let required = own["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
        if let Some(missing) = required.into_iter().find(|field| !fields.contains_key(*field)) {
            return Err(format!("layer `{name}`: a {kind} layer has no `{missing}`, which the schema requires"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;
    use crate::expand::{EFFECT_FIELDS, USE_FIELDS};

    /// The fields `serde` reads into `T`, as its "unknown field" error lists them.
    fn fields<T: DeserializeOwned>() -> BTreeSet<String> {
        let error = match serde_json::from_value::<T>(json!({ "no such field": 0 })) {
            Ok(_) => panic!("a field named `no such field` was read"),
            Err(error) => error.to_string(),
        };
        let (_, expected) = error.split_once("expected").unwrap_or_else(|| panic!("{error}"));
        expected.split('`').skip(1).step_by(2).map(str::to_string).collect()
    }

    fn names<'a>(names: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
        names.into_iter().map(str::to_string).collect()
    }

    fn properties(schema: &Value) -> BTreeSet<String> {
        schema["properties"].as_object().unwrap_or_else(|| panic!("no properties: {schema}")).keys().cloned().collect()
    }

    /// The schema of the layers of `kind` (or of a `use`).
    fn variant<'a>(schema: &'a Value, kind: &str) -> &'a Value {
        let layers = schema["properties"]["layers"]["items"]["oneOf"].as_array().unwrap();
        layers.iter().find(|l| l["title"] == format!("{kind} layer")).unwrap_or_else(|| panic!("no {kind} layer"))
    }

    #[test]
    fn the_schema_names_the_fields_the_format_reads_and_no_others() {
        let schema = schema();
        assert_eq!(properties(&schema), names(EFFECT_FIELDS));
        assert_eq!(properties(variant(&schema, "use")), names(USE_FIELDS));
        let with_common = |own: BTreeSet<String>| own.into_iter().chain(names(COMMON_FIELDS)).collect::<BTreeSet<_>>();
        assert_eq!(properties(variant(&schema, "sprites")), with_common(fields::<EmitterFile>()));
        assert_eq!(properties(variant(&schema, "ribbon")), with_common(fields::<RibbonFile>()));
        assert_eq!(properties(variant(&schema, "mesh")), with_common(fields::<MeshFile>()));
        assert_eq!(properties(variant(&schema, "light")), with_common(fields::<LightFile>()));
        assert_eq!(properties(variant(&schema, "fog")), with_common(fields::<FogFile>()));
        assert_eq!(properties(variant(&schema, "volume")), with_common(fields::<VolumeFile>()));
        assert_eq!(properties(variant(&schema, "debris")), with_common(fields::<crate::debris::DebrisFile>()));
        assert_eq!(properties(variant(&schema, "decal")), with_common(fields::<DecalFile>()));
        let defined = |name: &str| properties(&schema["$defs"][name]);
        assert_eq!(defined("SpawnFile"), fields::<SpawnFile>());
        assert_eq!(defined("ShapeFile"), fields::<ShapeFile>());
        assert_eq!(defined("VelocityFile"), fields::<VelocityFile>());
        assert_eq!(defined("TrailFile"), fields::<TrailFile>());
        assert_eq!(defined("MaterialFile"), fields::<MaterialFile>());
        assert_eq!(defined("SecondFile"), fields::<SecondFile>());
        assert_eq!(defined("VolumeNoiseFile"), fields::<VolumeNoiseFile>());
        // Every kind the format reads has its layer, and the common fields are each described.
        for kind in KINDS {
            let layer = variant(&schema, kind);
            assert_eq!(layer["properties"]["kind"]["const"], kind);
            assert!(layer["description"].as_str().is_some_and(|d| !d.is_empty()), "{kind} is not described");
            for field in COMMON_FIELDS.iter().filter(|f| **f != "kind") {
                assert!(layer["properties"][field]["description"].is_string(), "{kind}.{field} is not described");
            }
        }
        // A kind's own curve stands where the common number would; either may be a formula.
        assert!(variant(&schema, "mesh")["properties"]["scale"]["anyOf"][0]["$ref"].as_str().is_some_and(|r| r.ends_with("/Curve")));
        assert!(variant(&schema, "light")["properties"]["intensity"]["anyOf"][0]["$ref"].as_str().is_some_and(|r| r.ends_with("/Curve")));
        assert_eq!(variant(&schema, "sprites")["properties"]["scale"]["anyOf"][0]["type"], "number");
        assert_eq!(variant(&schema, "light")["properties"]["intensity"]["anyOf"][1]["pattern"], "^=");
    }

    const RAMPS: &str = r#"{ "fire": [[0.0, [0, 0, 0]], [0.5, [2.0, 0.6, 0.1]], [1.0, [6, 5, 4]]] }"#;
    const BOOK: &str = r#"{ "kind": "flipbook", "cols": 8, "rows": 8, "frames": 64, "fps": 30, "loop": true,
      "layers": ["fire_loop.a.png", "fire_loop.b.png"] }"#;
    const NOISE: &str =
        r#"{ "kind": "mask", "tile": true, "channels": ["fbm", "cells", "streaks", "fine"], "layers": ["noise.png"] }"#;
    const ROCK: &str = r#"{ "scan": "rock.glb", "size": [1.0, 0.5, 0.8], "centre": [0.0, 0.25, 0.0], "radius": 0.6, "triangles": [400, 120] }"#;

    /// A few effect files, every kind of layer among them, a part with params and effects that use
    /// it.
    const EFFECTS: [(&str, &str); 5] = [
        (
            "fireball",
            r#"{ "about": "A fireball", "duration": 2.0, "layers": [
              { "name": "core", "role": "gameplay", "kind": "sprites", "book": "fire_loop", "ramp": "fire",
                "spawn": { "burst": 3 }, "life": 2.0, "size": 0.5, "glow": 3.0, "frames": 30 },
              { "name": "wake", "kind": "ribbon", "length": 0.4, "width": [0.6, 0.0],
                "material": { "texture": "noise", "channel": "streaks", "scroll": [-2, 0], "ramp": "fire", "intensity": 3 } },
              { "name": "shell", "kind": "mesh", "shape": "sphere", "scale": [0.8, 1.0],
                "material": { "texture": "noise", "channel": "fbm", "ramp": "fire", "rim": 2, "one_sided": true } },
              { "name": "light", "role": "gameplay", "kind": "light", "color": [1, 0.5, 0.2], "intensity": [6, 2], "radius": 8 } ] }"#,
        ),
        (
            "shower",
            r##"{ "about": "A part: sparks.", "part": true, "duration": 0.5, "size": 2,
              "params": { "count": { "default": 10, "about": "how many sparks" }, "color": "#ff8000", "glow": [4, 0] },
              "layers": [
              { "name": "sparks", "role": { "gameplay": 1, "cosmetic": 3 }, "kind": "sprites", "sprite": "spark", "end": 0.1,
                "offset": [0, 1, 0], "spawn": { "burst": "=count * 2" }, "life": 1, "size": "=size / 20", "color": "$color",
                "glow": "$glow", "velocity": { "speed": [1, "=duration * 4"] } } ] }"##,
        ),
        (
            "host",
            r#"{ "duration": 2, "size": 6, "params": { "heat": 2 }, "layers": [
              { "use": "shower", "with": { "count": "=heat * 3", "color": "2000K" }, "start": 0.5, "offset": [1, 0, 0] },
              { "use": "shower", "name": "late", "start": 1.8, "scale": 0.5, "role": "cosmetic", "at_least": "medium" },
              { "name": "smoke", "role": "gameplay", "kind": "volume", "shape": "ball", "offset": [0, 1, 0], "dimensions": [2, 1, 2],
                "density": [0.5, 1.5], "ramp": "fire", "glow": [2, 0] },
              { "name": "haze", "kind": "fog", "offset": [0, 1, 2], "radius": [2.0, 5.0], "density": [0.0, 0.8, 0.0] } ] }"#,
        ),
        (
            "burn",
            r#"{ "duration": 4, "size": 2, "layers": [
              { "name": "scorch", "kind": "decal", "mark": "scorch", "start": 0.1, "radius": 1.5,
                "opacity": [0, 1, 1, 0], "glow": [3, 0], "glow_color": [1, 0.3, 0.05] } ] }"#,
        ),
        (
            "rubble",
            r#"{ "duration": 4, "layers": [
              { "name": "rocks", "role": { "gameplay": 1, "cosmetic": 3 }, "kind": "debris", "pieces": ["rock"],
                "spawn": { "burst": 24 }, "life": 3.5, "size": [0.1, 0.25], "shape": { "kind": "disc", "radius": 0.4 },
                "velocity": { "speed": [3, 6], "direction": "up", "spread": 50 }, "fade": 0.5 } ] }"#,
        ),
    ];

    /// Every layer of each effect file, as written and as worked out, has only fields its kind's
    /// schema names, and all it requires: the schema fits the files the format reads. A game holds
    /// its own effect files to it the same way, with [`fits_schema`].
    #[test]
    fn every_effect_file_fits_the_schema_as_written_and_as_worked_out() {
        let library = crate::Library::parse(&crate::Sources {
            textures: vec![("fire_loop", BOOK.as_bytes()), ("noise", NOISE.as_bytes())],
            ramps: RAMPS.as_bytes(),
            effects: EFFECTS.iter().map(|(name, text)| (*name, text.as_bytes())).collect(),
            debris: vec![("rock", ROCK.as_bytes())],
        })
        .unwrap();
        let schema = schema();
        let kinds: BTreeSet<_> = EFFECTS
            .iter()
            .flat_map(|(_, text)| serde_json::from_str::<Value>(text).unwrap()["layers"].as_array().unwrap().clone())
            .filter_map(|layer| layer["kind"].as_str().map(str::to_string))
            .collect();
        assert_eq!(kinds, names(KINDS), "every kind of layer is among the files");
        for (name, text) in EFFECTS {
            fits_schema(&schema, &serde_json::from_str(text).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let flat = &library.effect(library.id(name).unwrap()).flat;
            fits_schema(&schema, flat).unwrap_or_else(|e| panic!("{name}, worked out: {e}"));
        }
    }

    #[test]
    fn a_field_the_schema_does_not_name_or_one_it_requires_and_is_missing_does_not_fit() {
        let schema = schema();
        let fits = |file: Value| fits_schema(&schema, &file);
        assert_eq!(fits(json!({ "layers": [{ "kind": "light", "intensity": 1, "radius": 1 }] })), Ok(()));
        let unknown =
            fits(json!({ "layers": [{ "name": "lamp", "kind": "light", "intensity": 1, "radius": 1, "glwo": 1 }] }));
        assert!(unknown.unwrap_err().contains("layer `lamp`: `glwo` of a light layer"));
        assert!(fits(json!({ "layers": [], "durration": 1 })).unwrap_err().contains("`durration`"));
        assert!(fits(json!({ "layers": [{ "rate": 1 }] })).is_err(), "a layer of no kind");
        let without = fits(json!({ "layers": [{ "name": "ring", "kind": "mesh" }] }));
        assert!(without.as_ref().is_err_and(|e| e.contains("layer `ring`: a mesh layer has no")), "{without:?}");
    }
}
