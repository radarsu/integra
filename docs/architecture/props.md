# Props as data

Prop recipes (`crates/props`, JSON): plants and rocks a seed generates as meshes at four levels of detail.

What stands on a map is generated too. A prop recipe (`crates/props`, JSON) is a kind of plant or
rock; a seed makes one of its kind, at a level of detail:

```text
recipe.json + seed ─► plant: trunk ─► branch levels ─► leaf/needle cards, blades ─► crown normals, occlusion, sway ─┐
                      rock:  block ─► lumps ─► cleavage planes ─► chips ─► bed ─► moss, cavities, sharp facet edges ─┴► Prop { parts }
detail (full · far · distant · horizon) ─► the same shape, fewer twigs, fewer and larger cards, coarser stone
```

- **Engine and game.** `integra-props` knows trunks, branches, cards and stones, never which
  species or biome; the game's recipes say pine, broadleaf, bush, reeds and boulder, and a terrain
  recipe's scatter layer names one as its `model` (an integra-model recipe still works there).
- **Shape first, detail second.** A plant's whole branching is decided from the seed before
  anything is built; the level of detail only decides what of it becomes geometry, and larger
  cards stand where smaller ones would be. So a tree keeps its silhouette from 5 m to 500 m, and
  the switch between levels does not pop the outline.
- **Surfaces are shadings, not textures.** A part is drawn with the renderer's shading of its
  name: bark furrows from coordinates along and around the branch, leaves and needles cut out of
  cards by pattern and seed (thin features merge into their outline far away instead of fading
  into haze; cards seen edge-on fade out), stone grain, pits and lichen in world space. Nothing
  is painted, so nothing tiles and nothing needs a texture budget.
- **Presentation only.** Props never enter the simulation (trunks block by the scatter layer's
  radius, not by their mesh), so any float math is fine and a recipe change never desyncs a
  client. Clients pick a variant per instance by a hash of its index and a level of detail by
  distance (`integra_props::variant`, `Detail::at`), the same in the CLI and the browser; a
  renderer picking it per instance (an LOD set) is given `Detail::RANGES` and `Detail::size_law`.
- **Feedback is part of the format.** `integra prop RECIPE --out x.png` renders seeds side by side
  (close-ups by camera options) and reports triangles per surface and level; the game's tests hold
  every prop to its layer's size and to triangle budgets for thousands of instances.
