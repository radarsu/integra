# Crafts

Man-made things as data (`blood/craft`): what a smith, a joiner or a lacquerer makes, written as a JSON recipe and made into a game's model (GLB, maps and all) without a modelling program. A sword, a bow, a chest, a lantern.

What lives, or was carved free-hand, does not start here: it starts from a scan or a sculpt ([models](models.md)). Gear fitted to a body starts in a tool of its own, which has only its surfaces baked here (*A bake for another tool*, below).

```text
recipe.json ─► shapes (sheet, sweep, lathe, block, another thing) ─► skin: points, charts, wear, joints ─┐
          └─► surfaces (layers over photographs, noise, wear) ───────────────────────────────────────────┤
                      charts cut to the map and nested ─► every texel worked out at twice the size:      │
                      the light that reaches it traced, edges rounded, hollows found, layers laid on ◄───┘
                      ─► colour, normal, occlusion + roughness + metalness ─► GLB + the game's own recipe
```

```sh
integra-craft make RECIPE.json …                       # its models where the recipe says, under this folder
integra-craft make RECIPE.json --out DIR [--draft]     # the same under DIR instead, its maps beside them
integra-craft bake JOB.json                            # a surface another tool made
```

`integra-craft` (`blood build craft --release -o integra-craft`, in `blood/`) is a binary of its own, so that a tool never builds a game to bake a bowl. A full bake takes from a few seconds to a minute; `--draft` (half the size, a dozen rays) one or two seconds. A draft is to be looked at, so it is never written where a game reads.

## A recipe

```json
{
  "name": "tea-bowl",
  "note": "What it is, and what real thing it stands beside.",
  "size": 512,
  "stock": ["stock.json"],
  "lines": ["foot = 0.021"],
  "surfaces": { "glaze": { "color": "[0.03, 0.035, 0.03]", "roughness": "0.25 + 0.3 * wear" } },
  "shapes": [
    { "surface": "glaze", "lathe": { "sides": 40, "profile": [[0, 0.021], [0.006, 0.024], [0.03, 0.052], [0.062, 0.06, 1], [0.064, 0.057, 1]] } }
  ],
  "models": [{ "file": "data/props/tea-bowl.glb", "recipes": { "tea-bowl": { "name": "Tea bowl", "resolution": 0.01 } } }]
}
```

`size` is the side of its three maps in texels; `sharp` the angle past which an edge is sharp (50°). `bake` may set `occlusion` (how much of the shade is in the map, 0.6: the renderer adds its own), `reach` (how far away something may be and still not shade, metres), `round` (how far round an edge its rounding goes, 0.8 mm) and `near` (how far from an edge or a hollow a surface still knows of it, 4 mm).

`joints` are the model's bones, parents first (`{name, parent, at}`, `at` an expression); without any it has one, `root`. A chain or a grid of them is told once: `times` many, `j` which, and `{…}` in a name worked out for each (`{"name": "tail.{j + 1}", "parent": "tail.{j}", "times": 8, "at": "trail((j + 1) / 8)"}`).

`models` may write the thing more than once, placed otherwise (`axes`, `at`) on other joints: a quiver on a rack and one on a back share their maps' making. A model's own `lines` stand in for the recipe's of the same names: the same thing in another pose, in the same maps (a kite standing, `"flown = 0"`, and one flying, `"flown = 1"`). They may move its points, not make other ones, and the shade in the maps is the first pose's: keep `reach` under what moves. `two_sided` names the materials of a model that are seen from both sides, each of whose triangles the renderer then draws twice. `recipes` are the game's own of the model by name, each written beside the GLB with its `meshes` filled in: a lantern lit and unlit, a chest and (by the materials each has it `hide`) its lid, all of one GLB. A material one sets something of (a coat, a glow) keeps the colour it was baked with unless told another.

`like` names a recipe beside this one that it is another of: its shapes, joints, lines and surfaces are that one's. This one's own `lines` and `surfaces` stand in for those of the same names, its `shapes` are added, and it goes `without` those of the materials it names: a trunk bogged in a bank and the same trunk on a storehouse floor (`"like": "secret-chest.json", "without": ["chest-earth"], "lines": ["foot = 0"]`).

## Expressions

Everything that varies is an expression. A line is `name = expression` or `name(a, b) = expression`, each over those before it. Every value is three numbers (a colour in linear light, a point), and a plain number is the same three times over, so a mask multiplies a colour as it does a number.

| | |
| --- | --- |
| `+ - * /`, `[a, b, c]`, `[a, b]`, `v.x .y .z`, `pi` | |
| `abs floor fract sqrt sin cos exp min max` | `pow(a, b)`: 0 for a negative `a` |
| `mod(a, b)`, `from(v, edge)` | the rest, never negative; 1 from the edge on, else 0 |
| `mix(share, a, b)` | **the share comes first** |
| `remap(v, from, to, onto, to)`, `smooth(…)` | held inside; `smooth` eased. Onto 0..1 if left out |
| `ramp(v, place, value, place, value, …)` | a colour ramp, or a table of measurements |
| `curve(v, place, value, place, value, …)` | the same with a smooth line through them: an outline from a few measurements |
| `bell(v, at, wide)` | a round rise to 1 |
| `noise(scale, octaves, rough, at)` | 0..1; over `u, v` on a surface unless told where. Give a piece its own with `at` over `rand` |
| `cells(scale, at)` | what cracks, crazes or was hammered: `.x` how far from the nearest line between two cells (in cells, 0 on it), `.y` how far from its own cell's middle, `.z` that cell's own number, 0..1. `scale` may be `[x, y, z]`: longer cells one way |
| `image('map', scale, turn)`, `tone('map', scale, turn)` | a photograph laid by metres, `scale` times to a metre (or `[across, up]`), then turned (radians); `tone` how light it is within its own range, 0..1. Past those, how far along it starts, and where on it a texel is if not by its metres: `image('map', 6, 0, 0, [x, z])` |
| `light(c)`, `grade(c, hue, saturation, value)` | |

A map is a file beside the recipe, or one of two public-domain libraries' in the asset cache (`$INTEGRA_ASSET_CACHE`, else `~/.cache/integra-assets`): `ph:NAME/KIND` (Poly Haven) and `acg:NAME/KIND` (ambientCG), `KIND` one of `diff nor rough ao disp`, at 1k, or `…@2k`. The crafter fetches nothing: a game's build script does.

## Shapes

A shape is one of five forms, in metres, +y up:

- `lathe`: a profile `[height, radius, wear]` turned about +y, foot up; `sides`, `oval` `[along x, along z]`. A profile that goes back in is a bowl's inside. Or `{"over": "[height, radius, wear]", "steps": …}`, an expression over `t`: a gourd's `curve`, which the cord round it then follows too.
- `sweep`: a closed `section` `[a, b]` over `s`, told either way round, carried along `path` over `t`: `a` the way `up` points, `b` to its side. `steps`, `sides` (a count, or the very places), `caps` `[start, end]`. A path that ends where it began is a ring: its ends meet, uncapped.
- `sheet`: a point over `s` across and `t` along. It faces where `s` turned towards `t` points; `over` turns it, split into the same triangles, so what is seen from both sides (paper, cloth) is a sheet and its back a millimetre behind. `uv` where its photographs lie by its own lengths wrongly.
- `block`: `size` `[x, y, z]`, `chamfer`; `steps` where it bends.
- `thing`: another recipe's shapes, its surfaces with them (an arrow in a quiver).

Its expressions may name `s`, `t`, `i` (which copy), `n` (how many: `times`) and, once a point is made, `x y z`. In order: the form, `bend` (where a point goes instead: one that swaps two axes mirrors the thing and turns it inside out, so negate one), `turn` (degrees about x, y, z), `at`, `mirror`. `wear`, `rand` and `dust` are what the points carry for the surfaces. `fine` gives its part of the map more texels or fewer; `grain` lays its surface that many times smaller (a lath of a beam's wood). `cut` lays a long thing on the map in so many pieces; a chart longer than the map is cut whatever it says. `rides` shares points among joints: by a joint's name, how much of a point it carries; by the name of many told at once, as it is told, each its own share over `j` (`{"tail.{j}": "max(0, 1 - abs(8 * t - j))"}`). What is left rides the first joint. Copies that are `shared` lie on one place of the map, as finely told as one alone could be: links, rivets, fifty lashings. What differs between them is their form, not their wear. `material` puts a shape in a material of the model of its own, for a game to set apart (a lantern's paper, a lid). `apart` is how far a shape is moved while it is baked: a lid off its box, so neither carries the other's shade when it is opened.

Nothing here is a cylinder or a box unless it says so: a grip swells, a nail's head is off-centre, a board is a little out of true. That is a term or two in an expression, and it is most of what makes a thing look made by hand.

## Surfaces

A surface works out `color` (linear), `roughness`, `metalness` and `height` (metres it stands out of its form) a texel at a time, with `relief`: photographed normal maps laid over. Its lines may name, besides what a shape's points carry (`wear`, `rand`, `dust`):

- `u, v`: metres along it, `v` up a sweep or a lathe; `x, y, z`; `up`, how far it faces up;
- `occlusion`: the light that reaches it (1 all); `edge` and `hollow`: how much of either it is near, 0..1.

Those last three are what a photograph cannot know. Lacquer goes at edges, dirt stays in hollows, dust lies on what faces up: `rub = smooth(0.7 * edge + 0.5 * wear + 0.4 * noise(14, 6), 0.5, 0.9)` breaks a rubbed edge up where a plain mask would draw a line round it.

`round` shades a surface round however sharply its faces meet (cord, a rod of six sides, a ribbed bowl). A `stock` file holds surfaces things share.

## A bake for another tool

`integra-craft bake JOB.json` takes a surface as arrays (`JOB.bin`), with its materials as surfaces and, if it has one, a detailed surface to take its form from (`high`, looked for within `cage` metres), and gives back the maps, where each corner lies on them and which way it faces. `blood/craft/job.blood` says how both files are laid out.

## Judged how

By its pictures, beside the thing it is after and beside the model it replaces: `integra model turnaround` on the game's recipe. A recipe that reads well may still draw a toy.
