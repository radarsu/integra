// The three.js side of the arena: three's WebGPURenderer (its WebGPU backend, never the WebGL
// fallback) drawing the arena's scene in one of two idioms, driven by the renderer's own animation
// loop (`setAnimationLoop`):
//
// - `three-mesh`: a THREE.Mesh per object over two shared geometries and eight shared
//   MeshStandardMaterials (a palette colour each): what most apps do. Moving objects get their
//   position and quaternion set each frame (three composes their matrices as it renders); `churn`
//   removes the churned meshes from the scene and adds new ones in their place.
// - `three-instanced`: an InstancedMesh a kind over one white MeshStandardMaterial, each instance's
//   colour set with setColorAt; moving objects have their matrices written into instanceMatrix each
//   frame (the scene's own transform, the same numbers Matrix4.compose makes); `churn` removes the
//   churned instances (the last instance moved into each one's slot, its colour with it) and appends
//   them again, so their colours are written again too.
//
// Both: roughness 0.8, metalness 0; the sun along the scene's SUN_DIRECTION and an ambient light of
// the BACKGROUND colour (scaled by π: three's Lambert divides by it, integra's sky light does not),
// the background that colour; AgX tone mapping into sRGB; 4× MSAA. `shadows`: the sun casts a
// 2048² shadow map (three's default PCF filter) fitted to cover the whole field.

import * as THREE from 'three/webgpu';
import { camera, churned, objectsMove, pose, transform } from './scene.js';

export async function create({ canvas, width, height, scene, motion, config, look, idiom, gpuTiming }) {
  const begun = performance.now();
  const renderer = new THREE.WebGPURenderer({ canvas, antialias: true, trackTimestamp: gpuTiming, powerPreference: 'high-performance' });
  await renderer.init();
  const initialized = performance.now();
  if (!renderer.backend.isWebGPUBackend) throw new Error('three.js is not on its WebGPU backend');
  renderer.setPixelRatio(1);
  renderer.setSize(width, height, false);
  renderer.toneMapping = THREE.AgXToneMapping;
  renderer.toneMappingExposure = look.three_exposure;
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  const shadows = config === 'shadows';
  if (!shadows && config !== 'lit') throw new Error(`config is lit or shadows, not ${config}`);
  renderer.shadowMap.enabled = shadows;

  const world = new THREE.Scene();
  const [br, bg, bb] = scene.constants.background;
  world.background = new THREE.Color().setRGB(br, bg, bb);
  world.add(new THREE.AmbientLight(new THREE.Color().setRGB(br, bg, bb), Math.PI));
  const sun = new THREE.DirectionalLight(0xffffff, look.sun);
  const [dx, dy, dz] = scene.constants.sun_direction;
  sun.position.set(-dx * scene.side, -dy * scene.side, -dz * scene.side);
  world.add(sun, sun.target);
  if (shadows) fitShadow(sun, scene, look);

  const geometries = ['cube', 'sphere'].map((name) => {
    const mesh = scene.meshes[name];
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(mesh.positions, 3));
    geometry.setAttribute('normal', new THREE.Float32BufferAttribute(mesh.normals, 3));
    geometry.setIndex(mesh.indices);
    return geometry;
  });
  const colors = scene.palette.map(([r, g, b]) => new THREE.Color().setRGB(r, g, b));
  const material = (color) => new THREE.MeshStandardMaterial({ color, roughness: 0.8, metalness: 0 });

  const view = new THREE.PerspectiveCamera(THREE.MathUtils.radToDeg(scene.constants.fov_y), width / height, scene.constants.near, 4 * scene.side);
  const update = idiom === 'three-mesh'
    ? meshes(world, scene, motion, geometries, colors.map(material), shadows)
    : instanced(world, scene, motion, geometries, material(new THREE.Color(1, 1, 1)), colors, shadows);

  // Where the start goes (its first frame's pipelines compile in that frame: the harness's first_frame_ms).
  const startup = { init_ms: initialized - begun, build_ms: performance.now() - initialized };
  let firstDoneMs = null;
  let updateMs = 0;
  const pool = () => renderer.backend.timestampQueryPool.render;
  const timed = new Set();
  return {
    start(callback) {
      renderer.setAnimationLoop(callback);
    },
    stop() {
      renderer.setAnimationLoop(null);
    },
    frame(t, k) {
      const begun = performance.now();
      update(t, k);
      updateMs = performance.now() - begun;
      const c = camera(scene, motion, t);
      view.position.set(c.eye[0], c.eye[1], c.eye[2]);
      view.lookAt(c.target[0], c.target[1], c.target[2]);
      renderer.render(world, view);
      if (k === 0) renderer.backend.device.queue.onSubmittedWorkDone().then(() => { firstDoneMs = performance.now(); });
      return renderer.info.frame;
    },
    /** Every render pass's timestamps of the frames resolved since the last time, summed per frame. */
    pollGpu(record) {
      if (!gpuTiming) return;
      renderer.resolveTimestampsAsync('render').then(() => {
        const sums = new Map();
        for (const [uid, ms] of pool()?.timestamps ?? []) {
          const frame = Number(uid.slice(uid.lastIndexOf(':f') + 2));
          sums.set(frame, (sums.get(frame) ?? 0) + ms);
        }
        for (const [frame, ms] of sums) {
          if (!timed.has(frame)) {
            timed.add(frame);
            record(frame, ms, null);
          }
        }
      });
    },
    /** The last frame's own work before the render call (the motion's math, written into three's objects), ms. */
    updateMs() {
      return updateMs;
    },
    firstDoneMs() { return firstDoneMs; },
    stats() {
      return { draws: renderer.info.render.drawCalls, triangles: renderer.info.render.triangles, frame_calls: renderer.info.render.frameCalls };
    },
    info() {
      const adapter = renderer.backend.device?.adapterInfo ?? {};
      return { adapter: `${adapter.vendor} ${adapter.architecture} ${adapter.description ?? ''}`.trim(), backend: 'WebGPU', three: THREE.REVISION,
        tone_mapping: 'AgX', shadow_type: shadows ? renderer.shadowMap.type : null, samples: renderer.samples, objects: world.children.length, startup };
    },
    passes() {
      return {};
    },
  };
}

/** The sun's orthographic shadow camera fitted round the whole field as the sun sees it. */
function fitShadow(sun, scene, look) {
  sun.castShadow = true;
  sun.shadow.mapSize.set(2048, 2048);
  sun.shadow.bias = look.three_shadow_bias;
  sun.shadow.normalBias = look.three_shadow_normal_bias;
  const eye = new THREE.OrthographicCamera();
  eye.position.copy(sun.position);
  eye.lookAt(0, 0, 0);
  eye.updateMatrixWorld();
  const half = scene.side / 2 + 1.5;
  const box = new THREE.Box3();
  for (const x of [-half, half]) for (const y of [0, 2.5]) for (const z of [-half, half]) {
    box.expandByPoint(new THREE.Vector3(x, y, z).applyMatrix4(eye.matrixWorldInverse));
  }
  const c = sun.shadow.camera;
  [c.left, c.right, c.bottom, c.top] = [box.min.x, box.max.x, box.min.y, box.max.y];
  [c.near, c.far] = [-box.max.z - 1, -box.min.z + 1];
  c.updateProjectionMatrix();
}

/** `three-mesh`: a Mesh per object. Answers the per-frame update. */
function meshes(world, scene, motion, geometries, materials, shadows) {
  const make = (i) => {
    const mesh = new THREE.Mesh(geometries[scene.kind[i]], materials[scene.color[i]]);
    mesh.scale.setScalar(scene.scale[i]);
    mesh.castShadow = mesh.receiveShadow = shadows;
    world.add(mesh);
    return mesh;
  };
  const objects = Array.from({ length: scene.count }, (_, i) => make(i));
  const p = new Float64Array(7);
  const set = (t) => {
    for (let i = 0; i < scene.count; i++) {
      pose(scene, i, motion, t, p);
      const o = objects[i];
      o.position.set(p[0], p[1], p[2]);
      o.quaternion.set(p[3], p[4], p[5], p[6]);
    }
  };
  set(0);
  if (!objectsMove(motion)) return () => {};
  return (t, k) => {
    const [start, len] = churned(scene.count, motion, k);
    for (let j = 0; j < len; j++) {
      const i = (start + j) % scene.count;
      world.remove(objects[i]);
      objects[i] = make(i);
    }
    set(t);
  };
}

/** `three-instanced`: an InstancedMesh a kind. Answers the per-frame update. */
function instanced(world, scene, motion, geometries, material, colors, shadows) {
  const kinds = [0, 1].map((kind) => {
    const members = [];
    for (let i = 0; i < scene.count; i++) if (scene.kind[i] === kind) members.push(i);
    const mesh = new THREE.InstancedMesh(geometries[kind], material, members.length);
    mesh.castShadow = mesh.receiveShadow = shadows;
    members.forEach((i, slot) => mesh.setColorAt(slot, colors[scene.color[i]]));
    world.add(mesh);
    return { mesh, live: members, slot: new Map(members.map((i, s) => [i, s])) };
  });
  const write = (t) => {
    for (const { mesh, live } of kinds) {
      const array = mesh.instanceMatrix.array;
      for (let s = 0; s < live.length; s++) transform(scene, live[s], motion, t, array, 16 * s);
      mesh.instanceMatrix.needsUpdate = true;
    }
  };
  write(0);
  for (const { mesh } of kinds) mesh.computeBoundingSphere();
  if (!objectsMove(motion)) return () => {};
  return (t, k) => {
    const [start, len] = churned(scene.count, motion, k);
    for (let j = 0; j < len; j++) {
      const i = (start + j) % scene.count;
      const { mesh, live, slot } = kinds[scene.kind[i]];
      // Removed: the last instance takes its slot.
      const s = slot.get(i);
      const last = live.pop();
      slot.delete(i);
      if (last !== i) {
        live[s] = last;
        slot.set(last, s);
        mesh.setColorAt(s, colors[scene.color[last]]);
      }
      // Made again: appended.
      slot.set(i, live.length);
      mesh.setColorAt(live.length, colors[scene.color[i]]);
      live.push(i);
      mesh.instanceColor.needsUpdate = true;
    }
    write(t);
  };
}

