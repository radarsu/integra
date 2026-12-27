#!/usr/bin/env bash
# Makes a renderer that records out of a copy of the Rust one: every call that hands it something, and every frame, go
# to a file in the directory `INTEGRA_SCENE` names (`oracle/render/src/probe/scene.rs` says how). A game built against the
# copy writes its own scenes, and so do the copy's own tests; `scripts/oracle.sh render whole` and `blood run render --
# whole` then draw the same frames.
#   scripts/record-scenes.sh <copy of integra>
# The copy is changed, once; never this checkout.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
crate=$(cd "$1/crates/render" && pwd)
[ "$crate" != "$(cd "$here/../crates/render" && pwd)" ] || { echo "that is the checkout, not a copy" >&2; exit 1; }
[ ! -e "$crate/src/scene.rs" ] || { echo "it records already" >&2; exit 1; }

cp "$here/oracle/render/src/probe/scene.rs" "$crate/src/scene.rs"
# What the trails keep to themselves.
cp "$here/oracle/render/src/inside/trails.rs" "$crate/src/trails/oracle.rs"
echo 'pub(crate) mod oracle;' >> "$crate/src/trails.rs"
sed -i '0,/^mod /s//mod scene;\nmod /' "$crate/src/lib.rs"
perl -0pi -e 's|(\npub struct Renderer \{\n)|$1    tape: crate::scene::Tape,\n|; s|(let renderer = Renderer \{\n)|$1            tape: crate::scene::Tape::new(),\n|' "$crate/src/lib.rs"
sed -i '0,/^\[dependencies\]$/s//[dependencies]\nserde_json = { workspace = true }/; s/^\[features\]$/[features]\ndefault = ["serde"]/' "$crate/Cargo.toml"

# After the first line of a function: what it was called with.
says() { # file, function, number, arguments
    perl -0pi -e 'BEGIN { ($f, $op, $put) = (shift, shift, shift) }
        s/(\n    pub fn \Q$f\E\(.*?\{\n)/$1        self.tape.call(crate::scene::op::$op, |to| { $put });\n/s or die "no $f"' \
        "$2" "$3" "$4" "$crate/src/$1"
}
list() { echo "crate::scene::put_list($1, to);"; }
put() { for v in "$@"; do echo -n "crate::scene::Plain::put(&$v, to); "; done; }

says models.rs upload_model MODEL 'crate::scene::put_model(baked, &Prepared::of(baked), to)'
says models.rs upload_prepared MODEL 'crate::scene::put_model(baked, prepared, to)'
says models.rs release_model RELEASE_MODEL "$(put id)"
says models.rs set_model_maps MODEL_MAPS "$(put id) crate::scene::put_maps(maps, to);"
says models.rs upload_mesh MESH "$(list vertices) $(list indices) $(put shading)"
says models.rs upload_built BUILT "$(list vertices) $(list indices)"
says models.rs weathering WEATHERING "$(put '*weathering')"
says models.rs add_decals DECALS "$(list decals)"
says models.rs replace_decals REPLACE_DECALS "$(put id) $(list decals)"
says models.rs remove_decals REMOVE_DECALS "$(put id)"
says models.rs add_probes PROBES "$(put set)"
says models.rs remove_probes REMOVE_PROBES "$(put id)"
says models.rs upload_mesh_instances INSTANCES "$(put mesh) $(list instances)"
says models.rs upload_lod_instances LODS "$(put '*lods') $(list instances)"
says models.rs set_lods RELEVEL "$(put id '*lods')"
says models.rs set_mesh_instances SET_INSTANCES "$(put id) $(list instances)"
says models.rs write_mesh_instances WRITE_INSTANCES "$(put id first) $(list instances)"
says models.rs remove_mesh_instances REMOVE_INSTANCES "$(put id)"
says models.rs remove_mesh REMOVE_MESH "$(put mesh)"
says models.rs bake_impostor IMPOSTOR "$(list parts)"
says models.rs upload_blades BLADES "$(list blades)"
says models.rs remove_blades REMOVE_BLADES "$(put blades)"
says scenery.rs upload_surface_maps MAPS 'crate::scene::put_maps(prepared, to);'
says scenery.rs remove_surface_maps REMOVE_MAPS "$(put maps)"
says scenery.rs upload_textured_mesh TEXTURED "$(list vertices) $(list indices) $(put maps)"
says scenery.rs upload_layered_mesh LAYERED "$(list vertices) $(list indices) $(put base overlay) $(list uv2)"
says vfx.rs upload_vfx LIBRARY 'crate::scene::put_library(library, to);'
says vfx.rs upload_vfx_layer LAYER 'crate::scene::put_layer(layer, &data, to);'
says vfx.rs release_vfx_layer RELEASE_LAYER "$(put layer)"
says ground_cache.rs upload_land LAND "$(put land)"
says ground_cache.rs remove_land REMOVE_LAND "$(put land)"
says box_sets.rs upload_boxes BOXES "$(list boxes)"
says box_sets.rs set_boxes SET_BOXES "$(put id) $(list boxes)"
says box_sets.rs write_boxes WRITE_BOXES "$(put id first) $(list boxes)"
says box_sets.rs remove_boxes REMOVE_BOXES "$(put id)"
says panorama.rs set_sky_panorama PANORAMA "$(put width height) $(list pixels)"
says panorama.rs clear_sky_panorama NO_PANORAMA ""
for f in draw:false render_image:true; do
    perl -0pi -e 'BEGIN { ($f, $still) = split ":", shift } s/(\n    pub fn \Q$f\E\(.*?\{\n)/$1        self.tape.frame($still, &self.settings, self.size(), frame);\n/s or die' $f "$crate/src/encode.rs"
done
