// The CSV writers use simple shot names, no quoted fields. Missing GPU samples
// stay absent. A long interval always contributes to wall time.
import fs from 'node:fs'
import assert from 'node:assert/strict'
import path from 'node:path'

const folder = process.argv[2]
const read = file => fs.readFileSync(path.join(folder, file), 'utf8')
function rows(file) {
    const [header, ...lines] = read(file).trim().split(/\r?\n/)
    const keys = header.split(',')
    return lines.map(line => {
        const fields = line.split(',')
        assert.equal(fields.length, keys.length, file)
        return Object.fromEntries(keys.map((key, i) => {
            if (key === 'shot' || key === 'pass') return [key, fields[i]]
            if (key === 'gpu_ms' && fields[i] === '') return [key, null]
            const value = Number(fields[i])
            assert.ok(fields[i] !== '' && Number.isFinite(value), file + ' invalid ' + key)
            return [key, value]
        }))
    })
}
const mean = xs => xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null
const series = (rs, key) => rs.map(r => r[key]).filter(Number.isFinite)
const average = (rs, key) => mean(series(rs, key))
const range = xs => {
    if (!xs.length) return null
    const sorted = xs.toSorted((a, b) => a - b)
    const mid = Math.floor(xs.length / 2)
    const median = xs.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2
    return { count: xs.length, min: sorted[0], median, max: sorted.at(-1) }
}
function load(file, withWork) {
    const frames = rows(file)
    if (!withWork) return frames
    const work = rows(file.replace(/\.csv$/, '.work.csv'))
    assert.equal(work.length, frames.length)
    for (const [i, frame] of frames.entries()) {
        assert.equal(frame.shot, work[i].shot)
        assert.equal(frame.frame, work[i].frame)
        Object.assign(frame, work[i])
    }
    return frames
}
function pacing(runs) {
    const intervals = [], counts = [], slow = []
    let n = 0
    for (const frames of runs) {
        n += frames.length
        let last = null, elapsed = 0
        for (const [i, row] of frames.entries()) {
            if (i && row.shot !== frames[i-1].shot) last = null
            elapsed += row.interval_ms
            if (row.interval_ms < 100) continue
            slow.push(row)
            // Exclude shot transitions, which include unmeasured loading and warmup.
            if (last !== null) {
                intervals.push(elapsed)
                counts.push(i - last)
            }
            last = i
            elapsed = 0
        }
    }
    const acquireOver100 = runs[0]?.[0]?.acquire === undefined ? null : slow.filter(f => f.acquire >= 100).length
    return { frames: n, stalls: slow.length, acquireOver100,
        below100Ms: average(runs.flat().filter(f => f.interval_ms < 100), 'interval_ms'),
        slowIntervalMs: range(series(slow, 'interval_ms')), slowAcquireMs: range(series(slow, 'acquire')),
        slowGpuMs: range(series(slow, 'gpu_ms')), betweenStallsMs: range(intervals), betweenStallsFrames: range(counts) }
}

function archive() {
    const files = fs.readdirSync(folder, {recursive:true}).map(s => s.replaceAll('\\', '/'))
    const logs = files.filter(f => /^(current|closer|control|stream|variants|single)\/\w+\.work\.csv$/.test(f))
    const integra = logs.map(f => load(f.replace('.work.csv', '.csv'), true))
    const godot = names => names.map(name => load(name + '.csv', false))
    return {
        integraVulkan: pacing(integra),
        godotVulkan: pacing(godot(['control/mobile','single/aspect','single/mobile2','stream/start','stream/middle','stream/end'])),
        godotGL: pacing(godot(['variants/aspect','control/g1','control/g2'])),
    }
}

function replay() {
    const names = fs.readdirSync(folder).filter(f => f.endsWith('.work.csv')).map(f => f.split('.')[0])
    const full = process.argv[3] === '--full'
    const pair = process.argv[3] === '--pair'
    if (fs.existsSync(path.join(folder, 'times.txt'))) {
        const scheduled = read('times.txt').trim().split(/\r?\n/).map(line => line.split(' ')[0])
        assert.deepEqual(names.toSorted(), scheduled.toSorted(), 'incomplete replay')
    }
    const frames = Object.fromEntries(names.map(name => [name, load(name + '.csv', true)]))
    const poses = rs => rs.map(({shot,frame}) => [shot,frame])
    const geometry = rs => rs.map(({draws,triangles}) => [draws,triangles])
    const passes = name => rows(name+'.passes.csv').map(({shot,pass,draws,triangles}) => [shot,pass,draws,triangles])
    const logs = Object.fromEntries(names.map(name => [name, read(name + '.log')]))
    const pixels = name => [...logs[name].matchAll(/^PIXELS (\S+) (\d+) ([0-9a-f]{16})$/gm)].map(m => m.slice(1))
    const reference = pixels('old')
    assert.equal(frames.old.length, 2448)
    const lengths = new Map()
    for (const {shot,frame} of frames.old) {
        assert.equal(frame, lengths.get(shot) ?? 0, 'missing or repeated frame in ' + shot)
        lengths.set(shot, frame + 1)
    }
    assert.equal(lengths.size, 16)
    const checkpoints = [...lengths].flatMap(([shot,n]) => [1,2,3].map(q => [shot, String(Math.floor(q*n/4))]))
    assert.deepEqual(reference.map(m => m.slice(0,2)), checkpoints, 'reference image poses')
    const settings = logs.old.match(/^SETTINGS .+$/m)?.[0]
    assert.ok(settings?.includes('msaa: true') && settings.includes('occlusion_culling: true'))
    assert.ok(settings.includes('ambient_occlusion: ' + full), 'wrong replay preset')
    const chunkBaseline = /^CHUNKS /m.test(logs.old)
    // Submission may change what is listed: a renderer is held to its own first run.
    const peer = chunkBaseline || pair ? 'filtered' : 'gate'
    assert.equal(passes('old').filter(([,pass]) => pass === 'prepass').length, chunkBaseline && !full ? 0 : 16)
    if (full) {
        assert.ok(frames.filtered)
    } else {
        assert.ok(frames.filtered && (pair || (frames.gate && frames.wide && frames.pages)), 'missing lighter variant')
        // Against a chunk baseline the passes stay the same, but not what is submitted in them.
        const listed = rs => chunkBaseline ? rs.map(([shot,pass]) => [shot,pass]) : rs
        assert.deepEqual(listed(passes(pair ? 'filtered' : 'gate')), listed(passes('old').filter(([,pass]) => pass !== 'prepass')), 'unexpected pass changes')
    }
    const result = {}
    for (const [name, data] of Object.entries(frames)) {
        const window = /^(window|drain|mailbox)/.test(name)
        const log = logs[name]
        assert.equal(log.match(/^SETTINGS .+$/m)?.[0], settings, name + ' settings changed')
        assert.deepEqual([...log.matchAll(/^FRAME (\S+) \(1920, 1080\) /gm)].map(m => m[1]), [...lengths.keys()], name)
        assert.deepEqual(poses(data), poses(frames.old), name)
        const base = name.startsWith('old') ? 'old' : full ? 'filtered' : peer
        const geometryChanges = geometry(data).filter(([draws,triangles],i) =>
            draws !== frames[base][i].draws || triangles !== frames[base][i].triangles).length
        if (!window) {
            assert.equal(series(data, 'gpu_ms').length, data.length, name + ' missing GPU samples')
            if (full) {
                // GPU-cull counts for the grove come from asynchronous readbacks.
                assert.deepEqual(data.map(r => r.draws), frames[base].map(r => r.draws), name + ' draw changes')
                const topology = key => passes(key).map(([shot,pass]) => [shot,pass])
                assert.deepEqual(topology(name), topology(base), name)
            } else {
                assert.equal(geometryChanges, 0, name + ' geometry changes')
                assert.deepEqual(passes(name), passes(base), name)
            }
        }
        const hashes = pixels(name)
        assert.equal(hashes.length, window ? 0 : reference.length, name)
        let matches = 0
        for (const [i, [shot,frame,hash]] of hashes.entries()) {
            assert.deepEqual([shot,frame], reference[i].slice(0,2))
            if (hash === reference[i][2]) matches++
        }
        if (!window && matches !== reference.length) process.exitCode = 1
        const diffs = [...log.matchAll(/^DIFF (\S+) (\d+) (\d+) (\d+) (\d+) (\d+)/gm)]
        if (!window) {
            assert.deepEqual(diffs.map(m => m.slice(1,3)), checkpoints, name + ' incomplete RGB checks')
            if (diffs.some(m => Number(m[3]) !== 0)) process.exitCode = 1
        }
        const chunks = [...log.matchAll(/^CHUNKS (\S+) \((\d+), (\d+)\)/gm)]
        if (/^(wide|pages|filtered)/.test(name) || (chunkBaseline && name.startsWith('old'))) {
            assert.equal(chunks.length, 16, name + ' missing midpoint probes')
            assert.ok(chunks.some(m => Number(m[2]) > 0), name + ' did not group chunk draws')
        }
        result[name] = { wallMs: average(data,'interval_ms'), cpuWorkMs: average(data,'work'), prepareMs: average(data,'prepare'),
            encoderFinishMs: average(data,'finish'), gpuMs: average(data,'gpu_ms'), gpuSamples: series(data,'gpu_ms').length,
            draws: average(data,'draws'), triangles: average(data,'triangles'), waitMs: average(data,'wait'),
            acquireMs: average(data,'acquire'), presentMs: average(data,'present'),
            midpointRuns: mean(chunks.map(m => Number(m[2]))), midpointDrawsInRuns: mean(chunks.map(m => Number(m[3]))),
            changedPixels: diffs.length ? diffs.reduce((total,m) => total + Number(m[3]), 0) : null,
            aboveTwo: diffs.length ? diffs.reduce((total,m) => total + Number(m[4]), 0) : null,
            maxRgbError: diffs.length ? Math.max(...diffs.map(m => Number(m[5]))) : null,
            geometryChanges, exactImages: window ? null : matches, ...pacing([data]) }
    }
    return result
}
console.log(JSON.stringify(process.argv[3] === '--audit' ? archive() : replay(), null, 2))
