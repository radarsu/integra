// Equivalent component payloads and sparse populations. three.js uses an application-maintained
// ID map (faster than its recursive getObjectById); PlayCanvas uses its built-in GUID index.
// Position arithmetic is rounded to f32 on both sides of the WebAssembly boundary.
import { Rng } from '../harness.mjs';

function presence(i, sparse, irregular) {
    if (!irregular) return [!sparse || i % 2 === 0, !sparse || i % 3 !== 0];
    let h = Math.imul(i, 2654435761) >>> 0;
    h = (h ^ (h >>> 16)) >>> 0;
    h = Math.imul(h, 2246822519) >>> 0;
    h = (h ^ (h >>> 13)) >>> 0;
    return [h % 100 < 50, (h >>> 8) % 100 < 67];
}
function make(engine, p, ctx) {
    const three = engine === 'three';
    const root = three ? new ctx.THREE.Object3D() : new ctx.pc.Entity('root', ctx.app);
    const objects = [], available = [], index = new Map(), rng = new Rng(1);
    for (let i = 0; i < p.entities; i++) {
        const at = [Math.fround(rng.range(-100, 100)), 0, Math.fround(rng.range(-100, 100))];
        const v = [Math.fround(rng.range(-5, 5)), 0, Math.fround(rng.range(-5, 5))];
        const [hasPosition, hasVelocity] = presence(i, p.sparse, p.irregular);
        const e = three ? new ctx.THREE.Object3D() : new ctx.pc.Entity(undefined, ctx.app);
        const data = three ? e.userData : e;
        data.hasPosition = hasPosition;
        data.velocity = hasVelocity ? (three ? new ctx.THREE.Vector3(...v) : new ctx.pc.Vec3(...v)) : undefined;
        data.health = { hp: i % 100, max: 100 };
        if (three) { e.position.set(...at); root.add(e); index.set(e.id, e); }
        else { e.setLocalPosition(...at); root.addChild(e); }
        objects.push(e);
        if (hasPosition) available.push(three ? e.id : e.getGuid());
    }
    const order = [], lookupRng = new Rng(7);
    for (let i = 0; i < 10000; i++) order.push(available[lookupRng.below(available.length)]);
    const position = e => three ? e.position : e.getLocalPosition();
    const run = () => {
        if (p.op === 'lookup') {
            let sum = 0;
            for (const id of order) sum += position(three ? index.get(id) : root.findByGuid(id)).x;
            return sum;
        }
        let sum = 0;
        for (const e of root.children) {
            const data = three ? e.userData : e;
            if (!data.hasPosition || !data.velocity) continue;
            const at = position(e), v = data.velocity;
            if (p.op === 'read') sum += Math.fround(at.x + v.x);
            else {
                const dt = Math.fround(1 / 60);
                const x = Math.fround(at.x + Math.fround(v.x * dt));
                const y = Math.fround(at.y + Math.fround(v.y * dt));
                const z = Math.fround(at.z + Math.fround(v.z * dt));
                if (three) at.set(x, y, z); else e.setLocalPosition(x, y, z);
                sum++;
            }
        }
        return sum;
    };
    // Before timing, check every position after seven updates, including nonmatching rows.
    if (p.op === 'mutate') {
        for (let r = 0; r < 7; r++) run();
        const initial = new Rng(1);
        for (let i = 0; i < objects.length; i++) {
            const at = [Math.fround(initial.range(-100, 100)), 0, Math.fround(initial.range(-100, 100))];
            const v = [Math.fround(initial.range(-5, 5)), 0, Math.fround(initial.range(-5, 5))];
            const [a, b] = presence(i, p.sparse, p.irregular);
            const expected = at.map((x, k) => {
                if (a && b) for (let r = 0; r < 7; r++) x = Math.fround(x + Math.fround(v[k] * Math.fround(1 / 60)));
                return x;
            });
            const actual = position(objects[i]);
            if ([actual.x, actual.y, actual.z].some((x, k) => x !== expected[k])) throw new Error(`position mismatch at ${i}`);
            if (three) actual.set(...at); else objects[i].setLocalPosition(...at);
        }
    }
    return { run, free() { if (!three) root.destroy(); } };
}
const ids = ['ecs.read_join_10k', 'ecs.read_join_100k', 'ecs.read_join_sparse_10k',
    'ecs.mutate_join_sparse_10k', 'ecs.mutate_join_10k', 'ecs.lookup_sparse_10k',
    'ecs.lookup_sparse_100k', 'ecs.lookup_irregular_10k', 'ecs.lookup_irregular_100k'];
export default Object.fromEntries(ids.map(id => [id, {
    three: (p, ctx) => make('three', p, ctx),
    playcanvas: (p, ctx) => make('playcanvas', p, ctx),
}]));
