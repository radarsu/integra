// How a shattered object's pieces move (effects/shatter.blood, its first lines and `Launch.pose`, term
// for term: a test holds the two together): a pure function of the object's launch, the piece's centroid,
// size and index, and the time since the start. No bindings, so a test can run it alone.

const SHATTER_LIFT: f32 = 0.35;
const SHATTER_JITTER: f32 = 0.5;
const SHATTER_SPEED_SPREAD: f32 = 0.5;
const SHATTER_RESTITUTION: f32 = 0.3;
const SHATTER_FRICTION: f32 = 0.45;
const SHATTER_SLIDE: f32 = 0.55;
const SHATTER_REST_HEIGHT: f32 = 0.7;
const SHATTER_TUMBLE: f32 = 0.8;
const SHATTER_MAX_SPIN: f32 = 25.0;
const SHATTER_SPIN_KEPT: f32 = 0.5;
const SHATTER_SINK: f32 = 1.6;
const SHATTER_LEAST_SIZE: f32 = 0.02;

// One object's launch (effects/shatter.blood `LaunchRow`).
struct Launch {
    // The whole's turn at rest (a unit quaternion).
    turn: vec4<f32>,
    // Where it stands, and its scale.
    place: vec4<f32>,
    // The impact, and the blow's speed.
    impact: vec4<f32>,
    // The push (its length the share along it), and the blow's reach.
    push: vec4<f32>,
    // The velocity carried, and gravity.
    carried: vec4<f32>,
    // Its age, how long it holds whole, when its pieces start to fade and how long they take.
    timing: vec4<f32>,
    // The floor, the seed (an exact float), gloss, glow.
    ground: vec4<f32>,
};

// Where a piece is: its centroid (world), its turn since it broke (a unit quaternion, applied
// after the whole's own), the share of it dissolved.
struct Pose {
    at: vec3<f32>,
    turn: vec4<f32>,
    dissolve: f32,
};

// PCG's output permutation (common.wgsl `pcg`).
fn shatter_hash(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// 0..1 from a hash's top 24 bits.
fn shatter_unit(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// `v` turned by the unit quaternion `q`.
fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = cross(q.xyz, v) * 2.0;
    return v + t * q.w + cross(q.xyz, t);
}

fn shatter_normalized(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let n = length(v);
    return select(fallback, v * (1.0 / n), n > 1e-6);
}

fn shatter_pose(l: Launch, centroid: vec3<f32>, size: f32, index: u32) -> Pose {
    let rest = l.place.xyz + quat_rotate(l.turn, centroid * l.place.w);
    let t = l.timing.x - l.timing.y;
    if (t <= 0.0) {
        return Pose(rest, vec4<f32>(0.0, 0.0, 0.0, 1.0), 0.0);
    }
    let s = max(size * l.place.w, SHATTER_LEAST_SIZE);
    // The piece's own variation.
    let h0 = shatter_hash(u32(l.ground.y) ^ shatter_hash(index));
    let h1 = shatter_hash(h0);
    let h2 = shatter_hash(h1);
    let h3 = shatter_hash(h2);
    let h4 = shatter_hash(h3);
    let h5 = shatter_hash(h4);
    let h6 = shatter_hash(h5);
    let h7 = shatter_hash(h6);
    let jitter = vec3<f32>(shatter_unit(h0), shatter_unit(h1), shatter_unit(h2)) * 2.0 - 1.0;
    let axis = shatter_normalized(vec3<f32>(shatter_unit(h4), shatter_unit(h5), shatter_unit(h6)) * 2.0 - 1.0, vec3<f32>(0.0, 1.0, 0.0));
    // Its throw.
    let away = rest - l.impact.xyz;
    let d = length(away);
    let out = select(vec3<f32>(0.0, 1.0, 0.0), away * (1.0 / d), d > 1e-4);
    let share = min(length(l.push.xyz), 1.0);
    let along = shatter_normalized(l.push.xyz, vec3<f32>(0.0));
    let way = shatter_normalized(out * (1.0 - share) + along * share + jitter * SHATTER_JITTER, vec3<f32>(0.0, 1.0, 0.0));
    let q = d / l.push.w;
    let speed = l.impact.w / (1.0 + q * q) * (1.0 - SHATTER_SPEED_SPREAD * 0.5 + SHATTER_SPEED_SPREAD * shatter_unit(h3));
    let v0 = l.carried.xyz + way * speed + vec3<f32>(0.0, SHATTER_LIFT * speed, 0.0);
    let g = l.carried.w;
    let spin = min(SHATTER_TUMBLE * speed / s, SHATTER_MAX_SPIN) * (0.5 + shatter_unit(h7));
    // Down to the floor (or where it started, if lower).
    let contact = min(l.ground.x + SHATTER_REST_HEIGHT * s, rest.y);
    let t1 = (v0.y + sqrt(max(v0.y * v0.y + 2.0 * g * (rest.y - contact), 0.0))) / g;
    var at: vec3<f32>;
    var angle: f32;
    if (t <= t1) {
        at = vec3<f32>(rest.x + v0.x * t, rest.y + v0.y * t - 0.5 * g * t * t, rest.z + v0.z * t);
        angle = spin * t;
    } else {
        // The bounce: back up with a share of its speed into the floor, its speed along it cut
        // by friction.
        let land = vec3<f32>(rest.x + v0.x * t1, contact, rest.z + v0.z * t1);
        let into = max(g * t1 - v0.y, 0.0);
        let across = length(v0.xz);
        let kept = select(0.0, max(1.0 - SHATTER_FRICTION * (1.0 + SHATTER_RESTITUTION) * into / across, 0.0), across > 1e-4);
        let vx = v0.x * kept;
        let vz = v0.z * kept;
        let up = SHATTER_RESTITUTION * into;
        let hop = 2.0 * up / g;
        let spun = spin * t1;
        let spin1 = spin * SHATTER_SPIN_KEPT;
        if (t <= t1 + hop) {
            let u = t - t1;
            at = vec3<f32>(land.x + vx * u, contact + up * u - 0.5 * g * u * u, land.z + vz * u);
            angle = spun + spin1 * u;
        } else {
            // Down again, friction once more, then sliding to rest.
            let across1 = across * kept;
            let kept1 = select(0.0, max(1.0 - SHATTER_FRICTION * up / across1, 0.0), across1 > 1e-4);
            let slide_speed = across1 * kept1;
            let slowing = SHATTER_SLIDE * g;
            let sliding = slide_speed / slowing;
            let u = min(t - t1 - hop, sliding);
            let gone = select(0.0, kept1 * (u - 0.5 * slowing * u * u / max(slide_speed, 1e-6)), across1 > 1e-4);
            at = vec3<f32>(land.x + vx * hop + vx * gone, contact, land.z + vz * hop + vz * gone);
            let turning = select(0.0, spin1 * (u - 0.5 * u * u / sliding), sliding > 1e-6);
            angle = spun + spin1 * hop + turning;
        }
    }
    let fade = clamp((t - l.timing.z) / l.timing.w, 0.0, 1.0);
    at.y = at.y - fade * fade * SHATTER_SINK * s;
    let half = angle * 0.5;
    return Pose(at, vec4<f32>(axis * sin(half), cos(half)), fade);
}
