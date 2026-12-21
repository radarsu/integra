// The port's materials cover part of a pixel for four tags alone (material.wgsl, raw.wgsl: 50, 52, 53 and
// 60). Tell the renderer the rest is opaque, so it draws it as it draws any solid scan
// (static_mesh.rs, *Solid draws*): without alpha to coverage, and its depth first. Run after
// adapter.mjs, on a renderer that has solid draws.
import fs from 'node:fs'
import assert from 'node:assert/strict'
const root = 'head/crates/render/src/'
const tags = '[50.0, 52.0, 53.0, 60.0]'
const edit = (file, ...pairs) => {
    let s = fs.readFileSync(root + file, 'utf8')
    for (const [a, b] of pairs) {
        assert.equal(s.split(a).length - 1, 1, `${file}: ${a}`)
        s = s.replace(a, () => b)
    }
    fs.writeFileSync(root + file, s)
}
edit('static_mesh.rs', ['    handed: std::collections::HashMap<usize, [bool; 2]>,',
    '    handed: std::collections::HashMap<usize, [bool; 2]>,\n    cutouts: std::collections::HashSet<usize>,'])
edit('static_mesh/culling.rs',
    ['                !leaving.fades(fades, sphere)', '                !leaving.fades(fades, sphere) && !cutouts.contains(&mesh)'],
    ['let (leaving, handed) = (self.leaving, &self.handed);', 'let (leaving, handed, cutouts) = (self.leaving, &self.handed, &self.cutouts);'])
edit('static_mesh/upload.rs',
    ['            handed: std::collections::HashMap::new(),',
        '            handed: std::collections::HashMap::new(),\n            cutouts: std::collections::HashSet::new(),'],
    ['        let (sampler, views) = (maps.sampler.clone(), maps.views.clone());\n',
        '        let (sampler, views) = (maps.sampler.clone(), maps.views.clone());\n        if gzf_cutout(vertices) {\n            self.cutouts.insert(self.meshes.len());\n        }\n'],
    ['impl StaticMeshes {\n    pub(crate) fn new(',
        `pub(super) fn gzf_cutout(vertices: &[MeshVertex]) -> bool {\n    vertices.iter().any(|v| ${tags}.contains(&v.params[2]))\n}\n\nimpl StaticMeshes {\n    pub(crate) fn new(`])
edit('static_mesh/chunks.rs',
    ['            let id = MeshId(meshes.meshes.len());\n            ids.push(id);\n',
        '            let id = MeshId(meshes.meshes.len());\n            ids.push(id);\n            if maps.is_some() && upload::gzf_cutout(vertices) {\n                meshes.cutouts.insert(id.0);\n            }\n'],
    // The port keeps its own data in a scan's sway slot, and moves only its cut-outs: a page of
    // either kind.
    ['v.sway == 0.0 && (scan || v.params[2] <= 1.5)))', `if scan { !${tags}.contains(&v.params[2]) } else { v.sway == 0.0 && v.params[2] <= 1.5 }))`],
    ['                        || ix.is_empty()\n',
        '                        || ix.is_empty()\n                        || (count > 0 && maps.is_some() && upload::gzf_cutout(v) != upload::gzf_cutout(vertices))\n'])
// The depth alone of vertex.wgsl's `vs_textured`, for what it does not move.
edit('shaders/static_mesh.wgsl', ['@vertex fn vs_textured_shadow(', `@vertex fn vs_textured_first(raw:TexturedIn)->@builtin(position) @invariant vec4f{
    let v=textured_in(raw);
    let world=(mat4x4f(v.m0,v.m1,v.m2,v.m3) * vec4f(v.position,1.)).xyz;
    return view.view_proj*vec4f(world,1.);
}
@vertex fn vs_textured_shadow(`])
