// three.js's and PlayCanvas's sides of the `terrain.*` cases and of `props.tree`, on the same
// wood-valley map as ../../src/cases/terrain.rs (heights and rays come from integra's side, via
// `ctx.integra.fixture_json`). Neither engine has a terrain system; three ships noise, a terrain
// generator, a tree generator and an octree for ray casts as addons, and both build meshes from
// data with their own normal and bounds computations.

import { ImprovedNoise } from 'three/addons/math/ImprovedNoise.js';
import { Octree } from 'three/addons/math/Octree.js';
import { SimplexNoise } from 'three/addons/math/SimplexNoise.js';
import { TerrainGenerator } from 'three/addons/generators/TerrainGenerator.js';
import { TreeGenerator } from 'three/addons/generators/TreeGenerator.js';

/** Noise units per metre, as in the Rust side: six octaves from 32 m features down to 1 m. */
const NOISE_FREQUENCY = 1 / 32;

function heights(ctx) {
    const h = JSON.parse(ctx.integra.fixture_json('terrain.heights'));
    h.heights = Float32Array.from(h.heights);
    return h;
}

/** `size`² samples of an fBm summed from `noise(x, y)` over `octaves` (lacunarity 2, gain 0.5,
 *  normalised like ours). The sum is kept so nothing is optimised away; values stay in about
 *  -0.9..0.9 for both of three's noises. */
function fbm(p, noise) {
    let sink = 0;
    return {
        run() {
            let total = 0;
            for (let j = 0; j < p.size; j++) {
                for (let i = 0; i < p.size; i++) {
                    let x = i * NOISE_FREQUENCY;
                    let y = j * NOISE_FREQUENCY;
                    let amplitude = 1;
                    let sum = 0;
                    let norm = 0;
                    for (let o = 0; o < p.octaves; o++) {
                        sum += noise(x, y) * amplitude;
                        norm += amplitude;
                        amplitude *= 0.5;
                        x *= 2;
                        y *= 2;
                    }
                    total += sum / norm;
                }
            }
            sink += total;
            return p.size * p.size;
        },
        get sink() {
            return sink;
        },
    };
}

/** The ground as one indexed BufferGeometry in the given triangle split (integra's: along
 *  v00–v11, counter-clockwise from above), so ray casts and collisions meet the same triangles. */
export function groundGeometry(THREE, h) {
    const { nx, nz, cell, origin } = h;
    const positions = new Float32Array(nx * nz * 3);
    for (let j = 0; j < nz; j++) {
        for (let i = 0; i < nx; i++) {
            const k = j * nx + i;
            positions[k * 3] = origin[0] + i * cell;
            positions[k * 3 + 1] = h.heights[k];
            positions[k * 3 + 2] = origin[1] + j * cell;
        }
    }
    const indices = new Uint32Array((nx - 1) * (nz - 1) * 6);
    let n = 0;
    for (let j = 0; j < nz - 1; j++) {
        for (let i = 0; i < nx - 1; i++) {
            const v00 = j * nx + i;
            const v10 = v00 + 1;
            const v01 = v00 + nx;
            const v11 = v01 + 1;
            indices.set([v00, v11, v10, v00, v01, v11], n);
            n += 6;
        }
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));
    geometry.setIndex(new THREE.BufferAttribute(indices, 1));
    return geometry;
}

function rays(ctx) {
    return JSON.parse(ctx.integra.fixture_json('terrain.rays')).rays;
}

export default {
    'terrain.noise': {
        // ImprovedNoise: Ken Perlin's 3D gradient noise, the gradient-noise peer of ours, sampled
        // on the plane z = 0.5.
        three: (p) => {
            const perlin = new ImprovedNoise();
            return fbm(p, (x, y) => perlin.noise(x, y, 0.5));
        },
    },
    'terrain.noise_simplex': {
        // SimplexNoise's 2D noise: fewer corners per sample than any square-lattice noise.
        three: (p) => {
            const simplex = new SimplexNoise();
            return fbm(p, (x, y) => simplex.noise(x, y));
        },
    },
    'terrain.mesh': {
        // PlaneGeometry(256 × 256 segments) laid into XZ, heights set, computeVertexNormals,
        // computeBoundingBox and computeBoundingSphere (what three's culling and ray casts read).
        three: (p, ctx) => {
            const { THREE } = ctx;
            const h = heights(ctx);
            const width = (h.nx - 1) * h.cell;
            const depth = (h.nz - 1) * h.cell;
            return {
                run() {
                    const geometry = new THREE.PlaneGeometry(width, depth, h.nx - 1, h.nz - 1);
                    geometry.rotateX(-Math.PI / 2);
                    // Row iy of the plane lies at z = iy - depth / 2 after the rotation: the
                    // heights' own row order.
                    const position = geometry.attributes.position;
                    for (let k = 0; k < position.count; k++) position.setY(k, h.heights[k]);
                    geometry.computeVertexNormals();
                    geometry.computeBoundingBox();
                    geometry.computeBoundingSphere();
                    return geometry.index.count / 3;
                },
            };
        },
        // PlaneGeometry({ widthSegments, lengthSegments: 256 }), heights set, calculateNormals
        // and BoundingBox.compute (what a Mesh's aabb is).
        playcanvas: (p, ctx) => {
            const { pc } = ctx;
            const h = heights(ctx);
            const halfExtents = new pc.Vec2(((h.nx - 1) * h.cell) / 2, ((h.nz - 1) * h.cell) / 2);
            const aabb = new pc.BoundingBox();
            return {
                run() {
                    const geometry = new pc.PlaneGeometry({ halfExtents, widthSegments: h.nx - 1, lengthSegments: h.nz - 1 });
                    // PlayCanvas's plane runs x-major, z from +half down: vertex (i, j) is at
                    // x sample i, z sample nz - 1 - j.
                    const positions = geometry.positions;
                    const segments = h.nz - 1;
                    for (let i = 0, k = 0; i < h.nx; i++) {
                        for (let j = 0; j <= segments; j++, k++) {
                            positions[k * 3 + 1] = h.heights[(segments - j) * h.nx + i];
                        }
                    }
                    geometry.normals = pc.calculateNormals(positions, geometry.indices);
                    aabb.compute(positions);
                    return geometry.indices.length / 3;
                },
            };
        },
    },
    'terrain.raycast': {
        // The Octree addon (three's accelerated way for a mesh this size; built from the ground
        // mesh, same triangles as integra's, in setup): `rayIntersect` per ray, nearest hit within
        // the ray's reach. Brute force (`Raycaster.intersectObject`) is far slower; see the report.
        three: (p, ctx) => {
            const { THREE } = ctx;
            const mesh = new THREE.Mesh(groundGeometry(THREE, heights(ctx)));
            const octree = new Octree().fromGraphNode(mesh);
            const cast = rays(ctx).map((r) => ({
                ray: new THREE.Ray(new THREE.Vector3(r[0], r[1], r[2]), new THREE.Vector3(r[3], r[4], r[5])),
                far: r[6],
            }));
            return {
                run() {
                    let sum = 0;
                    for (const { ray, far } of cast) {
                        const hit = octree.rayIntersect(ray);
                        if (hit && hit.distance <= far) sum += hit.distance;
                    }
                    return sum;
                },
            };
        },
    },
    'terrain.generate': {
        // TerrainGenerator at the map's size and segment count, its default thermal erosion on
        // (12 talus passes): `build()` per run (heights, erosion, normals, the mesh).
        three: (p, ctx) => {
            const generator = new TerrainGenerator({ seed: 1, size: 256, segments: p.segments });
            return {
                run() {
                    generator.build();
                    return generator.heights.length;
                },
            };
        },
    },
    'props.tree': {
        // TreeGenerator shaped like the pine: a trunk, ~45 branches, ~9 twigs on each (levels 3),
        // `setSeed(s).build()` per run. It makes branches only (no foliage); a plain material is
        // handed in so its node material is not rebuilt per tree.
        three: (p, ctx) => {
            const material = new ctx.THREE.MeshBasicMaterial();
            const generator = new TreeGenerator(material).setLevels(3).setChildren([45, 9]);
            return {
                run() {
                    const tree = generator.setSeed(p.seed).build();
                    tree.geometry.dispose();
                    return 1;
                },
            };
        },
    },
};
