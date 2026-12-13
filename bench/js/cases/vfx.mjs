// PlayCanvas's and three.quarks's sides of the `vfx.*` cases: one emitter's particles updated and
// written out for one frame on the CPU, and the frame one lifetime into a stream reached from
// nothing. The emitter is integra's synthetic one (`vfx.swarm` from ../../src/cases/vfx.rs, read
// through `ctx.integra.fixture_json`): particles born round a point, thrown up within a cone,
// falling under gravity against drag, growing, fading in and out, turning from fire to soot,
// playing a flipbook over their life and spinning; one life for all, a stream of N per life, so N
// are alive at once.
//
// three.js itself has no particle system: its side is three.quarks (the three.js ecosystem's
// Shuriken-like particle system), pinned in ../package.json. Bevy core has none and bevy_hanabi
// simulates on the GPU only, so the native arena has no counterpart.
//
// What differs, and could not be made the same:
// - PlayCanvas's CPU updater (scene/particle-system/cpu-updater.js) has no gravity or drag: a
//   particle moves by a velocity curve over its life, a lerp of two curves per axis by its own
//   random numbers. Gravity against drag is written into those curves in closed form (v(a) =
//   g/k + (v0 - g/k) e^{-ka}), so the motion is the same with the start velocity drawn in a box
//   rather than a cone. Its CPU work leaves the colour and the flipbook frame to the vertex
//   shader, but writes every particle four times (a quad's corners, 15 floats each), as its CPU
//   path draws them. An emitter holds at most the device's largest texture of particles (4096
//   on the null device these sides run on), so N is dealt out among enough emitters.
// - three.quarks steps its particles (Euler): gravity is `ApplyForce`, drag is
//   `LimitSpeedOverLife` with a limit of 0 (it then scales the velocity by 1 - 20·dampen·dt each
//   step: linear drag k = 20·dampen). Particles are born on a disc rather than in a ball. Its
//   batch writes each particle's instance data (position, size, colour, frame, rotation).
//   Neither has integra's per-particle glow and erosion curves.
// - integra evaluates every particle in closed form from its seed and index (nothing kept between
//   frames) and writes one sprite each (`VfxSprite`, 80 bytes: position, size, tint, alpha, axis,
//   spin, book, frame, ramp, glow, erosion, seed, softness).

import {
    ApplyForce,
    BatchedRenderer,
    Bezier,
    ColorOverLife,
    ConeEmitter,
    ConstantColor,
    ConstantValue,
    FrameOverLife,
    Gradient,
    IntervalValue,
    LimitSpeedOverLife,
    ParticleSystem,
    PiecewiseBezier,
    RenderMode,
    RotationOverLife,
    SizeOverLife,
    Vector3,
    Vector4,
} from 'three.quarks';

const DT = 1 / 60;
const DEG = Math.PI / 180;

let swarm;
function fixture(ctx) {
    swarm ??= JSON.parse(ctx.integra.fixture_json('vfx.swarm'));
    return swarm;
}

/** Evenly spaced keys over 0..1 as [t, v, t, v, ...] (PlayCanvas's curve keys). */
const keys = (values, scale = 1) => values.flatMap((v, i) => [i / (values.length - 1), v * scale]);

/**
 * A PlayCanvas emitter of `n` of the swarm's particles, a stream already one life in (`preWarm`),
 * CPU-updated (the null device has no GPU particles; a WebGL2 device without float render targets
 * takes the same path).
 */
function playcanvasEmitter({ pc, device }, s, n) {
    const node = new pc.GraphNode();
    const k = s.drag;
    const terminal = s.gravity.map((g) => g / k);
    // Start velocities: up within the cone, as a box (PlayCanvas lerps each axis on its own).
    const across = s.speed[1] * Math.sin(s.spread_deg * DEG) * 0.7;
    const low = [-across, s.speed[0] * Math.cos(s.spread_deg * DEG), -across];
    const high = [across, s.speed[1], across];
    const velocity = (v0) => {
        const curves = [[], [], []];
        for (let i = 0; i <= 16; i++) {
            const x = i / 16;
            const decay = Math.exp(-k * x * s.life);
            for (let c = 0; c < 3; c++) curves[c].push(x, terminal[c] + (v0[c] - terminal[c]) * decay);
        }
        const set = new pc.CurveSet(curves);
        set.type = pc.CURVE_LINEAR;
        return set;
    };
    const curve = (values, scale) => {
        const c = new pc.Curve(keys(values, scale));
        c.type = pc.CURVE_LINEAR;
        return c;
    };
    const colors = new pc.CurveSet([0, 1, 2].map((c) => [0, s.color[0][c], 1, s.color[1][c]]));
    colors.type = pc.CURVE_LINEAR;
    return new pc.ParticleEmitter(device, {
        node,
        numParticles: n,
        rate: s.life / n,
        rate2: s.life / n,
        lifetime: s.life,
        loop: true,
        preWarm: true,
        sort: pc.PARTICLESORT_NONE,
        emitterShape: pc.EMITTERSHAPE_SPHERE,
        emitterRadius: s.radius,
        initialVelocity: 0,
        localVelocityGraph: velocity(low),
        localVelocityGraph2: velocity(high),
        scaleGraph: curve(s.size, s.size_random[0]),
        scaleGraph2: curve(s.size, s.size_random[1]),
        alphaGraph: curve(s.alpha, 1),
        alphaGraph2: curve(s.alpha, 1),
        colorGraph: colors,
        startAngle: s.spin_deg[0],
        startAngle2: s.spin_deg[1],
        rotationSpeedGraph: curve([s.spin_rate_deg[0], s.spin_rate_deg[0]], 1),
        rotationSpeedGraph2: curve([s.spin_rate_deg[1], s.spin_rate_deg[1]], 1),
        animTilesX: s.tiles,
        animTilesY: s.tiles,
        animNumFrames: s.frames,
        animLoop: false,
    });
}

/** Where the particles are, on average (their first corner's height: all four are the same), from
 * the vertex data the CPU updater wrote: the motion check the scoreboard shows beside the others'. */
function meanHeight(emitters) {
    let sum = 0;
    let count = 0;
    for (const e of emitters) {
        const data = new Float32Array(e.vertexBuffer.lock());
        const stride = e.numParticleVerts * 15;
        for (let i = 0; i < e.numParticles; i++) sum += data[i * stride + 1];
        count += e.numParticles;
        e.vertexBuffer.unlock();
    }
    return sum / count;
}

/** `n` particles dealt out among emitters of at most the device's largest texture. */
function playcanvasEmitters(ctx, n) {
    const s = fixture(ctx);
    const most = ctx.device.maxTextureSize;
    const emitters = [];
    for (let left = n; left > 0; left -= most) emitters.push(playcanvasEmitter(ctx, s, Math.min(most, left)));
    return emitters;
}

/** Linear keys as three.quarks's piecewise Bézier (each piece's control points a third along). */
function linear(values) {
    const pieces = [];
    for (let i = 0; i + 1 < values.length; i++) {
        const [a, b] = [values[i], values[i + 1]];
        pieces.push([new Bezier(a, a + (b - a) / 3, a + ((b - a) * 2) / 3, b), i / (values.length - 1)]);
    }
    return new PiecewiseBezier(pieces);
}

/**
 * A three.quarks system of the swarm's stream, `n` alive once it is a life in, in a scene with its
 * batched renderer (a system outside a scene disposes itself).
 */
function quarksSystem({ THREE }, s, n, prewarm) {
    const scene = new THREE.Scene();
    const renderer = new BatchedRenderer();
    scene.add(renderer);
    const alpha = s.alpha.map((a, i) => [a, i / (s.alpha.length - 1)]);
    const system = new ParticleSystem({
        duration: s.life,
        looping: true,
        prewarm,
        worldSpace: true,
        startLife: new ConstantValue(s.life),
        startSpeed: new IntervalValue(s.speed[0], s.speed[1]),
        startSize: new IntervalValue(s.size_random[0], s.size_random[1]),
        startRotation: new IntervalValue(s.spin_deg[0] * DEG, s.spin_deg[1] * DEG),
        startColor: new ConstantColor(new Vector4(1, 1, 1, 1)),
        emissionOverTime: new ConstantValue(n / s.life),
        shape: new ConeEmitter({ radius: s.radius, angle: s.spread_deg * DEG, thickness: 1 }),
        material: new THREE.MeshBasicMaterial({ map: new THREE.Texture(), transparent: true, depthWrite: false }),
        renderMode: RenderMode.BillBoard,
        uTileCount: s.tiles,
        vTileCount: s.tiles,
        behaviors: [
            new ApplyForce(new Vector3(...s.gravity).normalize(), new ConstantValue(Math.hypot(...s.gravity))),
            new LimitSpeedOverLife(new ConstantValue(0), s.drag / 20),
            new SizeOverLife(linear(s.size)),
            new ColorOverLife(
                new Gradient(
                    [
                        [new Vector3(...s.color[0]), 0],
                        [new Vector3(...s.color[1]), 1],
                    ],
                    alpha,
                ),
            ),
            new FrameOverLife(linear([0, s.frames - 1])),
            new RotationOverLife(new IntervalValue(s.spin_rate_deg[0] * DEG, s.spin_rate_deg[1] * DEG)),
        ],
    });
    // The cone opens along the emitter's z: turned to open upwards.
    system.emitter.rotation.x = -Math.PI / 2;
    scene.add(system.emitter);
    renderer.addSystem(system);
    return { scene, renderer, system };
}

/** One frame of `n` particles, updated and written out. */
function update(n) {
    return {
        // `ParticleSystemComponentSystem.onUpdate`'s work per emitter: one fixed step, then the
        // frame's vertex buffer finished.
        playcanvas: (p, ctx) => {
            const emitters = playcanvasEmitters(ctx, n);
            return {
                run() {
                    let count = 0;
                    for (const e of emitters) {
                        e.addTime(DT, false);
                        e.finishFrame();
                        count += e.numParticles;
                    }
                    return count;
                },
                notes: () => ({
                    emitters: emitters.length,
                    floats_per_particle: emitters[0].numParticleVerts * 15,
                    mean_height: meanHeight(emitters),
                }),
            };
        },
        // `BatchedRenderer.update`: every system's step, then every batch's instance data.
        three: (p, ctx) => {
            const { renderer, system } = quarksSystem(ctx, fixture(ctx), n, false);
            // Into the steady stream: a life of frames.
            for (let t = 0; t < fixture(ctx).life + DT; t += DT) renderer.update(DT);
            return {
                run() {
                    renderer.update(DT);
                    return system.particleNum;
                },
                notes: () => ({
                    engine: 'three.quarks 0.18.0',
                    mean_height: system.particles.slice(0, system.particleNum).reduce((sum, q) => sum + q.position.y, 0) / system.particleNum,
                }),
            };
        },
    };
}

/** The stream one life in, from nothing: each engine's own way to start an effect already going. */
const seek = {
    // `ParticleEmitter.reset` with `preWarm`: back to its first particles, then `prewarm(lifetime)`
    // (a life in at most 32 steps), then the frame's vertex buffer.
    playcanvas: (p, ctx) => {
        const emitters = playcanvasEmitters(ctx, p.particles);
        return {
            run() {
                let count = 0;
                for (const e of emitters) {
                    e.reset();
                    count += e.numParticles;
                }
                return count;
            },
            notes: () => ({ emitters: emitters.length, steps: emitters[0].precision }),
        };
    },
    // `ParticleSystem.restart` with `prewarm`: its first update simulates a whole loop (its
    // duration, one life) at 60 steps a second, then the frame, then the batch's instance data.
    three: (p, ctx) => {
        const s = fixture(ctx);
        const { renderer, system } = quarksSystem(ctx, s, p.particles, true);
        return {
            run() {
                system.restart();
                renderer.update(DT);
                return system.particleNum;
            },
            notes: () => ({ engine: 'three.quarks 0.18.0', steps: Math.ceil(s.life * 60) + 1 }),
        };
    },
};

export default {
    'vfx.expand_1k': update(1_000),
    'vfx.expand_10k': update(10_000),
    'vfx.expand_100k': update(100_000),
    'vfx.seek_10k': seek,
};
