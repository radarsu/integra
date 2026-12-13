// The kernel's entity store, as three.js and PlayCanvas have it: their game objects are scene
// nodes (`Object3D`, `Entity`), state hangs off them, a "join" is a walk that checks for a field.
// Same sizes and starting values as ../../src/cases/ecs.rs.

import { Rng } from '../harness.mjs';

const DT = 1 / 60;
const BOUNDS = 100;

/** The starting state of body `i` (`cases::ecs::body`). */
function body(i, rng) {
    const at = [Math.fround(rng.range(-BOUNDS, BOUNDS)), 0, Math.fround(rng.range(-BOUNDS, BOUNDS))];
    const v = [Math.fround(rng.range(-5, 5)), 0, Math.fround(rng.range(-5, 5))];
    return { at, v, health: { hp: i % 100, max: 100 } };
}

function threeWorld({ THREE }, n, movingEvery) {
    const root = new THREE.Object3D();
    const rng = new Rng(1);
    for (let i = 0; i < n; i++) {
        const { at, v, health } = body(i, rng);
        const o = new THREE.Object3D();
        o.position.set(...at);
        if (i % movingEvery === 0) o.userData.velocity = new THREE.Vector3(...v);
        o.userData.health = health;
        root.add(o);
    }
    return root;
}

function playcanvasWorld({ pc, app }, n, movingEvery) {
    const root = new pc.Entity('root', app);
    const rng = new Rng(1);
    for (let i = 0; i < n; i++) {
        const { at, v, health } = body(i, rng);
        const e = new pc.Entity(undefined, app);
        e.setLocalPosition(...at);
        if (i % movingEvery === 0) e.velocity = new pc.Vec3(...v);
        e.health = health;
        root.addChild(e);
    }
    return root;
}

const iterate = {
    three: (p, ctx) => {
        const root = threeWorld(ctx, p.entities, p.moving_every);
        return {
            run() {
                let moved = 0;
                for (const o of root.children) {
                    const v = o.userData.velocity;
                    if (v !== undefined) {
                        o.position.addScaledVector(v, DT);
                        moved++;
                    }
                }
                return moved;
            },
        };
    },
    playcanvas: (p, ctx) => {
        const root = playcanvasWorld(ctx, p.entities, p.moving_every);
        const tmp = new ctx.pc.Vec3();
        return {
            run() {
                let moved = 0;
                for (const e of root.children) {
                    if (e.velocity !== undefined) {
                        e.setLocalPosition(tmp.copy(e.getLocalPosition()).addScaled(e.velocity, DT));
                        moved++;
                    }
                }
                return moved;
            },
        };
    },
};

export default {
    'ecs.spawn': {
        three: (p, { THREE }) => ({
            run() {
                const root = new THREE.Object3D();
                for (let i = 0; i < p.entities; i++) {
                    const o = new THREE.Object3D();
                    o.position.set(i, 0, 0);
                    o.userData.velocity = new THREE.Vector3(1, 0, 0);
                    o.userData.health = { hp: 100, max: 100 };
                    root.add(o);
                }
                return root.children.length;
            },
        }),
        playcanvas: (p, { pc, app }) => ({
            run() {
                const root = new pc.Entity('root', app);
                for (let i = 0; i < p.entities; i++) {
                    const e = new pc.Entity(undefined, app);
                    e.setLocalPosition(i, 0, 0);
                    e.velocity = new pc.Vec3(1, 0, 0);
                    e.health = { hp: 100, max: 100 };
                    root.addChild(e);
                }
                return root.children.length;
            },
        }),
    },
    'ecs.iterate': iterate,
    'ecs.iterate_sparse': iterate,
    'ecs.despawn': {
        three: (p, ctx) => {
            const ready = [];
            const step = p.entities / p.despawned;
            return {
                prepare(runs) {
                    ready.length = 0;
                    for (let r = 0; r < runs; r++) {
                        const root = threeWorld(ctx, p.entities, 1);
                        ready.push([root, root.children.filter((_, i) => i % step === 0)]);
                    }
                },
                run() {
                    const [root, doomed] = ready.pop();
                    for (const o of doomed) root.remove(o);
                    return root.children.length;
                },
            };
        },
        playcanvas: (p, ctx) => {
            const ready = [];
            const step = p.entities / p.despawned;
            return {
                prepare(runs) {
                    ready.length = 0;
                    for (let r = 0; r < runs; r++) {
                        const root = playcanvasWorld(ctx, p.entities, 1);
                        ready.push([root, root.children.filter((_, i) => i % step === 0)]);
                    }
                },
                run() {
                    const [root, doomed] = ready.pop();
                    for (const e of doomed) e.destroy();
                    return root.children.length;
                },
            };
        },
    },
};

export { threeWorld, playcanvasWorld };
