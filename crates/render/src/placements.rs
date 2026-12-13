//! Retained placement sets kept by the caller's own key from frame to frame ([`Placements`]): what
//! a scene gathers again now and then (the props near the eye, a feature's pieces as they move)
//! placed into the same sets it placed them in before, each sent to the GPU only where it changed.
//! A set the renderer let go of meanwhile (with its mesh, or an LOD set with the last of its: a
//! level made coarser in place of the mesh it was drawn whole with) is made again.

use std::collections::HashMap;
use std::hash::Hash;

use crate::{Lods, MeshId, MeshInstance, MeshInstancesId, Renderer};

/// Retained placement sets ([`Renderer::upload_mesh_instances`]) by the caller's key `K` (a mesh
/// and its occurrence, a layer's variant and level): each gathering places what it draws
/// ([`Placements::place`]), the sets it placed again written only where their placements changed
/// ([`Renderer::set_mesh_instances`] keeps a set that holds them already), one under a key it had
/// not placed (or placed of another mesh) made, and then lets go of the sets it did not place
/// ([`Placements::sweep`]). A set drawn at levels of detail is placed with [`Placements::place_lods`]
/// ([`Renderer::upload_lod_instances`]).
pub struct Placements<K> {
    sets: HashMap<K, Placed>,
    /// The gathering going on: a set placed in it is kept by the next sweep.
    round: u32,
}

struct Placed {
    /// Its mesh (none: an LOD set's).
    mesh: Option<MeshId>,
    id: MeshInstancesId,
    round: u32,
}

impl<K> Default for Placements<K> {
    fn default() -> Self {
        Placements { sets: HashMap::new(), round: 0 }
    }
}

impl<K: Hash + Eq> Placements<K> {
    /// Place `instances` of `mesh` under `key` in this gathering: its set, written where they
    /// changed (made where there was none, or one of another mesh).
    pub fn place(
        &mut self,
        renderer: &mut Renderer,
        key: K,
        mesh: MeshId,
        instances: &[MeshInstance],
    ) -> MeshInstancesId {
        let round = self.round;
        match self.sets.get_mut(&key) {
            Some(placed) if placed.mesh == Some(mesh) && renderer.holds_mesh_instances(placed.id) => {
                renderer.set_mesh_instances(placed.id, instances);
                placed.round = round;
                placed.id
            }
            found => {
                if let Some(other) = found {
                    renderer.remove_mesh_instances(other.id);
                }
                let id = renderer.upload_mesh_instances(mesh, instances);
                self.sets.insert(key, Placed { mesh: Some(mesh), id, round });
                id
            }
        }
    }

    /// Place `instances` drawn at `lods`' levels under `key` in this gathering: its LOD set,
    /// its levels and placements written where they changed (made where there was none, or a set
    /// of one mesh).
    pub fn place_lods(
        &mut self,
        renderer: &mut Renderer,
        key: K,
        lods: &Lods,
        instances: &[MeshInstance],
    ) -> MeshInstancesId {
        let round = self.round;
        match self.sets.get_mut(&key) {
            Some(placed) if placed.mesh.is_none() && renderer.holds_mesh_instances(placed.id) => {
                renderer.set_lods(placed.id, lods);
                renderer.set_mesh_instances(placed.id, instances);
                placed.round = round;
                placed.id
            }
            found => {
                if let Some(other) = found {
                    renderer.remove_mesh_instances(other.id);
                }
                let id = renderer.upload_lod_instances(lods, instances);
                self.sets.insert(key, Placed { mesh: None, id, round });
                id
            }
        }
    }

    /// End the gathering: every set not placed in it let go of.
    pub fn sweep(&mut self, renderer: &mut Renderer) {
        let round = self.round;
        self.sets.retain(|_, placed| {
            let kept = placed.round == round;
            if !kept {
                renderer.remove_mesh_instances(placed.id);
            }
            kept
        });
        self.round = round.wrapping_add(1);
    }

    /// Let go of every set (the scene's meshes go).
    pub fn clear(&mut self, renderer: &mut Renderer) {
        for placed in self.sets.values() {
            renderer.remove_mesh_instances(placed.id);
        }
        self.sets.clear();
    }

    /// Every set held.
    pub fn ids(&self) -> impl Iterator<Item = MeshInstancesId> + '_ {
        self.sets.values().map(|placed| placed.id)
    }

    /// How many sets are held.
    pub fn len(&self) -> usize {
        self.sets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, Shading};

    fn cube(renderer: &mut Renderer) -> MeshId {
        let data = crate::mesh::cube();
        let vertices: Vec<crate::MeshVertex> =
            data.vertices.iter().map(|v| crate::MeshVertex::new(v.position, v.normal, [0.5; 3])).collect();
        let indices: Vec<u32> = data.indices.iter().map(|&i| i as u32).collect();
        renderer.upload_mesh(&vertices, &indices, Shading::Bark)
    }

    fn at(x: f32) -> MeshInstance {
        let mut transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        transform[3][0] = x;
        MeshInstance { transform, color: [1.0; 4] }
    }

    /// A key placed again keeps its set (its placements written over), one placed of another mesh
    /// gets a set of that mesh, and a sweep lets go of every set not placed since the last.
    #[test]
    fn sets_are_kept_by_key_and_those_not_placed_let_go() {
        let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(8, 8, settings)) else { return };
        let (a, b) = (cube(&mut renderer), cube(&mut renderer));
        let mut sets = Placements::default();
        let first = sets.place(&mut renderer, 1, a, &[at(0.0)]);
        let other = sets.place(&mut renderer, 2, a, &[at(1.0), at(2.0)]);
        sets.sweep(&mut renderer);
        assert_eq!(sets.len(), 2);
        let again = sets.place(&mut renderer, 1, a, &[at(0.0), at(3.0)]);
        assert_eq!(again, first, "the same key, the same set");
        assert_eq!(renderer.mesh_instance_count(first), 2, "written over");
        sets.sweep(&mut renderer);
        assert_eq!(sets.len(), 1, "the key not placed let go");
        assert_eq!(renderer.mesh_instance_count(other), 0, "and its set with it");
        let moved = sets.place(&mut renderer, 1, b, &[at(0.0)]);
        assert_ne!(moved, first, "another mesh, another set");
        assert_eq!(renderer.mesh_instance_count(first), 0, "the old one let go");
        // Drawn at levels of detail: a set of its own, kept as its levels change.
        let lods = |until: f32| Lods::new(vec![crate::Level::new(vec![a], until), crate::Level::new(vec![b], 100.0)]);
        let levelled = sets.place_lods(&mut renderer, 1, &lods(5.0), &[at(0.0), at(9.0)]);
        assert_ne!(levelled, moved, "a set of one mesh gives way to an LOD set");
        assert_eq!(sets.place_lods(&mut renderer, 1, &lods(8.0), &[at(0.0)]), levelled, "kept as its levels change");
        assert_eq!(renderer.mesh_instance_count(levelled), 1);
        let plain = sets.place(&mut renderer, 1, a, &[at(0.0)]);
        assert_ne!(plain, levelled);
        assert_eq!(renderer.mesh_instance_count(levelled), 0, "and the other way round");
        sets.clear(&mut renderer);
        assert!(sets.is_empty() && renderer.mesh_instance_count(moved) == 0);
    }

    /// An LOD set drawn whole, its mesh released once coarser levels are made in its place (matter
    /// drawn coarser with distance), is let go of by the renderer: placed again at its new levels,
    /// it is made again rather than written into a set that is gone.
    #[test]
    fn a_set_let_go_of_with_its_mesh_is_made_again() {
        let settings = Settings { shadow_resolution: 64, image_samples: 1, ..Settings::default() };
        let Ok(mut renderer) = pollster::block_on(Renderer::headless(8, 8, settings)) else { return };
        let (whole, near, far) = (cube(&mut renderer), cube(&mut renderer), cube(&mut renderer));
        let mut sets = Placements::default();
        let drawn = sets.place_lods(&mut renderer, 7, &Lods::new(vec![crate::Level::new(vec![whole], f32::INFINITY)]), &[at(0.0)]);
        sets.sweep(&mut renderer);
        renderer.remove_mesh(whole);
        assert!(!renderer.holds_mesh_instances(drawn), "the set went with its only mesh");
        let levels = Lods::new(vec![crate::Level::new(vec![near], 20.0), crate::Level::new(vec![far], f32::INFINITY)]);
        let again = sets.place_lods(&mut renderer, 7, &levels, &[at(0.0)]);
        assert_ne!(again, drawn, "made again");
        assert!(renderer.holds_mesh_instances(again));
        assert_eq!(renderer.mesh_instance_count(again), 1);
    }
}
