// The arena's scene for the JavaScript side: integra-frame-scene's formulas (`pose`, `transform`,
// `camera`, `churned`, bench/frame/scene/src/lib.rs) ported, over the scene's JSON
// (`frame-scene <count>` prints it; run.mjs stages it as scene-<count>.json). `check` holds the
// port to the scene's own `probe` answers before anything is drawn.

const MOTIONS = ['static', 'orbit', 'dynamic', 'churn'];

export const objectsMove = (motion) => motion === 'dynamic' || motion === 'churn';
export const cameraMoves = (motion) => motion !== 'static';

export async function load(count) {
  const response = await fetch(`scene-${count}.json`);
  if (!response.ok) throw new Error(`scene-${count}.json: ${response.status}`);
  const scene = await response.json();
  check(scene);
  return scene;
}

/** Object `i`'s translation and rotation (unit quaternion x, y, z, w) at `t`, into `out` (7 numbers). */
export function pose(scene, i, motion, t, out) {
  const time = objectsMove(motion) ? t : 0;
  const phase = scene.phase[i];
  const half = (scene.spin[i] * time + phase) * 0.5;
  const s = Math.sin(half);
  const a = 3 * i;
  out[0] = scene.position[a];
  out[1] = scene.position[a + 1] + scene.constants.bob * Math.sin(scene.constants.bob_rate * time + phase);
  out[2] = scene.position[a + 2];
  out[3] = scene.axis[a] * s;
  out[4] = scene.axis[a + 1] * s;
  out[5] = scene.axis[a + 2] * s;
  out[6] = Math.cos(half);
  return out;
}

/** Object `i`'s mesh → world matrix at `t`, column-major (translate · rotate · scale), into `m` at `offset`. */
export function transform(scene, i, motion, t, m, offset = 0) {
  // `pose`, inline: called for every object every frame.
  const time = objectsMove(motion) ? t : 0;
  const phase = scene.phase[i];
  const half = (scene.spin[i] * time + phase) * 0.5;
  const sin = Math.sin(half);
  const a = 3 * i;
  const px = scene.position[a];
  const py = scene.position[a + 1] + scene.constants.bob * Math.sin(scene.constants.bob_rate * time + phase);
  const pz = scene.position[a + 2];
  const x = scene.axis[a] * sin;
  const y = scene.axis[a + 1] * sin;
  const z = scene.axis[a + 2] * sin;
  const w = Math.cos(half);
  const s = scene.scale[i];
  m[offset] = (1 - 2 * (y * y + z * z)) * s;
  m[offset + 1] = 2 * (x * y + z * w) * s;
  m[offset + 2] = 2 * (x * z - y * w) * s;
  m[offset + 3] = 0;
  m[offset + 4] = 2 * (x * y - z * w) * s;
  m[offset + 5] = (1 - 2 * (x * x + z * z)) * s;
  m[offset + 6] = 2 * (y * z + x * w) * s;
  m[offset + 7] = 0;
  m[offset + 8] = 2 * (x * z + y * w) * s;
  m[offset + 9] = 2 * (y * z - x * w) * s;
  m[offset + 10] = (1 - 2 * (x * x + y * y)) * s;
  m[offset + 11] = 0;
  m[offset + 12] = px;
  m[offset + 13] = py;
  m[offset + 14] = pz;
  m[offset + 15] = 1;
  return m;
}

/** The camera at `t`: `{ eye, target, fovY, near, far }`. */
export function camera(scene, motion, t) {
  const time = cameraMoves(motion) ? t : 0;
  const angle = Math.PI / 4 + scene.constants.orbit_rate * time;
  const radius = 0.55 * scene.side;
  return {
    eye: [radius * Math.cos(angle), 0.3 * scene.side, radius * Math.sin(angle)],
    target: [0, 0, 0],
    fovY: scene.constants.fov_y,
    near: scene.constants.near,
    far: 4 * scene.side,
  };
}

/** The objects removed and made again in frame `frame` of a `churn` run: `[start, len]` (modulo count). */
export function churned(count, motion, frame) {
  if (motion !== 'churn') return [0, 0];
  const len = Math.max(Math.floor(count / 64), 1);
  return [((frame % 64) * len) % count, len];
}

/** The port against the scene's probe: throws on the first answer it does not reproduce. */
export function check(scene) {
  const { t, frame, motions } = scene.probe;
  const near = (a, b, what) => {
    if (Math.abs(a - b) > 1e-4 * Math.max(1, Math.abs(b))) throw new Error(`scene port: ${what}: ${a} ≠ ${b}`);
  };
  const m = new Float64Array(16);
  for (const probe of motions) {
    if (!MOTIONS.includes(probe.motion)) throw new Error(`scene port: unknown motion ${probe.motion}`);
    for (const { index, transform: want } of probe.objects) {
      transform(scene, index, probe.motion, t, m);
      want.flat().forEach((v, k) => near(m[k], v, `${probe.motion} object ${index} [${k}]`));
    }
    const view = camera(scene, probe.motion, t);
    probe.camera.eye.forEach((v, k) => near(view.eye[k], v, `${probe.motion} eye`));
    probe.camera.target.forEach((v, k) => near(view.target[k], v, `${probe.motion} target`));
    near(view.far, probe.camera.far, `${probe.motion} far`);
    const [start, len] = churned(scene.count, probe.motion, frame);
    if (start !== probe.churned[0] || len !== probe.churned[1]) throw new Error(`scene port: ${probe.motion} churned ${start},${len} ≠ ${probe.churned}`);
  }
}
