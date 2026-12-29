//! Motion through key poses: the curve a body takes from one authored pose to the next.
//!
//! Blending whole poses on one eased parameter is what makes authored motion read as a robot's:
//! every joint starts, peaks and stops in the same frame, and the body halts at every key. Two
//! things replace it here.
//!
//! **Each joint flows on its own** ([`Curve`]). A joint's path is a cubic through its key
//! rotations whose speed at a key is its own: where it carries on the way it was going it passes
//! through at speed (no stop); where it turns back it slows to rest there, as anything that
//! reverses must; where it is not moving it stays still. So a key no longer halts the body, only
//! the joints that really turn round at it, and those are rarely all of them. A pose is held
//! only by saying so: the same pose at two keys, or `hold`. A key's [`Easing`] shapes its
//! segment where the flow leaves a choice: `smooth` (the default) starts a motion from rest and
//! ends it at rest; `in` gathers speed, so it ends the motion at speed and, where a joint turns
//! back at its end (a blow landing), lands at speed and breaks there: an impact; `out` sheds
//! speed, so it starts the motion at speed and, where a joint turns back at its start (a recoil),
//! snaps away; `linear` keeps an even pace, which its neighbours join; `hold` jumps.
//!
//! **The body moves in order** ([`Overlap`]). Force comes from the ground up: the hips turn
//! first, then the spine and chest, then the upper arm, forearm and hand, each a little after the
//! last (their turning: where the hips are stays on time, since the legs put them there). Between the moments that must be met exactly (the motion's ends and its [`anchors`]:
//! contact, release), each bone's time is shifted by its [`LEADS`]: the hips run ahead, the hands
//! behind. Bones are shifted in model space, so a limb aimed at something stays aimed at it and
//! the head, which leads nothing and follows nothing, keeps its gaze as authored. Two hands on
//! one hilt move as one with the chest (`grip`), so the hold never tears.

use super::clip::Sample;
use super::hands::{Hand, NUMBERS};
use super::humanoid::{BONE_COUNT, PARENTS, bone};
use super::keyframe::Easing;
use crate::math::{Quat, V3};

/// A key pose on a [`Curve`]: its time (seconds), how the segment arriving at it joins, the pose.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub time: f32,
    pub easing: Easing,
    pub pose: Sample,
}

/// The curve through a motion's key poses: every bone's own cubic, and the root's.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    keys: Vec<Key>,
    looping: bool,
    /// Per key and bone, its turning as it arrives at the key and as it leaves (radians per
    /// second, in the bone's own frame at the key). Equal where the motion flows through.
    spin: Vec<[[V3; 2]; BONE_COUNT]>,
    /// Per key, the root's velocity arriving and leaving (leg lengths per second).
    drift: Vec<[V3; 2]>,
    /// Per key, hand and number of what its fingers do ([`Hand::to_array`]), its rate arriving and
    /// leaving (a second).
    flex: Vec<[[[f32; 2]; NUMBERS]; 2]>,
}

/// A segment's tangent may be this many times its own length before the curve would overshoot.
const STEEPEST: f32 = 3.0;

impl Curve {
    /// The curve through `keys` (at least two, times increasing from zero). A loop's last key is
    /// its first again.
    pub fn through(keys: Vec<Key>, looping: bool) -> Curve {
        let segments = keys.len() - 1;
        let span = |k: usize| keys[k + 1].time - keys[k].time;
        let turn = |k: usize, b: usize| {
            (keys[k].pose.rotations[b].conjugate() * keys[k + 1].pose.rotations[b]).to_scaled_axis() * (1.0 / span(k))
        };
        let travel = |k: usize| (keys[k + 1].pose.root - keys[k].pose.root) * (1.0 / span(k));
        let mut spin = vec![[[V3::ZERO; 2]; BONE_COUNT]; keys.len()];
        let mut drift = vec![[V3::ZERO; 2]; keys.len()];
        let mut flex = vec![[[[0.0; 2]; NUMBERS]; 2]; keys.len()];
        let shaped = keys.iter().any(|k| k.pose.hands.iter().any(|h| h.said > 0.0));
        let hands: Vec<[[f32; NUMBERS]; 2]> = keys.iter().map(|k| k.pose.hands.map(Hand::to_array)).collect();
        for k in 0..keys.len() {
            // The segments arriving at this key and leaving it (round a loop's seam).
            let into = if k > 0 { Some(k - 1) } else { looping.then_some(segments - 1) };
            let out = if k < segments { Some(k) } else { looping.then_some(0) };
            let join = |d: &dyn Fn(usize) -> V3| {
                sides(
                    into.map(|s| (d(s), span(s), keys[s + 1].easing)),
                    out.map(|s| (d(s), span(s), keys[s + 1].easing)),
                )
            };
            for (b, sides) in spin[k].iter_mut().enumerate() {
                *sides = join(&|s| turn(s, b));
            }
            drift[k] = join(&travel);
            if shaped {
                for (h, numbers) in flex[k].iter_mut().enumerate() {
                    for (n, rates) in numbers.iter_mut().enumerate() {
                        // Each number by itself, along a line.
                        let rate = |s: usize| V3::new((hands[s + 1][h][n] - hands[s][h][n]) / span(s), 0.0, 0.0);
                        *rates = join(&rate).map(|v| v.x);
                    }
                }
            }
        }
        Curve { keys, looping, spin, drift, flex }
    }

    /// Seconds from the first key to the last.
    pub fn duration(&self) -> f32 {
        self.keys[self.keys.len() - 1].time
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    /// The key times.
    pub fn times(&self) -> impl Iterator<Item = f32> + '_ {
        self.keys.iter().map(|k| k.time)
    }

    /// The key poses.
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// The segment `time` falls in (wrapped round a loop, held at a one-shot's ends) and how far
    /// through it (0..1).
    pub fn segment(&self, time: f32) -> (usize, f32) {
        let duration = self.duration();
        let t = if self.looping { time.rem_euclid(duration) } else { time.clamp(0.0, duration) };
        let k = self.keys.partition_point(|key| key.time <= t).clamp(1, self.keys.len() - 1) - 1;
        (k, ((t - self.keys[k].time) / (self.keys[k + 1].time - self.keys[k].time)).clamp(0.0, 1.0))
    }

    /// The pose at `time` seconds.
    pub fn at(&self, time: f32) -> Sample {
        let (k, s) = self.segment(time);
        let (a, b) = (&self.keys[k], &self.keys[k + 1]);
        if b.easing == Easing::Hold {
            return if s >= 1.0 { b.pose.clone() } else { a.pose.clone() };
        }
        let h = b.time - a.time;
        // Cubic Hermite weights: the leaving tangent, the far point, the arriving tangent.
        let (s2, s3) = (s * s, s * s * s);
        let (leave, far, arrive) = (s3 - 2.0 * s2 + s, 3.0 * s2 - 2.0 * s3, s3 - s2);
        let mut out = Sample::default();
        for i in 0..BONE_COUNT {
            let whole = (a.pose.rotations[i].conjugate() * b.pose.rotations[i]).to_scaled_axis();
            let most = STEEPEST * whole.length();
            let m0 = capped(self.spin[k][i][1] * h, most);
            // The arriving spin is in the far key's frame; the curve is drawn in the near one's.
            let m1 = capped(unrolled(whole, self.spin[k + 1][i][0] * h), most);
            let turned = m0 * leave + whole * far + m1 * arrive;
            out.rotations[i] = (a.pose.rotations[i] * Quat::from_scaled_axis(turned)).normalize();
        }
        let whole = b.pose.root - a.pose.root;
        let most = STEEPEST * whole.length();
        out.root =
            a.pose.root + capped(self.drift[k][1] * h, most) * leave + whole * far + capped(self.drift[k + 1][0] * h, most) * arrive;
        for (side_of, hand) in out.hands.iter_mut().enumerate() {
            let (from, to) = (a.pose.hands[side_of], b.pose.hands[side_of]);
            *hand = if from == to {
                from
            } else {
                let (from, to) = (from.to_array(), to.to_array());
                Hand::from_array(std::array::from_fn(|n| {
                    let whole = to[n] - from[n];
                    let most = STEEPEST * whole.abs();
                    let rate = |key: usize, side: usize| (self.flex[key][side_of][n][side] * h).clamp(-most, most);
                    from[n] + rate(k, 1) * leave + whole * far + rate(k + 1, 0) * arrive
                }))
            };
        }
        // Feet change over where the segment's easing is half way, as they always have.
        let u = b.easing.at(s);
        out.contact = std::array::from_fn(|f| a.pose.contact[f] + (b.pose.contact[f] - a.pose.contact[f]) * u);
        out
    }
}

/// `v` no longer than `most`.
fn capped(v: V3, most: f32) -> V3 {
    let length = v.length();
    if length > most { v * (most / length.max(1e-12)) } else { v }
}

/// A turning rate `spin` given in the frame a rotation `whole` (a rotation vector) leads to, as
/// the rate of change of that rotation vector there (the inverse of the rotation group's right
/// Jacobian): what makes a cubic drawn in rotation vectors arrive turning at `spin`.
fn unrolled(whole: V3, spin: V3) -> V3 {
    let angle = whole.length();
    let share = if angle < 1e-3 {
        1.0 / 12.0
    } else {
        1.0 / (angle * angle) - (1.0 + angle.cos()) / (2.0 * angle * angle.sin())
    };
    spin + whole.cross(spin) * 0.5 + whole.cross(whole.cross(spin)) * share
}

/// The velocity a quantity has arriving at a key and leaving it, from the segment either side:
/// each its average velocity, its length in seconds and its easing (`None`: the motion starts or
/// ends here).
fn sides(into: Option<(V3, f32, Easing)>, out: Option<(V3, f32, Easing)>) -> [V3; 2] {
    use Easing::{Hold, In, Linear, Out, Smooth};
    match (into, out) {
        (None, None) => [V3::ZERO; 2],
        // Starting: from rest, unless the first segment is already under way.
        (None, Some((d, _, easing))) => [V3::ZERO, match easing {
            Linear => d,
            Out => d * 2.0,
            Smooth | In | Hold => V3::ZERO,
        }],
        // Ending: to rest, unless the last segment runs out at speed.
        (Some((d, _, easing)), None) => [
            match easing {
                Linear => d,
                In => d * 2.0,
                Smooth | Out | Hold => V3::ZERO,
            },
            V3::ZERO,
        ],
        (Some((d_in, h_in, e_in)), Some((d_out, h_out, e_out))) => {
            let flowing = flowing(d_in, d_out, h_in, h_out);
            let turns = flowing == V3::ZERO;
            // What each side asks for by itself (`None`: whatever flows), and whether that is a
            // break the other side does not share (a blow landing, a recoil starting).
            let (arrive, landing) = match e_in {
                Hold => (Some(V3::ZERO), false),
                Linear if e_out != Linear => (Some(d_in), false),
                In if turns => (Some(d_in * 2.0), true),
                _ => (None, false),
            };
            let (leave, snapping) = match e_out {
                Hold => (Some(V3::ZERO), false),
                Linear if e_in != Linear => (Some(d_out), false),
                Out if turns => (Some(d_out * 2.0), true),
                _ => (None, false),
            };
            match (arrive, leave) {
                (Some(a), Some(l)) => [a, l],
                (Some(a), None) => [a, if landing { V3::ZERO } else { a }],
                (None, Some(l)) => [if snapping { V3::ZERO } else { l }, l],
                (None, None) => [flowing; 2],
            }
        }
    }
}

/// The velocity through a key between a segment arriving at average velocity `d_in` over `h_in`
/// seconds and one leaving at `d_out` over `h_out`: none where the motion turns back or either
/// side is still, else along both at the weighted harmonic mean of their speeds (the monotone
/// cubic's rule, which never overshoots), slower the sharper the corner.
fn flowing(d_in: V3, d_out: V3, h_in: f32, h_out: f32) -> V3 {
    let (a, b) = (d_in.length(), d_out.length());
    if a < 1e-5 || b < 1e-5 {
        return V3::ZERO;
    }
    let along = d_in.dot(d_out) / (a * b);
    if along <= 0.0 {
        return V3::ZERO;
    }
    let (w_in, w_out) = (2.0 * h_out + h_in, h_out + 2.0 * h_in);
    let speed = (w_in + w_out) / (w_in / a + w_out / b);
    (d_in * (1.0 / a) + d_out * (1.0 / b)).normalize() * (speed * along)
}

/// How far each canonical bone runs ahead of the authored time (seconds; negative: behind) at full
/// [`Overlap::strength`]: the hips first, the hands last. The head and the legs keep the authored
/// time (a gaze does not lag, and the legs are what puts the hips where they are).
pub const LEADS: [f32; BONE_COUNT] = {
    let mut leads = [0.0; BONE_COUNT];
    leads[bone::HIPS] = 0.024;
    leads[bone::SPINE] = 0.018;
    leads[bone::CHEST] = 0.012;
    leads[bone::SHOULDER_L] = 0.006;
    leads[bone::UPPER_ARM_L] = -0.004;
    leads[bone::FOREARM_L] = -0.016;
    leads[bone::HAND_L] = -0.028;
    leads[bone::THUMB_L] = -0.034;
    leads[bone::FINGERS_L] = -0.034;
    // The right arm as the left.
    let mut i = bone::SHOULDER_L;
    while i <= bone::FINGERS_L {
        leads[i + bone::SHOULDER_R - bone::SHOULDER_L] = leads[i];
        i += 1;
    }
    leads
};
/// The furthest a bone is turned off its on-time rotation by its lead, radians: a body spinning
/// as a whole (a whirl) turns too fast for its parts to be a moment apart.
const FURTHEST: f32 = 0.14;
/// The longest lead or lag in [`LEADS`].
const LONGEST_LEAD: f32 = 0.034;
/// Seconds over which the shift eases in after an anchor and out before the next.
const EDGE: f32 = 0.08;

/// The arms' bones, clavicle to fingers, both sides: what moves as one with the chest in a
/// two-handed grip.
pub const ARMS: [usize; 12] = [
    bone::SHOULDER_L,
    bone::UPPER_ARM_L,
    bone::FOREARM_L,
    bone::HAND_L,
    bone::THUMB_L,
    bone::FINGERS_L,
    bone::SHOULDER_R,
    bone::UPPER_ARM_R,
    bone::FOREARM_R,
    bone::HAND_R,
    bone::THUMB_R,
    bone::FINGERS_R,
];

/// A moment of a one-shot motion that its bones meet as authored: when (seconds), and whether
/// every bone does (`true`: the motion's ends, a pose held or handed on) or only the limbs, the
/// trunk already carrying on (`false`: a blow's contact, where the hips have turned through by
/// the time the hand lands).
pub type Anchor = (f32, bool);

/// The anchors of a one-shot motion `duration` seconds long: its ends, the `events` that mark a
/// pose something depends on whole ([`HELD`]) and its contact (`key`). Sorted.
pub fn anchors<'a>(duration: f32, events: impl Iterator<Item = (&'a str, f32)>) -> Vec<Anchor> {
    let mut out = vec![(0.0, true), (duration, true)];
    for (name, t) in events {
        if t > 0.0 && t < duration && (HELD.contains(&name) || name == CONTACT) {
            out.push((t, name != CONTACT));
        }
    }
    // Where two fall together, the stricter one stands.
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    out.dedup_by(|later, first| (later.0 - first.0).abs() < 1e-4);
    out
}

/// Events whose whole pose is met exactly: a wind-up held while a blow charges, or coiled while
/// an approach lingers there (a plunge's fall: `Fit`'s hold), a projectile leaving the hand.
pub const HELD: [&str; 3] = ["charged", "coiled", "release"];
/// The event at which a blow lands.
pub const CONTACT: &str = "key";
/// Of its lead, how much the trunk keeps through a contact.
const THROUGH: f32 = 0.6;

/// Proximal bones ahead, distal bones behind, between anchors.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlap<'a> {
    pub curve: &'a Curve,
    /// See [`anchors`]. Empty: no moment is fixed (a loop shifts all the way round).
    pub anchors: &'a [Anchor],
    /// 1: [`LEADS`] as they are; 0: none.
    pub strength: f32,
}

impl Overlap<'_> {
    /// How much of the shift applies at `time` to a bone that keeps `through` (0..1) of it at a
    /// contact: none at an anchor it must meet, all of it well between two, and less of it in a
    /// gap too short to ease into and out of.
    fn share(&self, time: f32, through: f32) -> f32 {
        if self.anchors.is_empty() {
            return 1.0;
        }
        let next = self.anchors.partition_point(|a| a.0 <= time).clamp(1, self.anchors.len() - 1);
        let (from, to) = (self.anchors[next - 1], self.anchors[next]);
        let edge = EDGE.min((to.0 - from.0) * 0.5).max(1e-6);
        let ease = |x: f32, anchor: Anchor| {
            let kept = if anchor.1 { 0.0 } else { through };
            kept + (1.0 - kept) * integra_math::ease::smoothstep(0.0, edge, x)
        };
        // Time must still run forwards for the bone shifted furthest: the shift's steepest
        // slope, 1.5 / edge, times that lead stays under a half.
        ease(time - from.0, from) * ease(to.0 - time, to) * (edge / (3.0 * LONGEST_LEAD)).min(1.0)
    }

    /// The pose at `time`, each bone taken from its own moment of the curve. `grip` (0..1) is how
    /// much the two hands hold one thing there.
    pub fn at(&self, time: f32, grip: f32) -> Sample {
        let on_time = self.curve.at(time);
        // Limbs meet every anchor; the trunk carries on through a contact, unless the hands
        // hold one thing (they would be left behind on it).
        let limbs = self.share(time, 0.0) * self.strength;
        let trunk = self.share(time, THROUGH * (1.0 - grip)) * self.strength;
        if trunk <= 0.0 {
            return on_time;
        }
        let mut leads = LEADS;
        for arm in ARMS {
            leads[arm] += (LEADS[bone::CHEST] - LEADS[arm]) * grip;
        }
        // The curve's model-space rotations at each distinct moment asked for.
        let mut moments: [(f32, Option<[Quat; BONE_COUNT]>); BONE_COUNT] = [(0.0, None); BONE_COUNT];
        let on_time_globals = on_time.globals();
        let mut globals = on_time_globals;
        let mut out = on_time.clone();
        // The fingers' own bends, as late as the bone they hang from.
        for (h, fingers) in [bone::FINGERS_L, bone::FINGERS_R].into_iter().enumerate() {
            out.hands[h] = self.curve.at(time + leads[fingers] * limbs).hands[h];
        }
        for i in 0..BONE_COUNT {
            if leads[i] != 0.0 {
                let slot = moments.iter().position(|(lead, g)| g.is_none() || *lead == leads[i]).unwrap_or(0);
                if moments[slot].1.is_none() {
                    // Only turning is shifted: where the hips are is the legs' doing, on time.
                    let share = if leads[i] > 0.0 { trunk } else { limbs };
                    moments[slot] = (leads[i], Some(self.curve.at(time + leads[i] * share).globals()));
                }
                if let Some(shifted) = moments[slot].1 {
                    // Off its on-time rotation by no more than [`FURTHEST`], easing into that limit.
                    let turn = (shifted[i] * on_time_globals[i].conjugate()).to_scaled_axis();
                    let angle = turn.length();
                    if angle > 1e-6 {
                        let eased = FURTHEST * (angle / FURTHEST).tanh();
                        globals[i] = Quat::from_scaled_axis(turn * (eased / angle)) * on_time_globals[i];
                    }
                }
            }
            out.rotations[i] = PARENTS[i].map_or(globals[i], |p| globals[p].conjugate() * globals[i]).normalize();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(time: f32, easing: Easing, turns: &[(usize, f32)]) -> Key {
        let mut pose = Sample::default();
        for &(b, angle) in turns {
            pose.rotations[b] = Quat::from_axis_angle(V3::X, angle);
        }
        Key { time, easing, pose }
    }

    /// A bone's angle about X at `time`.
    fn angle(curve: &Curve, b: usize, time: f32) -> f32 {
        curve.at(time).rotations[b].to_scaled_axis().x
    }

    #[test]
    fn a_joint_that_carries_on_passes_its_key_at_speed_and_one_that_turns_back_rests_there() {
        use Easing::Smooth;
        // The chest sweeps on through the middle key; the head goes out and comes back.
        let curve = Curve::through(
            vec![
                key(0.0, Smooth, &[]),
                key(0.2, Smooth, &[(bone::CHEST, 0.4), (bone::HEAD, 0.5)]),
                key(0.4, Smooth, &[(bone::CHEST, 0.8), (bone::HEAD, 0.0)]),
            ],
            false,
        );
        let rate = |b: usize, t: f32| (angle(&curve, b, t + 1e-3) - angle(&curve, b, t - 1e-3)) / 2e-3;
        assert!((rate(bone::CHEST, 0.2) - 2.0).abs() < 0.1, "through the key at its pace: {}", rate(bone::CHEST, 0.2));
        assert!(rate(bone::HEAD, 0.2).abs() < 0.05, "at rest where it turns round: {}", rate(bone::HEAD, 0.2));
        // Every key is met exactly, and a start and an end are from and to rest.
        for (t, chest, head) in [(0.0, 0.0, 0.0), (0.2, 0.4, 0.5), (0.4, 0.8, 0.0)] {
            assert!((angle(&curve, bone::CHEST, t) - chest).abs() < 1e-4 && (angle(&curve, bone::HEAD, t) - head).abs() < 1e-4);
        }
        assert!(rate(bone::CHEST, 2e-3).abs() < 0.2 && rate(bone::CHEST, 0.398).abs() < 0.2);
        // Nothing overshoots its keys.
        for f in 0..=400 {
            let t = f as f32 * 1e-3;
            let (chest, head) = (angle(&curve, bone::CHEST, t), angle(&curve, bone::HEAD, t));
            assert!((-1e-4..=0.8001).contains(&chest) && (-1e-4..=0.5001).contains(&head), "{t}: {chest} {head}");
        }
        // A bone no key moves stays exactly still.
        assert_eq!(curve.at(0.13).rotations[bone::SPINE], Quat::IDENTITY);
    }

    #[test]
    fn easings_say_how_a_segment_joins_its_neighbours() {
        use Easing::{Hold, In, Linear, Out, Smooth};
        let b = bone::FOREARM_R;
        let rate = |c: &Curve, t: f32| (angle(c, b, t + 5e-4) - angle(c, b, t - 5e-4)) / 1e-3;
        // In, linear, out: a blow winds up from rest, strikes through at an even pace, and stops.
        let blow = Curve::through(
            vec![key(0.0, Smooth, &[]), key(0.1, In, &[(b, 0.4)]), key(0.2, Linear, &[(b, 1.2)]), key(0.3, Out, &[(b, 1.5)])],
            false,
        );
        assert!(rate(&blow, 1e-3).abs() < 0.3 && rate(&blow, 0.299).abs() < 0.3, "from rest, to rest");
        for t in [0.101, 0.15, 0.199] {
            assert!((rate(&blow, t) - 8.0).abs() < 0.4, "an even pace at {t}: {}", rate(&blow, t));
        }
        assert!((rate(&blow, 0.099) - 8.0).abs() < 0.6, "joined without a break: {}", rate(&blow, 0.099));
        // An `in` whose motion turns back at its end lands at speed: an impact, then away from rest.
        let landing = Curve::through(vec![key(0.0, Smooth, &[]), key(0.1, In, &[(b, 1.0)]), key(0.3, Smooth, &[])], false);
        assert!((rate(&landing, 0.0995) - 20.0).abs() < 1.0, "{}", rate(&landing, 0.0995));
        assert!(rate(&landing, 0.1005).abs() < 0.5, "{}", rate(&landing, 0.1005));
        // An `out` after a turn snaps away and settles.
        let recoil = Curve::through(vec![key(0.0, Smooth, &[]), key(0.1, Smooth, &[(b, 1.0)]), key(0.2, Out, &[])], false);
        assert!((rate(&recoil, 0.1005) + 20.0).abs() < 1.0 && rate(&recoil, 0.1995).abs() < 0.3);
        // A hold jumps.
        let held = Curve::through(vec![key(0.0, Smooth, &[]), key(0.1, Hold, &[(b, 1.0)])], false);
        assert_eq!(angle(&held, b, 0.09), 0.0);
        assert!((angle(&held, b, 0.1) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_loop_flows_round_its_seam() {
        use Easing::Smooth;
        let b = bone::SPINE;
        let curve = Curve::through(
            vec![key(0.0, Smooth, &[]), key(0.5, Smooth, &[(b, 0.3)]), key(1.0, Smooth, &[(b, 0.6)]), key(1.5, Smooth, &[(b, 0.3)]), key(2.0, Smooth, &[])],
            true,
        );
        // It turns round at the seam (0 → 0.3 after, 0.3 → 0 before): at rest there, both sides alike.
        let rate = |t: f32| (angle(&curve, b, t + 1e-3) - angle(&curve, b, t - 1e-3)) / 2e-3;
        assert!(rate(1.999).abs() < 0.05 && rate(0.001).abs() < 0.05);
        assert!((rate(0.5) - 0.6).abs() < 0.05 && (rate(1.5) + 0.6).abs() < 0.05, "through the keys between");
        assert!((angle(&curve, b, 2.25) - angle(&curve, b, 0.25)).abs() < 1e-5, "wrapped");
    }

    #[test]
    fn the_hips_run_ahead_and_the_hands_behind_and_all_meet_at_the_anchors() {
        use Easing::Smooth;
        // The whole body turns about X as one from 0 to 0.5 s: every bone's model-space turn is
        // the hips', at that bone's own moment.
        let curve = Curve::through(vec![key(0.0, Smooth, &[]), key(0.5, Smooth, &[(bone::HIPS, 0.9)])], false);
        let fixed = anchors(0.5, [("key", 0.5), ("follow", 0.3)].into_iter());
        assert_eq!(fixed, [(0.0, true), (0.5, true)]);
        assert_eq!(anchors(0.5, [("key", 0.2), ("release", 0.2), ("charged", 0.4)].into_iter())[1..3], [(0.2, true), (0.4, true)]);
        let overlap = Overlap { curve: &curve, anchors: &fixed, strength: 1.0 };
        // Model-space turn of a bone about X.
        let global = |s: &Sample, b: usize| s.globals()[b].to_scaled_axis().x;
        let (mid, plain) = (overlap.at(0.25, 0.0), curve.at(0.25));
        assert!(global(&mid, bone::HIPS) > global(&plain, bone::HIPS) + 0.02, "the hips are ahead");
        assert!(global(&mid, bone::HAND_R) < global(&plain, bone::HAND_R) - 0.02, "the hand is behind");
        assert!((global(&mid, bone::HEAD) - global(&plain, bone::HEAD)).abs() < 1e-4, "the head is on time");
        let order = [bone::HIPS, bone::SPINE, bone::CHEST, bone::UPPER_ARM_R, bone::FOREARM_R, bone::HAND_R];
        let ahead: Vec<f32> = order.iter().map(|&b| global(&mid, b) - global(&plain, b)).collect();
        assert!(ahead.windows(2).all(|w| w[0] > w[1]), "each link after the last: {ahead:?}");
        for t in [0.0, 0.5] {
            assert_eq!(overlap.at(t, 0.0), curve.at(t), "met exactly at {t}");
        }
        // Each bone's own time still runs forwards.
        let mut last = [f32::MIN; BONE_COUNT];
        for f in 0..=100 {
            let s = overlap.at(f as f32 * 0.005, 0.0);
            for b in 0..BONE_COUNT {
                let now = global(&s, b);
                assert!(now >= last[b] - 1e-4, "bone {b} runs back at frame {f}");
                last[b] = now;
            }
        }
        // Gripping, the arms take the chest's time: they turn as one with it.
        let gripped = overlap.at(0.25, 1.0);
        let chest = global(&gripped, bone::CHEST) - global(&plain, bone::CHEST);
        for arm in ARMS {
            assert!((global(&gripped, arm) - global(&plain, arm) - chest).abs() < 1e-3, "bone {arm}");
        }
        // At a blow's contact the limbs are on the authored pose and the trunk is already past it.
        let landing = anchors(0.5, [("key", 0.25)].into_iter());
        let blow = Overlap { anchors: &landing, ..overlap.clone() }.at(0.25, 0.0);
        assert!((global(&blow, bone::HAND_R) - global(&plain, bone::HAND_R)).abs() < 1e-5, "the hand lands as authored");
        assert!(global(&blow, bone::HIPS) > global(&plain, bone::HIPS) + 0.01, "the hips have turned through");
        assert_eq!(Overlap { anchors: &landing, ..overlap.clone() }.at(0.25, 1.0), plain, "gripping, all of it lands");
        // No strength, no shift.
        assert_eq!(Overlap { strength: 0.0, ..overlap.clone() }.at(0.25, 0.0), plain);
    }
}
