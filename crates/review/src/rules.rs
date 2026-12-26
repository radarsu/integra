//! What counts as a fault, and how much of one: every threshold, its default drawn from what the
//! good action games hold to, a game's own where it says otherwise.

use serde::{Deserialize, Serialize};

/// The thresholds a take is judged by. A game keeps its own as data and gives only what differs.
///
/// A share is of the picture (0..1). A pair is where a fault begins and where it is as bad as it
/// gets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// The least share of the picture a foe three and a half metres tall or taller has to fill while
    /// it attacks; a smaller one, as much less as it is smaller.
    pub foe_least: f32,
    /// How near the player a foe is in reach (metres between their middles): no fault of its own, the
    /// foe's share there is measured apart.
    pub reach_m: f32,
    /// How far down the camera may look at a foe on your own level (degrees).
    pub down: [f32; 2],
    /// How wide the view may be (the vertical field of view, degrees).
    pub wide: [f32; 2],

    /// The least share of the picture a guide covers to count as shown.
    pub guide_counts: f32,
    /// The share of the foe guides may lie over, and of the picture all of them may cover.
    pub guides_over_foe: [f32; 2],
    pub guides_share: [f32; 2],
    /// How many kinds of guide may show at once.
    pub guide_kinds: [f32; 2],
    /// Guides that do not count (their `name`): a mark that is always there and says one small thing.
    pub not_guides: Vec<String>,

    /// The share of the foe's head, and of all of it, the interface may lie over.
    pub interface_over_head: [f32; 2],
    pub interface_over_foe: [f32; 2],
    /// The share of the picture opaque bright panels may fill over a dark world, and the median luma
    /// (0..255) under which a world is dark.
    pub interface_glare: [f32; 2],
    pub dark_world: f32,

    /// The darkest channel from which a pixel is paper white, and from which it is washed out: too
    /// pale to show what is there; and the share of the picture that may be washed out, over what
    /// is around then.
    pub white: u8,
    pub washed: u8,
    pub white_share: [f32; 2],
    /// How far off grey for its light a pixel is of a colour (its spread over its brightest channel),
    /// and the share of the picture one colour may take over what it had around then.
    pub coloured: f32,
    pub flood_share: [f32; 2],
    /// How far the light on the floor may move its colour from what it is most of the take (its red
    /// and its blue, as shares of all its light), and the share of the floor round the player that
    /// may be so dyed.
    pub dye: f32,
    pub dyed_share: [f32; 2],
    /// A flat shape: the share of the picture it may fill, the least step across its edge (0..255)
    /// and the least share of its outline in straight sides for it to be one.
    pub flat_share: [f32; 2],
    pub flat_edge: f32,
    pub flat_straight: f32,

    /// The luma half of a body's pixels have to pass for its shape to show in it: under the first it is
    /// dark, under the second a black cut-out. And the step in luma across its outline: over the first
    /// it stands out from what is behind it however dark it is, under the second it is lost in it.
    pub body_light: [f32; 2],
    pub body_contrast: [f32; 2],
    /// The least share of the picture a body fills for its looks to matter.
    pub body_counts: f32,
    /// The jump in a whole body's luma that is a flash (0..255).
    pub flash: [f32; 2],
    /// How deep a body's middle may be in another (metres).
    pub inside_m: [f32; 2],
    /// How a struck body answers a blow within a third of a second: how much more of its shape changes
    /// at once than does unstruck (0..1), or how far it is thrown (metres). A flash is one too, and is
    /// a fault of its own.
    pub answer: f32,
    pub thrown_m: f32,

    /// How fast the camera may turn while the game leads it (degrees a second), and how much that
    /// may change from one frame to the next.
    pub turn: [f32; 2],
    pub jerk: [f32; 2],
    /// The ground that may change at once and stay changed (square metres), and by how much luma it
    /// has to.
    pub pop_m2: [f32; 2],
    pub pop_step: f32,
    /// How long a frame may take (milliseconds).
    pub frame_ms: [f32; 2],

    /// The least share of the picture the player fills, and the most any one body does.
    pub own_least: f32,
    pub body_fills: [f32; 2],
    /// How wide a white patch on the floor may be (centimetres).
    pub patch_cm: [f32; 2],
    /// Guides that warn of harm to the player (their `name`): no other may be louder than one of
    /// these beside it. And how much louder (of the step in light and colour from what is round it).
    pub danger: Vec<String>,
    pub louder: [f32; 2],

    /// Read off the flight log where the listing does not say it: the guide that marks whom the
    /// camera is held onto; which of a monster's actions are attacks, first and last, and in which
    /// of their phases it winds up or strikes; how high a player's middle is over their feet
    /// (metres).
    pub lock_mark: Option<String>,
    pub attack_actions: [u32; 2],
    pub attack_phases: Vec<u32>,
    pub stands: f32,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            foe_least: 0.03,
            reach_m: 6.0,
            down: [50.0, 80.0],
            wide: [75.0, 90.0],
            guide_counts: 0.002,
            guides_over_foe: [0.35, 0.8],
            guides_share: [0.12, 0.45],
            guide_kinds: [2.0, 5.0],
            not_guides: Vec::new(),
            interface_over_head: [0.25, 0.8],
            interface_over_foe: [0.25, 0.7],
            interface_glare: [0.03, 0.12],
            dark_world: 90.0,
            white: 240,
            washed: 200,
            white_share: [0.05, 0.4],
            coloured: 0.15,
            flood_share: [0.3, 0.75],
            dye: 0.025,
            dyed_share: [0.12, 0.45],
            flat_share: [0.03, 0.3],
            flat_edge: 18.0,
            flat_straight: 0.45,
            body_light: [34.0, 12.0],
            body_contrast: [45.0, 15.0],
            body_counts: 0.004,
            flash: [60.0, 140.0],
            inside_m: [0.15, 0.8],
            answer: 0.1,
            thrown_m: 0.5,
            turn: [300.0, 900.0],
            jerk: [240.0, 900.0],
            pop_m2: [5.0, 40.0],
            pop_step: 18.0,
            frame_ms: [33.4, 400.0],
            own_least: 0.002,
            body_fills: [0.3, 0.7],
            patch_cm: [10.0, 150.0],
            danger: Vec::new(),
            louder: [1.25, 3.0],
            lock_mark: None,
            attack_actions: [1, u32::MAX],
            attack_phases: vec![0, 1],
            stands: 0.9,
        }
    }
}

/// How far `value` is on the way from where a fault begins to where it is as bad as it gets: 0..1,
/// none short of its beginning.
pub fn past(value: f32, [from, to]: [f32; 2]) -> Option<f32> {
    let way = (value - from) / (to - from);
    (way > 0.0 || value == from).then(|| way.min(1.0))
}
