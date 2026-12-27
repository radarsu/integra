//! Where every field of the uniform blocks lies.
use super::*;
use std::mem::offset_of;

macro_rules! places {
    ($type:ty: $($field:ident)*) => {
        println!("{} {}", stringify!($type), size_of::<$type>());
        $(println!("    (\"{}\", {})", stringify!($field), offset_of!($type, $field));)*
    };
}

pub fn run() {
    places!(gpu::ViewUniform: view_proj inv_view_proj view eye viewport subject wind);
    places!(gpu::SceneUniform: sun_dir sun_color light_dir light_color zenith horizon ground sh cascades splits
        shadow texel params fog deck deck_clear clouds wind point_info points veil burns look weather weather2
        shelter air display balance clearing dim caster_info casters previous screen
        detail ground_water carried);
    places!(gpu::DrawUniform: model bones materials decals params strands recolor flash tag);
    places!(gpu::PostUniform: a grade balance ao speed rush tint engulf engulf2 slow slow_tint lens output impacts
        impact_chroma edge edge_tint contact contact_fade dim shafts local);
    println!("MeshInstance {} Instance {} VfxSprite {} VfxMesh {}", size_of::<MeshInstance>(), size_of::<Instance>(),
        size_of::<VfxSprite>(), size_of::<VfxMesh>());
}
