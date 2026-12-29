# UI as data

UI documents (`crates/ui`, JSON): flexbox trees bound to per-frame values, laid out, animated and painted into quads.

The UI is written, like the characters. A document (`crates/ui`, JSON) is a tree of nodes with
CSS-like flexbox styles (laid out by taffy), in reference pixels of a 1080-line screen that scale
with the real one; nodes are boxes, text, bars, rings, SVG icons and images the program draws (a
minimap), and their visual properties
bind to the frame's values with `"$name"` (text with `{name}`, a number in it written as a figure
names: `{speed:1}`, `{left:clock}` "4:05", `{left:clock.1}`, `{left:countdown}` "2.7" or "24",
`{price:compact}` "12k", `{coins:grouped}` "12,345"; the spellings are `integra_math::figures`,
which a program writing the same words uses too). Templates make repeated parts (skill slots) one
definition, and a node that says `repeat` is so many copies of itself, each told its index
(`@{k}`), as many of them present as a `count` value says (a meter's pips). A condition
(`visible`, `present`, `flash`, …) asks whether a value is truthy, or compares it with a number
(`"$hp <= 0.25"`, `"$plate.@{n}.segments > @{k}"`).

```text
document.json + fonts + SVG icons ─► Ui ─┐
game state ─► values (written in place) ─┤
game state ─► images (RGBA, when changed)┴► layout · animate · paint ─► quads + atlas ─► integra-render (after the scene)
                                                                    └► Report: nodes, warnings, sounds
```

- **The game says what, the document says how.** The game's presentation reads the world into the
  frame's values (in Shinobi Society `health_fraction`, `slot.lmb.cooldown`, …); everything about
  placement, colour and motion is in the UI document (its HUD's `hud.json`). Values are written in place, not built as a tree each
  frame: `Values::write(prefix, &part)` walks any `serde::Serialize` value (a struct's fields and a
  map's entries by name, a list's items by index) and sets each dotted leaf where it is, and a
  write meeting the names the last one under its prefix met searches for none of them. A part
  whose hidden shape is its `Default` names the same names every frame, so a frame written over
  the last leaves nothing of it behind. A count is one value, not one per index: a `repeat`
  bound to it draws that many copies of a pip, and a numeric condition (`"$held > @{n}"`) lights
  them.
- **Pictures are the game's, framing is the document's.** What values cannot say (the ground
  around you) the game draws itself and hands over by name (`Ui::set_image`); an `image` node
  places it, clips it (`"radius": "full"`: a circle) and turns it (`rotate`, bound to a value),
  so turning the camera costs no redraw. Shinobi Society's minimap samples the
  world afresh, through the same `Ground` queries and `Block`s the rules collide with, at least
  10 times a second: whatever changes the world shows on it, nothing is baked at load.
- **Labels follow what the program tracks.** A node with `at` is laid out as ever and then put
  on a screen point the program binds (`[x, y]`, fractions of the screen), its `pivot` there and
  kept on screen; `reset`, bound to whom it shows, makes it start over (bars snap, no trail,
  entrances under it play again) when that changes. Nameplates over figures in the world are fixed slots placed this way, so the
  document still says how they look. What every such label shares is the engine's
  (`integra_ui::pin`): whether its point shows through the camera as drawn (`Eye`, `visible`,
  faded towards its range's end), which slot shows what (`Pool`: kept, lingering, a new `reset`
  id), labels rising from a point (`Risers`), labels kept apart on screen (`Stack`), a marker that
  must always show kept within a ring round the screen's middle and, out of view, an arrow on it
  the further round the further there is to turn (`Ring`, `Pointer`), and a label dimmed over
  what the crosshair is on (`dim_near_middle`). Their
  values are set in place, not built as JSON each frame: a `Table` names its rows (`plate.3`) and
  keys once, and finds them among the frame's values once, again only when those names change.
- **Labels kept apart by the engine.** A node with a `label` (a name by its mark on a map) is
  placed each frame after layout round an anchor the program binds (`around`: `[x, y, size]` in
  its parent): under it, else over it, else right, else left, at the first spot within its parent
  that covers neither an `obstacle` of its group nor a label placed before it (those whose `first`
  holds go first), else where it covers least; an `optional` one with no room is left out
  (reported with opacity 0). It is measured at its laid-out size, so a name's real width keeps
  names apart, not a guess from its letters.
- **Notices one at a time.** A place of the screen where notices are told (a banner across the
  top, a slip in a corner) is `integra_ui::notices`: a catalogue (JSON) lists what may hang there
  as takeovers (owning it while their source shows them), news (kept from the frame its source
  shows it, told once each in turn, for its `dwell`, or its `least` while more waits, dropped
  past `expires`) and ambient notices (shown while nothing else is), a `breath` between two,
  beats and stings timed from when one goes up; a notice may be told in another's node
  (`told_in`), so several sources share one banner without writing over each other. Each frame it
  takes in the values the sources set and leaves them showing only what is up. A notice has an
  `urgency` and is `for` a topic, as an element is (below): in a moment more tense than it bears
  it waits its turn, and news still waiting past its `expires` is never told.
- **Attention: quiet when it counts.** What matters now is there, what does not has left, and
  nothing covers what is being looked at ([Attention](#attention)): elements say how much they
  matter, the program how the moment stands, the engine does the rest.
- **Motion is in the engine.** Bars ease, a trail holds then drains after a drop (and only after
  one: a rise never leaves one ahead of the fill), a `rise` climbs at a steady pace with what a
  jump up promises shown ahead and a light on the fill's end while it climbs, opacity fades,
  a node flashes when a value turns true (or, with `flash_on`, when a number rises, falls or
  changes) and pulses while one is, and an `enter` plays each time a
  node comes into view (after a delay it slides in, grows and fades in, a bar filling as it
  does; delays stagger a list; a text grows too, its glyphs magnified as they were drawn, and
  `"fade": false` has it there whole at once: a number struck into view), all from `dt`: no
  clock, no I/O,
  so a tool lays a frame out exactly as the browser does. A node's `sound` is reported, never
  played: as its entrance starts showing it, or as its flash starts, the frame's `Report::sounds`
  names it, and the program plays it (or holds it, under a loading screen).
- **Feedback is part of the format.** Each frame reports every node with an `id` and where it
  landed, and warns about values that are missing, text that overflows its box, glyphs the font
  lacks, nodes off screen and anything painted in a `keep_clear` zone (regions the document
  promises to leave to the game, such as the middle of an action game's view) by a node that does
  not name the zone, or by an `image` node whose picture was never handed over. `integra ui
  render` draws it into a PNG on the CPU (it touches no GPU), with the values and pictures the
  game itself gives tools (`Presenter::ui_values`, live or its scripted preview;
  `Presenter::ui_images`).
- **One bundle, one frame.** The renderer draws the quads in a pass after the scene's post-processing
  (so UI colours are never lit, graded or tone mapped), on the same device and target, antialiased
  in the shader (rounded rectangles, rings and clock sweeps are distance fields); glyphs (ab_glyph)
  and icons (resvg) share one atlas with the program's images, uploaded when it changes (only the
  part that changed: a minimap redrawn in place uploads its own texels). Full, it lets go
  what was drawn least lately, and when what is on screen does not fit it grows (up to 4,096
  texels a side).
  `integra_ui::raster` is
  that shader's CPU twin, for tools that must not touch a GPU: the same maths, blended the same
  way into an sRGB image, so the two change together.
- **What stands still is not drawn again.** A document is painted in pieces of a couple of dozen
  nodes (`ui/kept.rs`), and a piece whose values, places, pictures and animations are what they
  were a frame ago stands as it was painted, in its row of the frame's quads. Only what changed is
  laid out and painted, and only the changed range of quads is written, so an eased value comes to
  rest exactly (within a ten-thousandth of where it is going it is there).
- **A small screen gets its own form.** A document is written for one screen and drawn larger or
  smaller with the real one; on one where that would make its words too small to read it shows a
  form written for it instead: fewer things, at a size that reads ([Small screens](#small-screens)).
- **Presentation only.** Like models, UI never enters the simulation.

## Small screens

Drawn whole at a phone's size, an interface written for a monitor is a picture of an interface: a
third of the size, every word of it. A document may have other forms for such screens, its
`screens`, and any node says what is different in one of them with `on`.

```json
{ "reference_height": 1080, "min_width": 1700,
  "screens": [
    { "name": "compact", "scale": 0.6, "min_width": 1100, "min_height": 560, "least_text": 20,
      "tokens": { "size-text": 23 }, "keep_clear": [{ "name": "view", "bottom": "30%" }] },
    { "name": "upright", "like": "compact", "scale": 0.6, "min_width": 600, "min_height": 1100 } ],
  "root": { "children": [
    { "id": "map", "style": { "width": 240 }, "on": { "compact": { "zoom": 0.7 }, "upright": { "style": { "top": 20 } } } },
    { "id": "legend", "on": { "compact": null } },
    { "id": "legend-key", "on": { "full": null } } ] } }
```

- **The form drawn largest is the one shown.** The document as it is written (`"full"`) is scaled
  by the screen's height, and down whole where it has less than `min_width`. Each of its `screens`
  is drawn at its own `scale` wherever there is room for its `min_width` by `min_height`, and
  smaller, whole, where there is not. Each scale follows the screen's size smoothly, so the largest
  does: however a window is resized, what is on it changes its arrangement at one size and never
  jumps in size. Drawn alike, the document as it is written is shown.
- **What a screen looks, not how many pixels it has.** A `scale` is in CSS pixels to a reference
  pixel. The program says how many of the screen's own pixels are in one (`Ui::set_density`: a
  browser's `devicePixelRatio`), so a phone's sharp screen is as small as it is, and a page zoomed
  in is read in larger letters.
- **`on` is laid over the node** in that form, object by object (`style`, `args`), before it repeats
  or its template is used: a template's own `on` first, then what the node that uses it says. `null`
  leaves the node, and all in it, out; `"full": null` is a node only small screens have. A form
  `like` an earlier one has all that is said for that one (its `on`, its `tokens`, its
  `keep_clear`), and its own over it.
- **`least_text`** is the smallest any text of the form is set, reference pixels, whatever its
  `size` and whatever `zoom` it is in: what a screen's words may shrink to is said once.
- **`zoom`** draws a node and all in it so many times as large, what they bind in reference pixels
  included: a map whose marks the program places on a canvas of its own keeps its places.
- **One screen, one tree.** The forms are read once, when the document is; a form taking over from
  another (a window resized, a phone turned) keeps what both have as it stood, by its `id`: no bar
  fills again, no entrance plays again.
- **A program placing things among a document's own** asks the same question the interface does:
  `integra_ui::screens::Screens` gives a screen's form and its scale, `pin::Eye` carries the screen
  (`Eye::on`).
- **Checking.** `integra ui render --size 844x390` draws a phone's (`--density 3` as sharp as one, to
  look at) and reports the smallest text on it; `Ui::texts` gives a test every text shown, and
  `Report::form` which form it was.

## Attention

A screen full of true things is in the way in a fight. `integra_ui::attention` is one policy for
every element: the document tags what is on it, the program tells the moment each frame, and
nothing else in the game has to know what is hidden, moved or dimmed.

```json
{ "id": "map", "attention": "background" }
{ "id": "health", "attention": "vital" }
{ "id": "foe-bar", "attention": { "urgency": "vital", "may": { "move": ["left", "right"], "dim": 0.3 } } }
{ "id": "mana", "attention": { "urgency": "useful", "for": "magic", "rest": { "watch": ["$mana"], "after": 4 } } }
{ "id": "menu-key", "use": "sheet", "surface": true }
```

```rust
let clear = [eye.frame(foe.centre, foe.half).unwrap_or_default()];
ui.attend(&Moment { tension: 0.8, light: scene_light, about: "parry", clear: &clear }, dt, &mut values);
let paint = ui.frame(width, height, &values, dt);
```

- **The moment** (`Moment`) is four things: how tense it is (0 to 1), how bright the picture
  behind the interface is (0 to 1), what it is about (topics, a word each) and the rectangles of
  the picture that must stay clear. `Ui::attend` writes them into the values (`attention.*`), so a
  condition may ask them too, and a still is drawn in any moment. `Eye::frame` gives a box of the
  world as such a rectangle; `Eye::outline` cuts the outline of a posed body's bones into several,
  which leaves free what a box round a long creature only seems to cover.
- **Tension.** Each `urgency` bears so much (`bears`): `background` leaves first, `useful` and
  `wanted` dim, `vital` stays. Whatever is `for` what the moment is about counts as wanted however
  tense it is. Tension rises at once and falls only after a lull (`calm`, `fall`), so nothing
  comes back between two blows.
- **What must stay clear.** An element with anything it draws over a clear rectangle (the room it
  is laid out in may reach over one) takes the first thing its `may` allows that works: `move` to
  a free place (`left`, `right`, `top`, `bottom`: the edges; or an offset), `shrink`, `leave`,
  else `dim`. It moves by fading out here and in there, and once on its way it goes, so what passes
  back and forth never has it flicker; a place counts as free once it has been so for a moment
  (`free`). It comes back once its place has been free a while (`settle`), and home from another
  place only much later (`home`), so it changes places seldom and not with every step of a fight.
  Without a `may`, an urgency has its own: background leaves, useful and wanted dim or leave,
  vital only dims.
- **Rest.** A `rest` fades what nobody uses: `unless` a condition holds, or until a number it
  `watch`es changes.
- **Light.** A `surface` (paper, a panel) and all in it is drawn as bright as the scene behind
  allows, down to `dark` at night, following it as an eye does (`adapt`). What is no surface (a
  mark, a bar over the world) keeps its own brightness.
- **Tuning** is the document's own `attention` section (`bears`, `calm`, `fall`, `ease`, `quick`,
  `free`, `settle`, `home`, `margin`, `inset`, `dark`, `adapt`), every field with a default that
  suits a game played over a full-screen picture.
- **The report** gives where each element stands and how opaque it is after all this, so a test
  can lay a document out in a moment and check that nothing stands on a clear rectangle. Nothing is
  allocated a frame. An element with a tag is painted every frame, what is in it only when how it
  stands changes; one without costs nothing.
