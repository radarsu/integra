// three.js's and PlayCanvas's sides of the `render.*` cases: the same instances and particles as
// ../../src/cases/render.rs (from integra's side, `ctx.integra.fixture_json`), the same camera,
// each engine's frustum built from its own camera matrices in its own convention.

import { WebGLRenderList } from 'three/src/renderers/webgl/WebGLRenderLists.js';

/** How far wind may move a vertex beyond its mesh's bounds (integra's `SWAY_MARGIN`). */
const SWAY_MARGIN = 0.6;

const scenes = {};
function scene(ctx, name) {
    scenes[name] ??= JSON.parse(ctx.integra.fixture_json(name));
    return scenes[name];
}

function threeCamera(THREE, c) {
    const camera = new THREE.PerspectiveCamera((c.fov_y * 180) / Math.PI, c.aspect, c.near, c.far);
    camera.position.set(...c.eye);
    camera.lookAt(new THREE.Vector3(...c.target));
    camera.updateMatrixWorld();
    return camera;
}

function playcanvasViewProj(pc, c) {
    const proj = new pc.Mat4().setPerspective((c.fov_y * 180) / Math.PI, c.aspect, c.near, c.far);
    const view = new pc.Mat4().setLookAt(new pc.Vec3(...c.eye), new pc.Vec3(...c.target), pc.Vec3.UP).invert();
    return new pc.Mat4().mul2(proj, view);
}

const cull = {
    // `Frustum.intersectsObject` per mesh, as WebGLRenderer.projectObject runs it: the geometry's
    // bounding sphere moved by the object's world matrix (plus integra's sway margin), against the
    // frustum of the camera's projection-screen matrix.
    three: (p, { THREE, ...ctx }) => {
        const s = scene(ctx, 'render.cull');
        const camera = threeCamera(THREE, s.camera);
        const geometries = s.meshes.map((m) => {
            const g = new THREE.BufferGeometry();
            g.boundingSphere = new THREE.Sphere(new THREE.Vector3(...m.center), m.radius);
            return g;
        });
        const material = new THREE.MeshBasicMaterial();
        const objects = s.instances.map((i) => {
            const mesh = new THREE.Mesh(geometries[i.mesh], material);
            mesh.matrixWorld.fromArray(i.m);
            return mesh;
        });
        const projScreen = new THREE.Matrix4();
        const frustum = new THREE.Frustum();
        const sphere = new THREE.Sphere();
        const visible = [];
        return {
            run() {
                projScreen.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
                frustum.setFromProjectionMatrix(projScreen, camera.coordinateSystem);
                visible.length = 0;
                for (const o of objects) {
                    sphere.copy(o.geometry.boundingSphere).applyMatrix4(o.matrixWorld);
                    sphere.radius += SWAY_MARGIN;
                    if (frustum.intersectsSphere(sphere)) visible.push(o);
                }
                return visible.length;
            },
        };
    },
    // `Frustum.setFromMat4` + `containsSphere` per instance: the mesh's bounding sphere centre moved
    // by the instance's world matrix, its radius scaled (plus integra's sway margin).
    playcanvas: (p, { pc, ...ctx }) => {
        const s = scene(ctx, 'render.cull');
        const viewProj = playcanvasViewProj(pc, s.camera);
        const spheres = s.meshes.map((m) => new pc.BoundingSphere(new pc.Vec3(...m.center), m.radius));
        const nodes = s.instances.map((i) => ({ mesh: i.mesh, world: new pc.Mat4().set(i.m) }));
        const frustum = new pc.Frustum();
        const sphere = new pc.BoundingSphere();
        const scale = new pc.Vec3();
        const visible = [];
        return {
            run() {
                frustum.setFromMat4(viewProj);
                visible.length = 0;
                for (const n of nodes) {
                    const local = spheres[n.mesh];
                    n.world.transformPoint(local.center, sphere.center);
                    n.world.getScale(scale);
                    sphere.radius = local.radius * Math.max(scale.x, scale.y, scale.z) + SWAY_MARGIN;
                    if (frustum.containsSphere(sphere) !== 0) visible.push(n);
                }
                return visible.length;
            },
        };
    },
};

// A frame with sun shadows: the camera's frustum and the four cascades' caster prisms (integra's
// planes, from the fixture), every instance's sphere tested against each view in each engine's
// own idiom and listed per view.
const cullShadowed = {
    // WebGLRenderer.projectObject's test for the camera, then WebGLShadowMap.renderObject's for
    // each cascade's shadow camera: `Frustum.intersectsObject` (the geometry's bounding sphere
    // moved by the world matrix, each time), with integra's sway margin.
    three: (p, { THREE, ...ctx }) => {
        const s = scene(ctx, 'render.cull_shadowed');
        const camera = threeCamera(THREE, s.camera);
        const geometries = s.meshes.map((m) => {
            const g = new THREE.BufferGeometry();
            g.boundingSphere = new THREE.Sphere(new THREE.Vector3(...m.center), m.radius);
            return g;
        });
        const material = new THREE.MeshBasicMaterial();
        const objects = s.instances.map((i) => {
            const mesh = new THREE.Mesh(geometries[i.mesh], material);
            mesh.matrixWorld.fromArray(i.m);
            return mesh;
        });
        const projScreen = new THREE.Matrix4();
        const frustums = [new THREE.Frustum()];
        for (const planes of s.cascades) {
            const f = new THREE.Frustum();
            planes.forEach((q, k) => f.planes[k].set(new THREE.Vector3(q[0], q[1], q[2]), q[3]));
            frustums.push(f);
        }
        const sphere = new THREE.Sphere();
        const lists = frustums.map(() => []);
        return {
            run() {
                projScreen.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
                frustums[0].setFromProjectionMatrix(projScreen, camera.coordinateSystem);
                let kept = 0;
                for (let v = 0; v < frustums.length; v++) {
                    const frustum = frustums[v];
                    const list = lists[v];
                    list.length = 0;
                    for (const o of objects) {
                        sphere.copy(o.geometry.boundingSphere).applyMatrix4(o.matrixWorld);
                        sphere.radius += SWAY_MARGIN;
                        if (frustum.intersectsSphere(sphere)) list.push(o);
                    }
                    kept += list.length;
                }
                return kept;
            },
        };
    },
    // MeshInstance._isVisible per view (the camera's cull, then ShadowRenderer's caster cull per
    // cascade): each instance's world sphere once a frame, `Frustum.containsSphere` per view.
    playcanvas: (p, { pc, ...ctx }) => {
        const s = scene(ctx, 'render.cull_shadowed');
        const viewProj = playcanvasViewProj(pc, s.camera);
        const spheres = s.meshes.map((m) => new pc.BoundingSphere(new pc.Vec3(...m.center), m.radius));
        const nodes = s.instances.map((i) => ({ mesh: i.mesh, world: new pc.Mat4().set(i.m), sphere: new pc.BoundingSphere() }));
        const frustums = [new pc.Frustum()];
        for (const planes of s.cascades) {
            const f = new pc.Frustum();
            planes.forEach((q, k) => f.setPlane(k, new pc.Plane(new pc.Vec3(q[0], q[1], q[2]), q[3])));
            frustums.push(f);
        }
        const scale = new pc.Vec3();
        const lists = frustums.map(() => []);
        return {
            run() {
                frustums[0].setFromMat4(viewProj);
                for (const n of nodes) {
                    const local = spheres[n.mesh];
                    n.world.transformPoint(local.center, n.sphere.center);
                    n.world.getScale(scale);
                    n.sphere.radius = local.radius * Math.max(scale.x, scale.y, scale.z) + SWAY_MARGIN;
                }
                let kept = 0;
                for (let v = 0; v < frustums.length; v++) {
                    const frustum = frustums[v];
                    const list = lists[v];
                    list.length = 0;
                    for (const n of nodes) {
                        if (frustum.containsSphere(n.sphere) !== 0) list.push(n);
                    }
                    kept += list.length;
                }
                return kept;
            },
        };
    },
};

const particles = {
    // A sprite per particle through WebGLRenderer.projectObject's path for sprites: frustum test,
    // projected depth, `WebGLRenderList.push`, then `sort` (transparent: reversePainterSortStable,
    // back to front). The sphere is integra's (the particle's reach, with a margin) rather than
    // `intersectsSprite`'s, so both keep the same particles.
    three: (p, { THREE, ...ctx }) => {
        const s = scene(ctx, 'render.particles');
        const camera = threeCamera(THREE, s.camera);
        const material = new THREE.SpriteMaterial({ transparent: true });
        const sprites = s.particles.map((q) => {
            const sprite = new THREE.Sprite(material);
            sprite.position.set(...q.center);
            sprite.scale.setScalar(q.size * 2);
            sprite.updateMatrixWorld();
            sprite.userData = { size: q.size, stretch: q.stretch };
            return sprite;
        });
        const list = new WebGLRenderList();
        const projScreen = new THREE.Matrix4();
        const frustum = new THREE.Frustum();
        const sphere = new THREE.Sphere();
        const v = new THREE.Vector4();
        return {
            run() {
                projScreen.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse);
                frustum.setFromProjectionMatrix(projScreen, camera.coordinateSystem);
                list.init();
                for (const sprite of sprites) {
                    const { size, stretch } = sprite.userData;
                    const [sx, sy, sz] = stretch;
                    const reach = size + 0.5 * Math.sqrt(sx * sx + sy * sy + sz * sz);
                    sphere.center.setFromMatrixPosition(sprite.matrixWorld);
                    sphere.radius = reach * 1.5;
                    if (!frustum.intersectsSphere(sphere)) continue;
                    v.setFromMatrixPosition(sprite.matrixWorld).applyMatrix4(projScreen);
                    list.push(sprite, sprite.geometry, sprite.material, 0, v.z, null, camera);
                }
                list.sort(null, null);
                list.finish();
                return list.transparent.length;
            },
        };
    },
};

// A lantern-lit town's lamps assigned to clusters. three.js has no clustering (it hands every light
// to every material), so it has no side.
function lightsSide(name) {
    return {
        // `Culler.cullLights` (the camera's frustum against each light's bounding sphere; no
        // shadows, so no screen sizes), then `WorldClusters.update` as the clustered renderer runs
        // it each frame: collect the lights visible this frame, bound them, list each in the
        // world-space cells its box covers, pack each light's data. A lamp out of integra's reach
        // is skipped where the lights are culled, as integra's frame does not list it. Cells:
        // 32×8×32 (integra's grid has 24×14×24 clusters); at most integra's CLUSTER_LIGHTS a cell.
        playcanvas: (p, { pc, device, ...ctx }) => {
            const s = scene(ctx, name);
            const viewProj = playcanvasViewProj(pc, s.camera);
            const eye = new pc.Vec3(...s.camera.eye);
            const reach2 = s.reach * s.reach;
            const frustum = new pc.Frustum();
            const params = new pc.LightingParams(false, device.maxTextureSize ?? 4096, () => {});
            params.cells = new pc.Vec3(32, 8, 32);
            params.maxLightsPerCell = 64;
            params.maxLights = 2048;
            params.shadowsEnabled = false;
            params.cookiesEnabled = false;
            const clusters = new pc.WorldClusters(device);
            const lights = s.lights.map((l) => {
                const light = new pc.Light(device, true);
                light.type = pc.LIGHTTYPE_OMNI;
                light.enabled = true;
                light.attenuationEnd = l.r;
                light.color = new pc.Color(1, 0.7, 0.4);
                const node = new pc.GraphNode();
                node.setPosition(...l.p);
                light._node = node;
                return light;
            });
            const sphere = new pc.BoundingSphere();
            return {
                run() {
                    frustum.setFromMat4(viewProj);
                    let visible = 0;
                    for (const light of lights) {
                        light.visibleThisFrame = false;
                        if (light.enabled) {
                            light.getBoundingSphere(sphere);
                            if (sphere.center.distanceSq(eye) < reach2 && frustum.containsSphere(sphere)) {
                                light.visibleThisFrame = true;
                                visible++;
                            }
                        }
                    }
                    clusters.update(lights, params);
                    return visible;
                },
                notes() {
                    let listings = 0;
                    let most = 0;
                    for (const c of clusters.counts) {
                        listings += c;
                        most = Math.max(most, c);
                    }
                    return { listings, most_in_a_cell: most };
                },
            };
        },
    };
}

export default {
    'render.cull': cull,
    'render.cull_shadowed': cullShadowed,
    'render.cull_shadowed_retained': cullShadowed,
    'render.particles': particles,
    'render.lights': lightsSide('render.lights'),
    'render.lights_1024': lightsSide('render.lights_1024'),
};
