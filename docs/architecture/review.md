# Review: what is wrong with a scene that was played and drawn

`integra vfx lint` says what is wrong with one effect before anybody looks at it. `integra review`
does so for a whole scene: a fight that was played, and drawn again with its layers. It names the
faults a player would complain of (the foe a speck, a camera that stares at the floor, a picture
burnt white, a blow that shows nothing, a frame that hangs), says when, how badly and what to do,
and cuts out the picture to look at.

    integra review TAKE... [--rules RULES.json] [--flight LOG] [--out DIR] [--against REVIEW]

It draws nothing, needs no GPU and knows no game: names are what the take calls things, numbers are
the rules'. Pictures are read on every core at no more than 640 pixels across: 700 of 640x360 take
about 4 s (12 s on a machine busy with builds).

## What a game does for it

1. **Write a take.** A game whose client is replayed by `integra replay-client --layers` has one: the
   folder it drew into ([client-records.md](client-records.md)). Any other writes the same: a
   `frames.jsonl` with a line a picture, the four pictures each line names, and beside it
   `client.flight.jsonl`, if there is one.
2. **Say what the rules cannot know**, in a JSON file kept as the game's data (`--rules`): which
   guides warn of harm, and what else differs from the defaults.

       { "danger": ["warnings::ring"], "wide": [80, 95] }

3. **Run it** after a capture, and hold it against the one before the change:

       integra review drawn/ --rules review.json --out after/
       integra review drawn/ --rules review.json --out after/ --against before/

## The take it reads

Of a line of `frames.jsonl` it needs `frame`, `t_ms`, `size`, `camera` (`eye`, `target`, `fov_y`),
`layers` (`full`, `world`, `ui`, `tags`, relative to the listing) and `visible`: of each thing
`kind` (`figure` or `monster` for a body, `guide` for a mark), `name`, `entity`, `own`, `pixels`,
`share`, `bounds`, `distance_m`. More it uses where it is there:

| field | of | what it says | without it |
|---|---|---|---|
| `lock` | the line | the entity the game holds the camera onto | `lock_mark` in the rules, and the flight log |
| `ground` | the line | how high the ground under the player is (m) | the lowest their feet are about then |
| `foe`, `attacks` | a body | it hunts the player; it winds up or strikes | the flight log's `target`, `action`, `phase` |
| `at` | a body | where its middle is (m) | the flight log's `drawn` |
| `head` | a body | where its head is in the picture (fractions; null: behind the eye) | the flight log's `head` (m); else whether its body goes on past the top edge |
| `inside` | a body | whose drawn body its trunk is in (there is skin whichever way it goes), and how far the shortest way out is: `{"entity", "depth_m"}` | reckoned: how near its middle the player gets, against how long it shows. That finds who is in a body or hard against it, and cannot say which |
| `colour` | a thing | its colour in the tags' picture | made from its kind, entity and name as the tags' picture makes it |

So a take recorded before these fields were written is still judged, by its flight log. Of the flight
log it reads `frame`, `t_ms`, `dt_ms`, `ms` (what the frame's own work took, part by part), `camera`,
`own`, `others`, `monsters` and `events` (`impact`: `struck`, `you`, `heavy`). The two may run on
clocks of their own: the frames both have say how far apart they are. Pictures more than a second
apart are not one take: the longest run is reviewed.

## What it writes

- **Text**: the findings, worst first, each with how often, for how long, its worst frame, what is
  there and what to do; what was clean; what could not be judged and why; the measures.
- **`review.json`**: all of it (`format` 1), with the rules it was judged by. A finding has `code`,
  `level` (`slight`, `bad` from 0.3, `grave` from 0.6), `score`, `times`, `seconds`, `share` of the
  take, `advice` and at most twelve `moments`, each with its frames, `score`, `said`, `picture` and
  the `bounds` in it. The worst picture of each is copied to `review-worst/` beside the report, so a
  review kept is whole: its capture may be played again or thrown away.
- **`review.png`**: the worst moments, a box round what each is about: the worst of every code first,
  so no code fills the sheet.
- **`against.png`** with `--against`: each code found in either review, its worst before beside its
  worst now.

**The score** (0..1) is `weight x (0.25 + 0.4 worst + 0.35 share)`: how much a fault of its kind
matters, how bad its worst moment is (three parts how far past the line, one part how long), and how
much of the take has it, up to a share that is as bad as can be.

**Against another review** it says of each code whether it is `gone`, `better`, `same`, `worse` or
`new` (a step of 0.05 in the score), and puts each **measure** beside what it was: the foe's share
while it attacks and in reach, how far down the camera looks, guides, panels, white, the figures'
light and contrast, blows answered, frame gaps. A code only says that a line was crossed; the
measures show how far a change went, and that it did not go the other way. Two takes of one scene
differ by chance (who struck when): a step in one moment is luck, one in a median is not. If the two
were judged by different rules it says which, and if they were drawn at different rates it says so: a
blow, a flash or a flat shape lasts a picture or two, and a coarser take misses some. Where one
listing tells who is in whom and the other only lets it be reckoned, `bodies-inside` is `unlike`: not
compared.

## The codes

| code | what it finds | how | rules |
|---|---|---|---|
| `foe-small` | the foe a speck while it attacks | its tagged share; the line is lower for a foe under 3.5 m | `foe_least` |
| `foe-cut` | its head out of the picture, or all of it | `head`, else how much of its width ends at the top edge | |
| `looking-down` | the camera looks down on a foe on your level | the camera's pitch | `down` |
| `wide-view` | a view so wide it bends | `fov_y` | `wide` |
| `guides-over-foe` | marks over a body | the share of its pixels a guide took | `guides_over_foe` |
| `guides-many`, `guides-large` | too many kinds at once; too much of the picture | | `guide_kinds`, `guides_share`, `guide_counts`, `not_guides` |
| `mark-outshouts` | a harmless mark louder than a warning | how far each one's brightest stretch steps out of what is round it | `danger`, `louder` |
| `interface-over-foe`, `interface-glare` | panels over the foe's head or body; bright ones over a dark world | the interface's own picture | `interface_*`, `dark_world` |
| `white-out`, `white-patch` | the picture bleached for a moment, and by what; paper white on the floor | the share past `washed` over what is usual then; the widest round patch past `white`, in cm | `washed`, `white_share`, `white`, `patch_cm` |
| `colour-flood` | one colour over the picture | a hue's share over what is usual then | `coloured`, `flood_share` |
| `floor-dyed` | a light that dyes the floor round the player | the floor's tint against the same floor's most of the take | `dye`, `dyed_share` |
| `flat-fill` | a polygon of one colour with hard straight edges, there for a moment | connected areas of no texture and their outline | `flat_*` |
| `crushed` | a figure as a black cut-out | dark by the median luma of its own pixels, and no step in luma across its outline | `body_light`, `body_contrast`, `body_counts` |
| `body-flash` | a whole body gone bright, not the light on everything | its darkest tenth rises too, what is behind it does not | `flash` |
| `bodies-inside` | the player in the foe's chest or legs | `inside`, else how near its middle they get against how long it shows | `inside_m` |
| `impact-unanswered` | a blow the struck body shows nothing of | below | `answer`, `thrown_m` |
| `camera-fast`, `camera-jerk` | the led camera whips round, or starts and stops at once | the angle between two frames' cameras while something is held; the frame after a hang is left out, whose turn is only late | `turn`, `jerk` |
| `ground-pop` | something on the floor that was not there the picture before, and stays | the floor laid out from above, its light against all of the floor's, while the player stands on one level | `pop_m2`, `pop_step` |
| `long-frame` | a gap between two frames, and what the time went on | `dt_ms` against `ms` | `frame_ms` |
| `own-lost`, `view-filled` | the player hidden or cut off by the edge; a tail or a limb over the view | tagged shares | `own_least`, `body_fills` |

**An answered blow.** Each body in each picture is laid on the plane through it that faces the
camera, as a silhouette in metres round where it stands: a camera that pushes in, slides or shakes
leaves that as it was, and so does a body that is carried along. How much of it changes from one
picture to the next is how the body moves. A blow is answered when in the third of a second after it
the body changes more at once than it does in as long unstruck (four times of five), is thrown off
its way, or flashes. A foe that is always in wild motion hides a small flinch, which is what a
player finds too; `blow-shape` beside `blow-usual` shows how near it is.

**What it cannot see.** Effects are not tagged: what they do is seen by what they leave in the
picture (white, colour, a flat shape). `ground-pop` misses what comes up under smoke. It judges a
dark figure by its light alone: a scene that means a black silhouette says so in its rules. It says
nothing of motion being good, of timing or of sound.

**Defaults.** The rules are what the good action games hold to: a boss from 6 to 15 % of the picture in
reach and never under 3 % while it attacks, a camera that does not look down more than 50 degrees at a
foe on your level, a view of 60 to 70 degrees, one kind of mark at a time and two at most, no frame
over 33 ms. A pair in the rules is where a fault begins and where it is as bad as it gets. All of them
are `integra_review::Rules` (`crates/review/src/rules.rs`), each documented there; the file gives only
what differs.

## Making another code

A code is a row of `CODES` in `crates/review/src/judge.rs` (its title, its advice, how much it
matters, how much of a take having it is as bad as can be, the shortest stretch that counts), a
measure of a picture in `look.rs` if there is none yet, a threshold in `rules.rs`, and a call of
`v.mark` with how far past the line a picture is. `crates/review/tests/takes.rs` paints takes with one
fault each: a new code has one there, and `a_calm_walk_has_nothing_wrong_with_it` has to stay true.
