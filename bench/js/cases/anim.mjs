// Skeletal animation as three.js and PlayCanvas have it, on the game's skeleton with the game's
// captured keyframes (both handed over by integra's side: ../../src/cases/anim.rs, `fixture_json`).
//
// three: a `Skeleton` of `Bone`s per figure, one `AnimationMixer` per figure playing the clips as
// weighted `clipAction`s (`QuaternionKeyframeTrack` per bone, `VectorKeyframeTrack` on the root),
// then `updateMatrixWorld` and `Skeleton.update` (its `boneMatrices`: the skinning palette).
// PlayCanvas: `GraphNode` bones per figure, an `AnimEvaluator` with a `DefaultAnimBinder` playing
// `AnimClip`s of shared `AnimTrack`s (blendWeight per clip), then `SkinInstance.updateMatrixPalette`.
// Both advance one 60 Hz frame per run from each figure's starting phase, as integra's side does.

const DT = 1 / 60;

/** The skeleton, clips and figures, parsed once. */
let shared;
function data(ctx) {
    if (!shared) {
        const json = (name) => JSON.parse(ctx.integra.fixture_json(name));
        shared = {
            skeleton: json('anim.skeleton'),
            clips: json('anim.clips'),
            palette: json('anim.palette'),
            figures: json('anim.figures'),
        };
    }
    return shared;
}

/** Bone names safe in either engine's property paths (the game's have dots: `thigh.l`). */
const boneName = (i) => `b${i}`;

/** The palette translations' components summed as magnitudes (integra's check value). */
function translationSum(matrices, count, stride, offset) {
    let sum = 0;
    for (let i = 0; i < count; i++) {
        const o = i * stride + offset;
        sum += Math.abs(matrices[o]) + Math.abs(matrices[o + 1]) + Math.abs(matrices[o + 2]);
    }
    return sum;
}

// ---- three.js ---------------------------------------------------------------------------------

function threeClip(THREE, name, clip, skeleton, only) {
    const times = Float32Array.from(clip.times);
    const tracks = [];
    for (const track of clip.tracks) {
        if (only && !only.has(track.bone)) continue;
        tracks.push(new THREE.QuaternionKeyframeTrack(`${boneName(track.bone)}.quaternion`, times, track.rotations));
    }
    skeleton.bones.forEach((bone, b) => {
        if (bone.parent !== null || (only && !only.has(b))) return;
        const values = new Float32Array(times.length * 3);
        for (let k = 0; k < times.length; k++) {
            for (let c = 0; c < 3; c++) values[k * 3 + c] = bone.rest[c] + clip.root[k * 3 + c];
        }
        tracks.push(new THREE.VectorKeyframeTrack(`${boneName(b)}.position`, times, values));
    });
    return new THREE.AnimationClip(name, clip.duration, tracks);
}

function threeFigure(THREE, skeleton) {
    const root = new THREE.Object3D();
    const bones = skeleton.bones.map((b, i) => {
        const bone = new THREE.Bone();
        bone.name = boneName(i);
        return bone;
    });
    skeleton.bones.forEach((b, i) => {
        const at = b.rest;
        if (b.parent === null) {
            bones[i].position.set(at[0], at[1], at[2]);
            root.add(bones[i]);
        } else {
            const p = skeleton.bones[b.parent].rest;
            bones[i].position.set(at[0] - p[0], at[1] - p[1], at[2] - p[2]);
            bones[b.parent].add(bones[i]);
        }
    });
    const inverses = skeleton.bones.map((b) => new THREE.Matrix4().makeTranslation(-b.rest[0], -b.rest[1], -b.rest[2]));
    const skin = new THREE.Skeleton(bones, inverses);
    return { root, skin, mixer: new THREE.AnimationMixer(root) };
}

function threeWorkload(figures, check) {
    return {
        run() {
            let sum = 0;
            for (const f of figures) {
                f.mixer.update(DT);
                f.root.updateMatrixWorld();
                f.skin.update();
                sum += check(f);
            }
            return sum;
        },
    };
}

// ---- PlayCanvas -------------------------------------------------------------------------------

/** Per bone, the names from the top of the hierarchy down to it (`DefaultAnimBinder` paths). */
function entityPaths(skeleton) {
    const paths = [];
    skeleton.bones.forEach((b, i) => {
        paths.push(b.parent === null ? [boneName(i)] : [...paths[b.parent], boneName(i)]);
    });
    return paths;
}

function playcanvasTrack(pc, name, clip, skeleton, only) {
    const paths = entityPaths(skeleton);
    const inputs = [new pc.AnimData(1, Float32Array.from(clip.times))];
    const outputs = [];
    const curves = [];
    const curve = (bone, property, components, values) => {
        outputs.push(new pc.AnimData(components, values));
        const path = { entityPath: paths[bone], component: 'graph', propertyPath: [property] };
        curves.push(new pc.AnimCurve([path], 0, outputs.length - 1, pc.INTERPOLATION_LINEAR));
    };
    for (const track of clip.tracks) {
        if (only && !only.has(track.bone)) continue;
        curve(track.bone, 'localRotation', 4, Float32Array.from(track.rotations));
    }
    skeleton.bones.forEach((bone, b) => {
        if (bone.parent !== null || (only && !only.has(b))) return;
        const values = new Float32Array(clip.times.length * 3);
        for (let k = 0; k < clip.times.length; k++) {
            for (let c = 0; c < 3; c++) values[k * 3 + c] = bone.rest[c] + clip.root[k * 3 + c];
        }
        curve(b, 'localPosition', 3, values);
    });
    return new pc.AnimTrack(name, clip.duration, inputs, outputs, curves);
}

function playcanvasFigure(pc, device, skeleton) {
    const root = new pc.GraphNode('figure');
    const bones = skeleton.bones.map((b, i) => new pc.GraphNode(boneName(i)));
    skeleton.bones.forEach((b, i) => {
        const at = b.rest;
        if (b.parent === null) {
            bones[i].setLocalPosition(at[0], at[1], at[2]);
            root.addChild(bones[i]);
        } else {
            const p = skeleton.bones[b.parent].rest;
            bones[i].setLocalPosition(at[0] - p[0], at[1] - p[1], at[2] - p[2]);
            bones[b.parent].addChild(bones[i]);
        }
    });
    const inverses = skeleton.bones.map((b) => new pc.Mat4().setTranslate(-b.rest[0], -b.rest[1], -b.rest[2]));
    const skin = new pc.SkinInstance(new pc.Skin(device, inverses, bones.map((b) => b.name)));
    skin.bones = bones;
    return { root, skin, evaluator: new pc.AnimEvaluator(new pc.DefaultAnimBinder(root)) };
}

function playcanvasWorkload(figures, check) {
    let frame = 0;
    return {
        run() {
            frame++;
            let sum = 0;
            for (const f of figures) {
                f.evaluator.update(DT);
                f.skin.updateMatrixPalette(f.root, frame);
                sum += check(f);
            }
            return sum;
        },
    };
}

const threePalette = (f) => translationSum(f.skin.boneMatrices, f.skin.bones.length, 16, 12);
const playcanvasPalette = (f) => {
    let sum = 0;
    for (const m of f.skin.matrices) sum += Math.abs(m.data[12]) + Math.abs(m.data[13]) + Math.abs(m.data[14]);
    return sum;
};

export default {
    'anim.palette': {
        three: (p, ctx) => {
            const { THREE } = ctx;
            const { skeleton, clips, palette } = data(ctx);
            const walk = threeClip(THREE, 'walk', clips.walk, skeleton);
            const run = threeClip(THREE, 'run', clips.run, skeleton);
            const figures = palette.slice(0, p.figures).map(([phase, weight]) => {
                const f = threeFigure(THREE, skeleton);
                const a = f.mixer.clipAction(walk);
                const b = f.mixer.clipAction(run);
                a.setEffectiveWeight(1 - weight).play().time = phase * walk.duration;
                b.setEffectiveWeight(weight).play().time = phase * run.duration;
                return f;
            });
            return threeWorkload(figures, threePalette);
        },
        playcanvas: (p, ctx) => {
            const { pc, device } = ctx;
            const { skeleton, clips, palette } = data(ctx);
            const walk = playcanvasTrack(pc, 'walk', clips.walk, skeleton);
            const run = playcanvasTrack(pc, 'run', clips.run, skeleton);
            const figures = palette.slice(0, p.figures).map(([phase, weight]) => {
                const f = playcanvasFigure(pc, device, skeleton);
                const a = new pc.AnimClip(walk, phase * walk.duration, 1, true, true);
                const b = new pc.AnimClip(run, phase * run.duration, 1, true, true);
                a.blendWeight = 1 - weight;
                b.blendWeight = weight;
                f.evaluator.addClip(a);
                f.evaluator.addClip(b);
                return f;
            });
            return playcanvasWorkload(figures, playcanvasPalette);
        },
    },
    // The closest each engine has to the game's locomotion figure: idle, walk, jog and run blended
    // by the figure's speed (the game's own weights), the action over the upper body on the figures
    // holding it (a clip without the hips' and legs' tracks: their masking), and the palette.
    'anim.figure': {
        three: (p, ctx) => {
            const { THREE } = ctx;
            const { skeleton, clips, figures } = data(ctx);
            const upper = new Set(skeleton.bones.map((b, i) => i).filter((i) => !skeleton.lower.includes(i)));
            const cycles = ['idle', 'walk', 'jog', 'run'].map((n) => threeClip(THREE, n, clips[n], skeleton));
            const action = threeClip(THREE, 'carry', clips.carry, skeleton, upper);
            const fs = figures.slice(0, p.figures).map((spec) => {
                const f = threeFigure(THREE, skeleton);
                cycles.forEach((clip, k) => {
                    f.mixer.clipAction(clip).setEffectiveWeight(spec.weights[k]).play().time = spec.phase * clip.duration;
                });
                if (spec.action) f.mixer.clipAction(action).play();
                return f;
            });
            return threeWorkload(fs, (f) => f.skin.bones.length);
        },
        playcanvas: (p, ctx) => {
            const { pc, device } = ctx;
            const { skeleton, clips, figures } = data(ctx);
            const upper = new Set(skeleton.bones.map((b, i) => i).filter((i) => !skeleton.lower.includes(i)));
            const cycles = ['idle', 'walk', 'jog', 'run'].map((n) => playcanvasTrack(pc, n, clips[n], skeleton));
            const action = playcanvasTrack(pc, 'carry', clips.carry, skeleton, upper);
            const fs = figures.slice(0, p.figures).map((spec) => {
                const f = playcanvasFigure(pc, device, skeleton);
                cycles.forEach((track, k) => {
                    const clip = new pc.AnimClip(track, spec.phase * track.duration, 1, true, true);
                    clip.blendWeight = spec.weights[k];
                    f.evaluator.addClip(clip);
                });
                if (spec.action) f.evaluator.addClip(new pc.AnimClip(action, 0, 1, true, true));
                return f;
            });
            return playcanvasWorkload(fs, (f) => f.skin.bones.length);
        },
    },
};
