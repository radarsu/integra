// What a model's draw uniform holds (model.wgsl's group 1, the compute skinning's group 0:
// skin_pass.wgsl), and the flags of its vertices' `material`.

// As many as `MAX_BONES` of data/model.blood, two vec4 each in `Draw.bones`:
// meshes/skinning_tests.blood tests both.
const MAX_BONES: u32 = 64u;

// One model instance. Materials take four vec4 each:
//   [color.rgb, roughness], [outline.rgb, outline width], [metalness, subsurface, sheen, anisotropy],
//   [emissive, rim, coat, coat roughness]
// Decal rects are [u0, v0, u1, v1] in the atlas.
struct Draw {
    model: mat4x4<f32>,
    // Per bone, rotation and translation: see `skin_centre` in common.wgsl.
    bones: array<vec4<f32>, 128>,
    materials: array<vec4<f32>, 96>,
    decals: array<vec4<f32>, 8>,
    // x: 0 if the model has no textures, else 1 + the finest level of them it samples, counted from
    // the first its views bind (model.wgsl `surface_finest`); y: 1 if its cloth vertices come
    // posed (simulated); z: the share of it dissolved (`ModelInstance.dissolve`: 0 solid); w:
    // where its run of skinned vertices starts, in vertices (skin_pass.wgsl)
    params: vec4<f32>,
    // Strand hair (strands.wgsl): x material; y share of the strands drawn in view; z into shadows
    strands: vec4<f32>,
    // Per material, what its textures and strands are multiplied by (rgb: a tint over their baked
    // colour); in their w, one number after another, the figure's own light (light/balance.blood
    // `OwnLight.write`, model.wgsl `own_light`): three blows' (where each lands, how far it
    // reaches, the way it drives (octahedral; 2, 2: straight in), its light), then the rim's
    // light, the key's, and the brightest a blow may make the surface
    recolor: array<vec4<f32>, 24>,
    // The blows' light: rgb its colour (linear), w the strongest of them, 0..1 (0: none shows)
    flash: vec4<f32>,
    // x: the caller's tag for it (`Frame.tags`, 0 untagged), read by the tags pass only (tags.wgsl)
    tag: vec4<u32>,
};

const TEXTURED: u32 = 65536u;
// With TEXTURED: baked detail, whose base colour map multiplies the material colour (x4 range),
// so a recoloured material (a player's tint) keeps its detail.
const DETAIL: u32 = 262144u;
const DETAIL_RANGE: f32 = 4.0;
// With TEXTURED: a surface with a grain (`ig.model.FINE`): its relief goes on below the texel.
const FINE: u32 = 1048576u;
// A cloth vertex: with params.y set, already posed in model space by the cloth simulation.
const CLOTH: u32 = 524288u;
