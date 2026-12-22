//! What the renderer was given, kept to put it on a new device ([`Renderer::take_over`]).
//!
//! A browser may take the GPU away (a lost WebGL2 context, a lost WebGPU device: a driver reset, a
//! tab in the background too long) and everything on it goes with it. The renderer keeps what it
//! made each thing from, so a renderer built on a new device takes over from the lost one: every
//! id it handed out ([`ModelId`], [`MeshId`], [`MeshInstancesId`], [`BoxSetId`], [`BladesId`],
//! [`DecalsId`], [`ProbesId`], [`WeatheringId`], the VFX library's books) names the same thing on
//! the new one, and nothing its caller holds needs uploading again. What it keeps, as compactly as
//! it went to the GPU:
//!
//! - models uploaded with [`Renderer::upload_model`]: their vertices, indices (hair cards last),
//!   cloth triangles, strands, decal atlas and surface maps (not their skeleton);
//! - static meshes and buildings: their vertices as they went to the GPU (packed, *Vertex formats*
//!   in `static_mesh`), or, for a small rigid mesh, the vertices its merged sets are made from
//!   (kept for merging anyway), and their indices;
//! - impostors: the meshes they were baked from, baked again once the world's passes are in
//!   ([`Renderer::world_ready`]), a few a frame (they draw nothing meanwhile);
//! - placement sets, box sets, blade fields, decals, probes (as lit) and weatherings: what they
//!   keep on the CPU anyway (their stored order, their clusters, their tables), and blade fields
//!   their blades as packed;
//! - the maps' grounds, baked again (ground_cache.rs);
//! - the VFX library but its layers.
//!
//! What it does not keep is texture data decoded from files the caller can have again, the bulk of
//! what it holds (a character's look's maps alone may be tens of megabytes): models uploaded with
//! [`Renderer::upload_prepared`], surface maps ([`Renderer::upload_surface_maps`]) with every
//! textured mesh sampling them (and every placement set of those), and the VFX library's layers;
//! nor a mesh its caller makes again itself from what it keeps, which it says
//! ([`Renderer::release_source`]: a merge of meshes it holds, so the two do not hold it twice).
//! Those are lost with the device: their ids draw nothing on the renderer that took over (a
//! layer reads as not in). Their caller uploads them again (new ids, the lost ones released)
//! once it sees [`Renderer::restores`] change. An [`Inset`] is the caller's own and goes with
//! its device.

use super::*;
use crate::static_mesh::MeshSource;

/// Impostors baked again a frame at most, after a renderer took over (`Renderer::rebake`).
const REBAKES_PER_FRAME: usize = 4;

impl Renderer {
    /// Take over from `lost`, a renderer whose device or context was lost (see `keep.rs`): every
    /// model, mesh, shattered mesh, placement set, box set, blade field, decal set, probe set and weathering it
    /// was given and kept is made again on this renderer's device under the same id, and its VFX
    /// library uploaded again (none of its layers in). Call it on a renderer fresh from
    /// [`Renderer::new`] (or `new_preview`, `headless`), with the settings `lost` had, before
    /// anything is uploaded to it. What was not kept is lost (see [`Renderer::restores`]).
    pub fn take_over(&mut self, lost: Renderer) {
        assert!(self.models.is_empty(), "a renderer takes over before anything is uploaded to it");
        if lost.baked.leaves {
            self.ensure_leaf_cards();
        }
        let Renderer {
            models,
            kept_models,
            meshes,
            shatters,
            box_sets,
            blades,
            decals,
            indirect,
            weatherings,
            vfx,
            restores,
            ground_cache,
            mut rebake,
            ..
        } = lost;
        self.take_over_lands(ground_cache);
        self.models = kept_models.iter().map(|source| source.as_ref().map(|s| self.make_model(s))).collect();
        drop(models);
        self.kept_models = kept_models;
        rebake.extend(self.meshes.take_over(&self.device, &self.queue, meshes));
        self.rebake = rebake;
        self.shatters.take_over(&self.device, &self.queue, shatters);
        self.box_sets.take_over(&self.device, &self.queue, box_sets);
        self.blades.take_over(&self.device, &self.queue, blades);
        self.decals = decals;
        self.indirect.take_over(indirect);
        self.weatherings = weatherings.on_new_device();
        let most = self.settings.texture_size.min(self.settings.vfx_texture_size);
        self.vfx.take_over(&self.device, &self.queue, &vfx, most, self.caps.tier);
        self.restores = restores + 1;
        self.scene_key = None;
        self.rebake_some();
    }

    /// Let go of what mesh `mesh` is made again from on a new device (its vertices and indices),
    /// for one its caller makes again itself from what it keeps (a merge of meshes it holds), so
    /// both do not hold it: with a lost device it is lost, as a textured mesh is (it and every
    /// placement set of it draw nothing on the renderer that takes over), for its caller to upload
    /// again once [`Renderer::restores`] changes.
    pub fn release_source(&mut self, mesh: MeshId) {
        self.meshes.release_source(mesh);
    }

    /// How many times what this renderer holds has been put on a new device
    /// ([`Renderer::take_over`]): 0 on its first. Whoever uploads what the renderer does not keep
    /// ([`Renderer::upload_prepared`], [`Renderer::upload_surface_maps`] and the meshes made
    /// with them, VFX layers) watches it, and uploads those again when it changes.
    pub fn restores(&self) -> u32 {
        self.restores
    }

    /// The bytes the renderer keeps on the CPU only to put what it holds on a new device: the
    /// sources of its models, meshes and blade fields (what it keeps anyway, its placement and
    /// box sets, decals and probes, not counted).
    pub fn kept_bytes(&self) -> KeptBytes {
        let (meshes, buildings) = self.meshes.kept_bytes();
        KeptBytes {
            models: self.kept_models.iter().flatten().map(|m| m.bytes()).sum(),
            meshes,
            buildings,
            blades: self.blades.kept_bytes(),
        }
    }

    /// Bake again a few of the impostors a lost device took (once the world's passes are in): each
    /// as it was, from the meshes it was baked from; one some of whose parts are gone is let go.
    pub(crate) fn rebake_some(&mut self) {
        if self.rebake.is_empty() || !self.world_ready() {
            return;
        }
        for _ in 0..REBAKES_PER_FRAME {
            let Some(id) = self.rebake.pop() else { return };
            let Some(MeshSource::Impostor(parts)) = self.meshes.source(id) else { continue };
            let parts = parts.clone();
            if !parts.iter().all(|&p| self.meshes.drawn_in_bakes(p)) || self.bake(&parts, Some(id)).is_none() {
                self.meshes.remove(id);
            }
        }
    }
}

/// What a renderer keeps on the CPU for a new device ([`Renderer::kept_bytes`]), bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptBytes {
    /// Models uploaded whole: their vertices, indices, atlases, maps and strands.
    pub models: u64,
    /// Static meshes and buildings, as their vertices went to the GPU.
    pub meshes: u64,
    /// Of those, the buildings' ([`Shading::Built`]).
    pub buildings: u64,
    /// Blade fields, as packed.
    pub blades: u64,
}

impl KeptBytes {
    pub fn total(&self) -> u64 {
        self.models + self.meshes + self.blades
    }
}
