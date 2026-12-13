//! Effects' mesh particles (`integra_vfx`'s `debris` layers): real meshes thrown by an effect,
//! drawn as the scene's own textured static meshes ([`Shading::Textured`]: lit, shadowed, their
//! scans' maps), one transient batch per piece and level of detail a frame.
//!
//! - **The pieces** ([`VfxPieces`]): each piece's levels of detail (`integra_model::scan`, finest
//!   first) uploaded once as textured meshes sampling its maps, by the piece's place in the
//!   effect library.
//! - **A frame's debris** ([`VfxDebris`]: a piece, a level, an instance placing it) is sorted into
//!   runs of one mesh each and handed over as [`MeshBatch::Transient`]s ([`VfxPieces::batches`]),
//!   alongside the frame's other meshes.
//! - **Glowing** ([`MeshInstance::glowing`]): a hot piece's cracks glow (static_mesh.wgsl
//!   `fs_textured`), yellow-white at its hottest, cooling through orange to a dull red, most in
//!   the darkest of its scan's colour (its cracks and pits) and a little over its crust.

use crate::{MeshBatch, MeshId, MeshInstance, Prepared, Renderer, SurfaceMapsId};

/// One piece of debris this frame: the library's piece, its level of detail, and its instance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxDebris {
    pub piece: u32,
    pub level: u32,
    pub instance: MeshInstance,
}

impl MeshInstance {
    /// It glowing as hot rock does, `glow` times its own light (0: cold). Kept in the transform's w
    /// row (as [`MeshInstance::dissolved`]); only a textured mesh's shading reads it.
    pub fn glowing(self, glow: f32) -> MeshInstance {
        let mut out = self;
        out.transform[2][3] = glow.max(0.0);
        out
    }
}

/// Every piece of an effect library uploaded: by the piece's place in the library, its levels
/// (finest first) and its maps. A piece not (yet) uploaded draws nothing.
#[derive(Default)]
pub struct VfxPieces {
    pieces: Vec<Option<(Vec<MeshId>, SurfaceMapsId)>>,
}

impl VfxPieces {
    /// Upload piece `index` from its baked scan (`integra_model::scan::bake`), replacing what it
    /// had. Fails where its maps cannot be uploaded.
    pub fn upload(
        &mut self,
        renderer: &mut Renderer,
        index: usize,
        baked: &mut integra_model::Baked,
    ) -> Result<(), String> {
        let maps = Prepared::new(baked.textures.take(), None);
        let maps = renderer.upload_surface_maps(&maps).ok_or("no maps")?;
        let meshes: Vec<MeshId> = crate::scan_levels(baked)
            .into_iter()
            .filter_map(|(vertices, indices)| renderer.upload_textured_mesh(&vertices, &indices, maps))
            .collect();
        if meshes.is_empty() {
            return Err("no levels".into());
        }
        if self.pieces.len() <= index {
            self.pieces.resize_with(index + 1, || None);
        }
        if let Some((old, maps)) = self.pieces[index].replace((meshes, maps)) {
            for mesh in old {
                renderer.remove_mesh(mesh);
            }
            renderer.remove_surface_maps(maps);
        }
        Ok(())
    }

    /// Whether piece `index` is uploaded.
    pub fn has(&self, index: usize) -> bool {
        self.pieces.get(index).is_some_and(Option::is_some)
    }

    /// Forget every piece: their maps went with a lost device (`Renderer::restores`), and they
    /// with them; upload them again.
    pub fn forget(&mut self) {
        self.pieces.clear();
    }

    /// The mesh drawing `piece` at `level` (its coarsest where it has fewer).
    fn mesh(&self, piece: u32, level: u32) -> Option<MeshId> {
        let (levels, _) = self.pieces.get(piece as usize)?.as_ref()?;
        levels.get(level as usize).or(levels.last()).copied()
    }

    /// `debris` as batches of the frame's meshes: its instances sorted into `instances`, a run per
    /// mesh. A piece not uploaded is left out.
    pub fn batches<'a>(&self, debris: &[VfxDebris], instances: &'a mut Vec<MeshInstance>) -> Vec<MeshBatch<'a>> {
        let mut placed: Vec<(MeshId, MeshInstance)> =
            debris.iter().filter_map(|d| self.mesh(d.piece, d.level).map(|mesh| (mesh, d.instance))).collect();
        // A run per mesh: sorted by which piece and level each is (one mesh each, the coarsest standing in for those missing).
        let key = |mesh: &MeshId| self.pieces.iter().flatten().flat_map(|(levels, _)| levels).position(|m| m == mesh);
        placed.sort_by_cached_key(|(mesh, _)| key(mesh));
        instances.clear();
        instances.extend(placed.iter().map(|(_, instance)| *instance));
        let mut runs: Vec<(MeshId, std::ops::Range<usize>)> = Vec::new();
        for (i, (mesh, _)) in placed.iter().enumerate() {
            match runs.last_mut() {
                Some((last, range)) if last == mesh => range.end = i + 1,
                _ => runs.push((*mesh, i..i + 1)),
            }
        }
        let instances: &'a [MeshInstance] = instances;
        runs.into_iter().map(|(mesh, range)| MeshBatch::Transient { mesh, instances: &instances[range] }).collect()
    }
}
