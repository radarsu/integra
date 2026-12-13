// three.js's and PlayCanvas's sides of the `mesh.*` cases (../../src/cases/mesh.rs). three has an
// isosurface extractor (the `MarchingCubes` addon) and a rectangle packer (`potpack`); PlayCanvas
// has neither.
//
// `mesh.gltf`: both glTF importers only work asynchronously (every buffer view, mesh and texture
// is a promise), so their `run()` returns a promise, which the harness awaits run by run.

import { MarchingCubes } from 'three/addons/objects/MarchingCubes.js';
import { potpack } from 'three/addons/libs/potpack.module.js';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { GlbParser } from 'playcanvas/build/playcanvas/src/framework/parsers/glb-parser.js';

import { fixture } from '../context.mjs';
import { Rng } from '../harness.mjs';

/** integra's `texture::PADDING`: texels around each region. */
const PADDING = 4;

/** The same sizes as `atlas_sizes` in ../../src/cases/mesh.rs. */
function atlasSizes(p) {
    const rng = new Rng(11);
    const sizes = [];
    for (let i = 0; i < p.regions; i++) {
        const w = p.min + rng.below(p.max - p.min + 1);
        const h = p.min + rng.below(p.max - p.min + 1);
        sizes.push([w, h]);
    }
    return sizes;
}

/** The sculpted body (the bench's fixture), as `BODY` in ../../src/cases/mesh.rs, in an ArrayBuffer of its own. */
function body() {
    const bytes = fixture('bench/fixtures/characters/body.glb');
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
}

export default {
    'mesh.gltf': {
        // `GLTFLoader.parseAsync` on the same bytes: buffers, accessors (dequantised where
        // `KHR_mesh_quantization` says), skin, morph targets, materials, the scene. Textures are
        // stubbed by a plugin's `loadTexture` (an empty `Texture`, nothing decoded), as integra
        // leaves its images encoded.
        three: (p, ctx) => {
            const data = body();
            const loader = new GLTFLoader();
            loader.register(() => ({ name: 'bench_stub_textures', loadTexture: () => Promise.resolve(new ctx.THREE.Texture()) }));
            return {
                async run() {
                    const gltf = await loader.parseAsync(data, '');
                    let triangles = 0;
                    gltf.scene.traverse((o) => {
                        if (o.isMesh) triangles += (o.geometry.index ? o.geometry.index.count : o.geometry.attributes.position.count) / 3;
                    });
                    return triangles;
                },
            };
        },
        // `GlbParser.parse` (what PlayCanvas's container handler runs) on the same bytes, on the
        // null graphics device: nodes, meshes (vertex and index buffers), morph targets, skins,
        // materials. Images are stubbed with `options.image.processAsync` (a 1×1 texture asset,
        // nothing decoded). The result is destroyed inside the run, as the other engines free theirs.
        playcanvas: (p, ctx) => {
            const data = body();
            const { pc, device, app } = ctx;
            const options = {
                image: {
                    processAsync: (gltfImage, callback) => {
                        const texture = new pc.Texture(device, { width: 1, height: 1, name: gltfImage.name });
                        const asset = new pc.Asset(gltfImage.name ?? 'image', 'texture', null, {});
                        asset.resource = texture;
                        asset.loaded = true;
                        callback(null, asset);
                    },
                },
            };
            return {
                run() {
                    return new Promise((resolve, reject) => {
                        GlbParser.parse('body.glb', '', data, device, app.assets, options, [], (err, result) => {
                            if (err) return reject(err);
                            let triangles = 0;
                            for (const render of result.renders) {
                                for (const mesh of render.meshes) triangles += mesh.primitive[0].count / 3;
                            }
                            result.destroy();
                            resolve(triangles);
                        });
                    });
                },
            };
        },
    },
    'mesh.isosurface': {
        // The same field, from integra's side (negative inside); three's marching cubes counts
        // a corner inside when its value is at or above `isolation`, so it gets the field negated
        // with isolation 0. Its grid is the same: `resolution` points over [-1, 1) per axis, x
        // fastest. Timed: `update()`, after clearing the per-field normal cache that three's own
        // `reset()` clears (otherwise every run after the first would reuse the first's normals).
        three: (p, ctx) => {
            const values = JSON.parse(ctx.integra.fixture_json('mesh.field'));
            const cubes = new MarchingCubes(p.resolution, new ctx.THREE.MeshBasicMaterial(), false, false, 200_000);
            cubes.isolation = 0;
            for (let i = 0; i < values.length; i++) cubes.field[i] = -values[i];
            return {
                run() {
                    cubes.normal_cache.fill(0);
                    cubes.update();
                    return cubes.count / 3;
                },
            };
        },
    },
    'mesh.atlas_pack': {
        // potpack on the same rectangles (padding included), built fresh each run, as it sorts
        // and annotates the array it is given.
        three: (p) => {
            const sizes = atlasSizes(p);
            return {
                run() {
                    const boxes = sizes.map(([w, h]) => ({ w: w + 2 * PADDING, h: h + 2 * PADDING }));
                    const { w, h } = potpack(boxes);
                    if (Math.max(w, h) > p.max_side) return 0;
                    let placed = 0;
                    for (const b of boxes) if (b.x + b.w <= w && b.y + b.h <= h) placed++;
                    return placed;
                },
            };
        },
    },
};
