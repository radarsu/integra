// The GZF adapter supplies its own windows. Avoid the randomized glass colour
// when the window frame or pane gives it zero weight. Keep the original ramps.
import fs from 'node:fs'
import assert from 'node:assert/strict'
const path = 'head/crates/render/src/shaders/static_mesh.wgsl'
const shader = fs.readFileSync(path, 'utf8')
const result = shader.replace(/        let glint=fract\(.*\n        let glass=mix\(.*;/, block =>
    '        var glass=vec3f(0.);\n        if frame>0. && panel>0. {\n' +
    block.replace('let glass=', 'glass=').split('\n').map(l => '    ' + l).join('\n') + '\n        }')
assert.notEqual(result, shader)
fs.writeFileSync(path, result)
