// A world as state, as three.js and PlayCanvas have it: three serialises a scene to its JSON
// object format and back (`toJSON`, `ObjectLoader.parse`) and clones it; PlayCanvas clones an
// entity tree (it has no scene serialiser). Same 10k-entity world as ../../src/cases/state.rs.

import { playcanvasWorld, threeWorld } from './ecs.mjs';

export default {
    'state.snapshot': {
        three: (p, ctx) => {
            const root = threeWorld(ctx, p.entities, 2);
            const loader = new ctx.THREE.ObjectLoader();
            return {
                run() {
                    return loader.parse(root.toJSON()).children.length;
                },
            };
        },
    },
    'state.fork': {
        three: (p, ctx) => {
            const root = threeWorld(ctx, p.entities, 2);
            return { run: () => root.clone(true).children.length };
        },
        playcanvas: (p, ctx) => {
            const root = playcanvasWorld(ctx, p.entities, 2);
            return {
                run() {
                    const fork = root.clone();
                    const n = fork.children.length;
                    fork.destroy();
                    return n;
                },
            };
        },
    },
    'state.document': {
        three: (p, ctx) => {
            const root = threeWorld(ctx, p.entities, 2);
            const loader = new ctx.THREE.ObjectLoader();
            return {
                run() {
                    const text = JSON.stringify(root.toJSON());
                    return loader.parse(JSON.parse(text)).children.length;
                },
            };
        },
    },
};
