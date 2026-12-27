//! Uploading static meshes, surface maps and placement sets, and changing or releasing them; blade
//! cards' vertices given the way across their card as they are uploaded.

use super::*;

/// The pattern code of a blade card ([`Shading::Foliage`]'s `params[2]`).
pub(super) const BLADE_PATTERN: f32 = 2.0;
/// A blade card's vertex carries, in the fraction of its pattern code, the way across the card
/// to the vertex opposite it (static_mesh.wgsl `blade_across`): in `ACROSS_TURNS` steps of a
/// turn about +Y, times `ACROSS_STEP` metres of length in [`ACROSS_LENGTHS`] steps (0: none).
pub(super) const ACROSS_TURNS: u32 = 128;
pub(super) const ACROSS_LENGTHS: u32 = 128;
pub(super) const ACROSS_STEP: f32 = 0.0005;

/// `vertices` with every blade card's vertex told the way to the one opposite it across the card
/// (the vertex of the same row, its `params[0]` one whole card-width apart), so the vertex
/// shader can keep a blade at least about a pixel wide seen from any side (static_mesh.wgsl
/// `widen_blade`); none if the mesh has no blade cards. Cards whose width is not level in the
/// mesh, or wider than the code holds, are left as they are. A mesh uploaded whole is told so as it
/// goes up; one written in runs (`Renderer::reserve_mesh`) by its caller, whole, before.
pub fn with_blade_partners(vertices: &[MeshVertex], indices: &[u32]) -> Option<Vec<MeshVertex>> {
    let blade = |v: &MeshVertex| v.params[2] == BLADE_PATTERN;
    if !vertices.iter().any(blade) {
        return None;
    }
    let mut out = vertices.to_vec();
    for tri in indices.as_chunks::<3>().0 {
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            let (va, vb) = (&vertices[a as usize], &vertices[b as usize]);
            if !blade(va) || !blade(vb) || va.params[1] != vb.params[1] || ((va.params[0] - vb.params[0]).abs() - 1.0).abs() > 1e-3 {
                continue;
            }
            let d = std::array::from_fn::<f32, 3, _>(|i| vb.position[i] - va.position[i]);
            let level = (d[0] * d[0] + d[2] * d[2]).sqrt();
            let steps = (level / ACROSS_STEP).round() as u32;
            if d[1].abs() > 0.05 * level || steps == 0 || steps >= ACROSS_LENGTHS {
                continue;
            }
            let turn = d[2].atan2(d[0]) / std::f32::consts::TAU;
            let q = ((turn * ACROSS_TURNS as f32).round() as i64).rem_euclid(ACROSS_TURNS as i64) as u32;
            // The opposite vertex's way back is half a turn round: exactly, in steps.
            for (vertex, q) in [(a, q), (b, (q + ACROSS_TURNS / 2) % ACROSS_TURNS)] {
                let code = q * ACROSS_LENGTHS + steps;
                out[vertex as usize].params[2] = BLADE_PATTERN + (code as f32 + 0.5) / (ACROSS_TURNS * ACROSS_LENGTHS) as f32;
            }
        }
    }
    Some(out)
}

/// Whether a mesh drawn with `shading` is made of [`MeshVertex`]es alone (no maps, no layers).
fn whole_vertices(shading: Shading) -> bool {
    matches!(shading, Shading::Plain | Shading::Ground | Shading::Stone | Shading::Bark | Shading::Foliage)
}

impl StaticMeshes {
    pub(crate) fn new(
        device: &wgpu::Device,
        tier: crate::Tier,
        packed: bool,
        pipeline_cache: Option<wgpu::PipelineCache>,
    ) -> Self {
        Self {
            packed_vertices: packed,
            culling: (tier >= crate::Tier::High).then(|| Culling::new(device, pipeline_cache)),
            groups: std::collections::HashMap::new(),
            maps: Vec::new(),
            revision: 0,
            shades: 0,
            meshes: Vec::new(),
            sways: Vec::new(),
            land_group: None,
            windy: false,
            rigid: 0,
            leaving: Leaving::NOTHING,
            handed: std::collections::HashMap::new(),
            bounds: Vec::new(),
            merge_sources: Vec::new(),
            sources: Vec::new(),
            retained: Vec::new(),
            instances: InstanceBuffer::new(device, "transient mesh instances"),
            view_cull: ViewCull::new(),
            buckets: Vec::new(),
            plans: Vec::new(),
            singles: culling::Singles::new(device),
            batch_draws: Vec::new(),
            order_scratch: Vec::new(),
            order: Vec::new(),
            by_mesh: Vec::new(),
            runs: Vec::new(),
            packed: Vec::new(),
            draws: Vec::new(),
            multi: None,
            depth_eye: [0.0; 3],
            lod_anchor: None,
            lod_moves: 0,
            main_bundle: None,
            first_bundle: None,
        }
    }
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[MeshVertex],
        indices: &[u32],
        shading: Shading,
    ) -> MeshId {
        assert!(indices.len().is_multiple_of(3));
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        assert!(shading != Shading::Built, "a built mesh is uploaded with `upload_built`");
        assert!(shading != Shading::Impostor, "an impostor is made by `bake_impostor`");
        assert!(shading != Shading::Textured, "a textured mesh is uploaded with `upload_textured_mesh`");
        assert!(shading != Shading::Layered, "a layered mesh is uploaded with `upload_layered_mesh`");
        let blades = (shading == Shading::Foliage).then(|| with_blade_partners(vertices, indices)).flatten();
        let vertices = blades.as_deref().unwrap_or(vertices);
        self.sways.push(vertices.iter().any(|v| v.sway > 0.0));
        self.bounds.push(bounding_sphere(vertices.iter().map(|v| v.position)));
        let merge = self.merge_source(vertices, indices, shading);
        let (mesh, source) = if merge.is_some() {
            // Its merge source keeps its vertices: what it is made again from.
            (self.mesh(device, queue, "static mesh", vertices, indices), MeshSource::Merged)
        } else {
            let bytes = self.gpu_vertices(vertices);
            let mesh = Mesh::new(device, queue, "static mesh", &bytes, indices);
            (mesh, MeshSource::Bytes { label: "static mesh", vertices: bytes, indices: indices.to_vec() })
        };
        self.meshes.push(Some((mesh, shading)));
        self.sources.push(Some(source));
        self.merge_sources.push(merge);
        MeshId(self.meshes.len() - 1)
    }

    pub(super) fn merge_source(
        &self,
        vertices: &[MeshVertex],
        indices: &[u32],
        shading: Shading,
    ) -> Option<Arc<MergeSource>> {
        // Bark varies by the original anchor; foliage/water animate. Keep their transforms intact.
        let mergeable = matches!(shading, Shading::Plain | Shading::Ground | Shading::Stone)
            && vertices.len() <= 1024
            && indices.len() <= 4096
            && vertices.iter().all(|v| v.sway == 0.0);
        mergeable.then(|| {
            Arc::new(MergeSource {
                vertices: vertices.to_vec(),
                indices: indices.to_vec(),
                plain: shading == Shading::Plain,
                packed: self.packed_vertices,
            })
        })
    }
    pub(crate) fn upload_built(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[BuiltVertex],
        indices: &[u32],
    ) -> MeshId {
        let id = self.reserve_built(device, queue, vertices, indices);
        self.write_built(queue, id, 0, vertices);
        id
    }

    /// A building mesh of `vertices` and `indices`, but for its vertices, still to be written
    /// ([`StaticMeshes::write_built`]).
    pub(crate) fn reserve_built(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[BuiltVertex],
        indices: &[u32],
    ) -> MeshId {
        let has = |bit: u32| vertices.iter().any(|v| v.dressing & bit != 0);
        let handed = [has(BuiltVertex::NEAR), has(BuiltVertex::STAND_IN)];
        if handed != [false; 2] {
            self.handed.insert(self.meshes.len(), handed);
        }
        let stride = self.built_stride();
        self.reserve(device, queue, Shading::Built, stride, vertices.iter().map(|v| v.position), false, indices)
    }

    /// A mesh of `vertices` and `indices` drawn with `shading`, but for its vertices, still to be
    /// written ([`StaticMeshes::write_mesh`]). Never merged with others, however small.
    pub(crate) fn reserve_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[MeshVertex],
        indices: &[u32],
        shading: Shading,
    ) -> MeshId {
        assert!(whole_vertices(shading), "a {shading:?} mesh is not made of plain vertices");
        let (sways, stride) = (vertices.iter().any(|v| v.sway > 0.0), self.vertex_bytes());
        self.reserve(device, queue, shading, stride, vertices.iter().map(|v| v.position), sways, indices)
    }

    /// Room for a mesh of vertices at `positions`, `stride` bytes each, and its `indices`.
    #[allow(clippy::too_many_arguments)]
    fn reserve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shading: Shading,
        stride: usize,
        positions: impl ExactSizeIterator<Item = [f32; 3]> + Clone,
        sways: bool,
        indices: &[u32],
    ) -> MeshId {
        assert!(indices.len().is_multiple_of(3));
        assert!(indices.iter().all(|&i| (i as usize) < positions.len()));
        let label = "reserved mesh";
        let bytes = vec![0; positions.len() * stride];
        let mesh = Mesh::reserved(device, queue, label, bytes.len() as u64, indices);
        self.meshes.push(Some((mesh, shading)));
        self.sources.push(Some(MeshSource::Bytes { label, vertices: bytes, indices: indices.to_vec() }));
        self.sways.push(sways);
        self.bounds.push(bounding_sphere(positions));
        self.merge_sources.push(None);
        MeshId(self.meshes.len() - 1)
    }

    /// The bytes a vertex of a building's mesh takes on the GPU.
    fn built_stride(&self) -> usize {
        if self.packed_vertices { size_of::<packed::PackedBuilt>() } else { size_of::<BuiltVertex>() }
    }

    /// Write `vertices` over building mesh `id`'s from `first` on, each where it was: only what it is
    /// shaded by may differ, so what was made of the mesh's shape (its bounds, the shadows cached of
    /// it) stands. Nothing for a mesh removed.
    pub(crate) fn write_built(&mut self, queue: &wgpu::Queue, id: MeshId, first: usize, vertices: &[BuiltVertex]) {
        let bytes = match self.packed_vertices {
            true => bytes_of_each(vertices, packed::built),
            false => bytemuck::cast_slice(vertices).to_vec(),
        };
        self.write_vertices(queue, id, |s| s == Shading::Built, first * self.built_stride(), &bytes);
    }

    /// Write `vertices` over mesh `id`'s from `first` on ([`StaticMeshes::reserve_mesh`]), as
    /// [`StaticMeshes::write_built`] writes a building's.
    pub(crate) fn write_mesh(&mut self, queue: &wgpu::Queue, id: MeshId, first: usize, vertices: &[MeshVertex]) {
        self.write_vertices(queue, id, whole_vertices, first * self.vertex_bytes(), &self.gpu_vertices(vertices));
    }

    /// Write `bytes` over the vertices of mesh `id`, if it is `shaded` so, from the byte `at` on.
    fn write_vertices(&mut self, queue: &wgpu::Queue, id: MeshId, shaded: fn(Shading) -> bool, at: usize, bytes: &[u8]) {
        let Some(Some((mesh, _))) = self.meshes.get(id.0).filter(|m| m.as_ref().is_some_and(|(_, s)| shaded(*s))) else {
            return;
        };
        uploads::write_buffer(queue, &mesh.vertices, at as u64, bytes);
        if let Some(MeshSource::Bytes { vertices, .. }) = &mut self.sources[id.0] {
            vertices[at..at + bytes.len()].copy_from_slice(bytes);
        }
        self.shades = self.shades.wrapping_add(1);
    }

    /// Keep surface maps for textured meshes to be made with.
    pub(crate) fn add_maps(&mut self, maps: SurfaceMaps) -> SurfaceMapsId {
        self.maps.push(Some(maps));
        SurfaceMapsId(self.maps.len() - 1)
    }

    /// Let surface maps go: the meshes made with them keep them until they are removed.
    pub(crate) fn remove_maps(&mut self, id: SurfaceMapsId) {
        if let Some(maps) = self.maps.get_mut(id.0).and_then(Option::take) {
            self.destroy_unsampled(&maps.views);
        }
    }

    /// Destroy those of `views` no kept surface maps and no mesh samples any more (gpu.rs, *What
    /// is let go is destroyed*).
    fn destroy_unsampled(&self, views: &[wgpu::TextureView]) {
        for view in views {
            let sampled = self.maps.iter().flatten().any(|m| m.views.contains(view))
                || self.groups.values().any(|g| g.views.contains(view));
            if !sampled {
                view.texture().destroy();
            }
        }
    }

    /// A [`Shading::Textured`] mesh sampling `maps`, its group made with `layout` (the textured
    /// one); None if `maps` were removed.
    pub(crate) fn upload_textured(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        vertices: &[MeshVertex],
        indices: &[u32],
        maps: SurfaceMapsId,
    ) -> Option<MeshId> {
        assert!(indices.len().is_multiple_of(3));
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        let maps = self.maps.get(maps.0)?.as_ref()?;
        let (sampler, views) = (maps.sampler.clone(), maps.views.clone());
        let welded = weld::weld(vertices, indices);
        let (vertices, indices) = welded.as_ref().map_or((vertices, indices), |(v, i)| (v.as_slice(), i.as_slice()));
        let (mesh, decode, error) = if self.packed_vertices {
            let (packed, decode) = packed::textured(vertices);
            (Mesh::new(device, queue, "textured mesh", &packed, indices), decode, decode.position_error())
        } else {
            (Mesh::new(device, queue, "textured mesh", vertices, indices), packed::TexturedDecode::default(), 0.0)
        };
        Some(self.add_scan(device, queue, layout, Shading::Textured, mesh, decode, (vertices, error), &sampler, views))
    }

    /// A [`Shading::Layered`] mesh sampling `base` and, at `uv2` (one pair per vertex), `overlay`,
    /// its group made with `layout` (the layered one); None if either maps were removed. Its
    /// vertices are rigid: their sway slot holds `uv2` (*Vertex formats*).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn upload_layered(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        vertices: &[MeshVertex],
        indices: &[u32],
        [base, overlay]: [SurfaceMapsId; 2],
        uv2: &[[f32; 2]],
    ) -> Option<MeshId> {
        assert!(indices.len().is_multiple_of(3));
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        assert_eq!(uv2.len(), vertices.len());
        let base = self.maps.get(base.0)?.as_ref()?;
        let overlay = self.maps.get(overlay.0)?.as_ref()?;
        let sampler = base.sampler.clone();
        let views = base.views.iter().chain(&overlay.views).cloned().collect();
        let (mesh, decode, error) = if self.packed_vertices {
            let (mut packed, decode) = packed::textured(vertices);
            for ((p, v), uv) in packed.iter_mut().zip(vertices).zip(uv2) {
                p.set_layer(v.occlusion, *uv);
            }
            (Mesh::new(device, queue, "layered mesh", &packed, indices), decode, decode.position_error())
        } else {
            // Unpacked, `params[2]` is free for the occlusion.
            let layered: Vec<MeshVertex> = vertices
                .iter()
                .zip(uv2)
                .map(|(v, &[u, w])| MeshVertex { occlusion: u, sway: w, params: [v.params[0], v.params[1], v.occlusion], ..*v })
                .collect();
            (Mesh::new(device, queue, "layered mesh", &layered, indices), packed::TexturedDecode::default(), 0.0)
        };
        Some(self.add_scan(device, queue, layout, Shading::Layered, mesh, decode, (vertices, error), &sampler, views))
    }

    /// Keep a scan's `mesh` (a textured or layered one: `shading`), its group binding `views` (its
    /// maps, then its overlay's) with `sampler` and its `decode`, culled with the sphere round
    /// `bounds`' vertices grown by its quantization error.
    #[allow(clippy::too_many_arguments)]
    fn add_scan(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        shading: Shading,
        mesh: Mesh,
        decode: packed::TexturedDecode,
        (vertices, error): (&[MeshVertex], f32),
        sampler: &wgpu::Sampler,
        views: Vec<wgpu::TextureView>,
    ) -> MeshId {
        let group = Self::scan_group(device, queue, layout, shading, decode, sampler, views);
        let (center, radius) = bounding_sphere(vertices.iter().map(|v| v.position));
        self.meshes.push(Some((mesh, shading)));
        self.sways.push(false);
        self.bounds.push((center, radius + error));
        // Its maps are not kept, so neither is it: lost with the device (`keep.rs`).
        self.sources.push(None);
        self.merge_sources.push(None);
        self.groups.insert(self.meshes.len() - 1, group);
        MeshId(self.meshes.len() - 1)
    }

    pub(super) fn scan_group(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        shading: Shading,
        decode: packed::TexturedDecode,
        sampler: &wgpu::Sampler,
        views: Vec<wgpu::TextureView>,
    ) -> Arc<MeshGroup> {
        let decode = uploads::buffer_init(
            device,
            queue,
            &wgpu::util::BufferInitDescriptor {
                label: Some("textured mesh decode"),
                contents: bytemuck::bytes_of(&decode),
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        // The maps at 3, 4 and 5, the sampler and the decode, then an overlay's maps at 8, 9, 10.
        let map =
            |(binding, view)| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
        let entries: Vec<_> = [3, 4, 5]
            .into_iter()
            .zip(&views)
            .map(map)
            .chain([
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 7, resource: decode.as_entire_binding() },
            ])
            .chain([8, 9, 10].into_iter().zip(views.iter().skip(3)).map(map))
            .collect();
        let label = if shading == Shading::Layered { "layered mesh" } else { "textured mesh" };
        let group =
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries: &entries });
        Arc::new(MeshGroup { group, views, decode: Some(decode), atlas: Vec::new() })
    }

    /// `vertices` on the GPU in the format meshes are uploaded in.
    pub(super) fn mesh(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: &[MeshVertex],
        indices: &[u32],
    ) -> Mesh {
        Mesh::new(device, queue, label, &self.gpu_vertices(vertices), indices)
    }

    /// `vertices` as they go to the GPU: packed or as they are (*Vertex formats*).
    pub(super) fn gpu_vertices(&self, vertices: &[MeshVertex]) -> Vec<u8> {
        match self.packed_vertices {
            true => bytes_of_each(vertices, packed::vertex),
            false => bytemuck::cast_slice(vertices).to_vec(),
        }
    }

    /// The bytes a vertex of a mesh takes on the GPU, as meshes are uploaded.
    pub(crate) fn vertex_bytes(&self) -> usize {
        if self.packed_vertices { size_of::<packed::PackedVertex>() } else { size_of::<MeshVertex>() }
    }

    /// An impostor's card of `parts`, drawn with its `atlas`'s `group` (impostor.rs), bounded by
    /// `sphere`: as mesh `at` (one made again on a new device, `keep.rs`) or a new one.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn upload_impostor(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sphere: Sphere,
        group: wgpu::BindGroup,
        atlas: Vec<wgpu::Texture>,
        parts: &[MeshId],
        at: Option<MeshId>,
    ) -> MeshId {
        let (vertices, indices) = crate::impostor::card(sphere);
        let mesh = Some((self.mesh(device, queue, "impostor", &vertices, &indices), Shading::Impostor));
        let source = Some(MeshSource::Impostor(parts.to_vec()));
        let id = match at {
            Some(id) => {
                (self.meshes[id.0], self.sources[id.0], self.bounds[id.0]) = (mesh, source, sphere);
                self.revision = self.revision.wrapping_add(1);
                self.main_bundle = None;
                self.first_bundle = None;
                id
            }
            None => {
                self.meshes.push(mesh);
                self.sources.push(source);
                self.sways.push(false);
                self.bounds.push(sphere);
                self.merge_sources.push(None);
                MeshId(self.meshes.len() - 1)
            }
        };
        self.groups.insert(id.0, Arc::new(MeshGroup { group, views: Vec::new(), decode: None, atlas }));
        id
    }

    /// What a bake draws of `parts` (each uploaded mesh's vertices, indices, index count,
    /// shading and maps; impostors, built meshes and water left out), and the sphere round all
    /// of them.
    #[allow(clippy::type_complexity)]
    pub(crate) fn parts(&self, parts: &[MeshId]) -> (Vec<crate::impostor::Part<'_>>, Sphere) {
        let mut out = Vec::new();
        let mut spheres = Vec::new();
        for id in parts.iter().filter(|id| self.drawn_in_bakes(**id)) {
            let Some(Some((mesh, shading))) = self.meshes.get(id.0) else { continue };
            let scan = matches!(shading, Shading::Textured | Shading::Layered);
            let maps = self.groups.get(&id.0).filter(|_| scan).map(|g| &g.group);
            out.push((mesh, *shading, maps));
            spheres.push(self.bounds[id.0]);
        }
        let sphere = enclosing(spheres.into_iter());
        (out, sphere)
    }

    /// The radius of the sphere round mesh `id`, as uploaded.
    pub(crate) fn radius(&self, id: MeshId) -> f32 {
        self.bounds[id.0].1
    }

    /// Whether an impostor's bake draws mesh `id` ([`StaticMeshes::parts`]).
    pub(crate) fn drawn_in_bakes(&self, id: MeshId) -> bool {
        matches!(self.meshes.get(id.0), Some(Some((mesh, shading)))
            if !matches!(shading, Shading::Impostor | Shading::Built | Shading::Water | Shading::Fall) && mesh.index_count > 0)
    }

    pub(crate) fn remove(&mut self, mesh: MeshId) {
        if let Some(group) = self.groups.remove(&mesh.0).and_then(Arc::into_inner) {
            if let Some(decode) = &group.decode {
                decode.destroy();
            }
            for texture in &group.atlas {
                texture.destroy();
            }
            self.destroy_unsampled(&group.views);
        }
        self.revision = self.revision.wrapping_add(1);
        self.main_bundle = None;
        self.first_bundle = None;
        if let Some(slot) = self.meshes.get_mut(mesh.0) {
            if let Some((gpu, _)) = slot.take() {
                gpu.destroy();
            }
            self.merge_sources[mesh.0] = None;
            self.sources[mesh.0] = None;
            self.handed.remove(&mesh.0);
        }
        // A set goes with its mesh; an LOD set with the last of its meshes (one whose levels draw
        // none goes only when released).
        let meshes = &self.meshes;
        let gone = |r: &Retained| match &r.lods {
            None => r.mesh == mesh,
            Some(lod) => {
                !lod.draws.is_empty() && lod.draws.iter().all(|(_, m)| meshes.get(m.0).is_none_or(Option::is_none))
            }
        };
        for (id, entry) in self.retained.iter_mut().enumerate() {
            if let Some(r) = entry.take_if(|r| gone(r)) {
                r.destroy();
                if let Some(culling) = &mut self.culling {
                    culling.forget(id);
                }
            }
        }
    }
    pub(crate) fn retain(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: MeshId,
        data: &[MeshInstance],
    ) -> MeshInstancesId {
        let entry =
            self.meshes.get(mesh.0).and_then(Option::as_ref).map(|_| {
                Retained::new(
                    device,
                    queue,
                    mesh,
                    self.bounds[mesh.0],
                    self.merge_sources[mesh.0].clone(),
                    data,
                    self.culling.is_some(),
                    None,
                )
            });
        self.retained.push(entry);
        MeshInstancesId(self.retained.len() - 1)
    }
    /// A set of `data` drawn at `lods`' levels (lods.rs), culled with the sphere round all their
    /// meshes'. One whose levels draw no mesh still holds its instances.
    pub(crate) fn retain_lods(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lods: &Lods,
        data: &[MeshInstance],
    ) -> MeshInstancesId {
        let meshes: Vec<MeshId> = lods.levels.iter().flat_map(|l| l.meshes.iter().copied()).collect();
        let spheres = meshes.iter().filter_map(|m| self.bounds.get(m.0).copied());
        let first = meshes.first().copied().unwrap_or(MeshId(usize::MAX));
        let set = Retained::new(device, queue, first, enclosing(spheres), None, data, self.culling.is_some(), Some(lods));
        self.retained.push(Some(set));
        MeshInstancesId(self.retained.len() - 1)
    }
    /// An LOD set's levels anew, its instances kept (nothing for any other set).
    pub(crate) fn relevel(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, id: MeshInstancesId, lods: &Lods) {
        let Some(Some(r)) = self.retained.get_mut(id.0) else { return };
        let Some(lod) = &mut r.lods else { return };
        if lod.lods == *lods {
            return;
        }
        lod.relevel(lods);
        let meshes: Vec<MeshId> = lods.levels.iter().flat_map(|l| l.meshes.iter().copied()).collect();
        let spheres = meshes.iter().filter_map(|m| self.bounds.get(m.0).copied());
        let bounds = enclosing(spheres);
        if bounds != r.set.local_bounds {
            // Culled with its new meshes' sphere: its instances' bounds anew.
            let data = r.set.in_callers_order();
            r.set.local_bounds = bounds;
            r.replace(device, queue, &data);
        }
        r.mesh = meshes.first().copied().unwrap_or(MeshId(usize::MAX));
        self.revision = self.revision.wrapping_add(1);
    }
    pub(crate) fn replace(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: MeshInstancesId,
        data: &[MeshInstance],
    ) {
        let Some(Some(r)) = self.retained.get_mut(id.0) else {
            return;
        };
        if r.set.holds(data) {
            return;
        }
        r.replace(device, queue, data);
        self.revision = self.revision.wrapping_add(1);
    }
    pub(crate) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: MeshInstancesId,
        first: usize,
        data: &[MeshInstance],
    ) {
        let Some(Some(r)) = self.retained.get_mut(id.0) else {
            return;
        };
        let end = first.checked_add(data.len()).expect("instance range overflow");
        assert!(end <= r.set.len(), "instance write exceeds retained placements");
        if data.is_empty() {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        // Stored in Morton order: the caller's run lands in runs of its own.
        let mut runs = Vec::new();
        r.set.write(first, data, &mut runs);
        if let Some(clusters) = &r.clusters {
            clusters.write(queue, &r.set, &runs);
        }
        if let Some(lods) = &mut r.lods {
            lods.written(&r.set);
        }
        if let Some(merged) = &r.merged {
            if !mergeable(&r.set.data) {
                let data = r.set.in_callers_order();
                let remade = Retained::new(
                    device,
                    queue,
                    r.mesh,
                    r.set.local_bounds,
                    r.source.clone(),
                    &data,
                    self.culling.is_some(),
                    None,
                );
                std::mem::replace(r, remade).destroy();
                return;
            }
            let source = r.source.as_ref().unwrap();
            // Resending a gap rebuilds its vertices on the CPU before uploading them.
            let cost = source.vertices.len() * (2 * size_of::<MeshVertex>() + merged_vertex_bytes(source));
            uploads::coalesce(&mut runs, cost, if merged.streams.is_some() { 4 } else { 1 });
            for run in &runs {
                write_merged(
                    queue,
                    &merged.mesh.vertices,
                    merged.streams,
                    r.set.len(),
                    source,
                    &r.set.data[run.start as usize..run.end as usize],
                    run.start as usize,
                );
            }
        } else if let Some(buffer) = &r.buffer {
            uploads::coalesce(&mut runs, size_of::<MeshInstance>(), 1);
            for run in &runs {
                let offset = run.start as u64 * size_of::<MeshInstance>() as u64;
                uploads::write_buffer(
                    queue,
                    &buffer.buffer,
                    offset,
                    bytemuck::cast_slice(&r.set.data[run.start as usize..run.end as usize]),
                );
            }
        }
        r.keys.clear();
    }
    pub(crate) fn release(&mut self, id: MeshInstancesId) {
        self.revision = self.revision.wrapping_add(1);
        self.main_bundle = None;
        self.first_bundle = None;
        if let Some(culling) = &mut self.culling {
            culling.forget(id.0);
        }
        if let Some(r) = self.retained.get_mut(id.0).and_then(Option::take) {
            r.destroy();
        }
    }
    pub(crate) fn count(&self, id: MeshInstancesId) -> usize {
        self.retained.get(id.0).and_then(Option::as_ref).map_or(0, |r| r.set.len())
    }
    /// Whether set `id` is held: one released is not, nor one let go of with its meshes (a set
    /// with its mesh, an LOD set with the last of its: [`StaticMeshes::remove`]).
    pub(crate) fn holds(&self, id: MeshInstancesId) -> bool {
        self.retained.get(id.0).is_some_and(Option::is_some)
    }

    /// Take over the meshes and placement sets of `lost` (a renderer's whose device is gone),
    /// each made again on this device under its own id from what was kept of it; a textured mesh
    /// is lost with its maps, and so is every set placing it. The impostors are returned, to be
    /// baked again (`keep.rs`): they draw nothing until then. Only on meshes that hold nothing
    /// yet, with the lost one's settings: in the other vertex format (*Vertex formats*), only the
    /// small rigid meshes, kept as they were given, are made again.
    pub(crate) fn take_over(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, lost: StaticMeshes) -> Vec<MeshId> {
        let empty = self.meshes.is_empty() && self.retained.is_empty();
        assert!(empty, "meshes are taken over by a renderer that holds none");
        // In the same format, kept vertices go back as they were.
        let same_format = self.packed_vertices == lost.packed_vertices;
        let packed = self.packed_vertices;
        let merge_sources: Vec<_> = lost
            .merge_sources
            .into_iter()
            .map(|source| match source {
                // What is merged from now on is laid out in this one's format.
                Some(mut merge) if !same_format => {
                    Arc::make_mut(&mut merge).packed = packed;
                    Some(merge)
                }
                source => source,
            })
            .collect();
        let mut impostors = Vec::new();
        self.meshes = Vec::with_capacity(lost.meshes.len());
        self.sources = Vec::with_capacity(lost.sources.len());
        for (k, (mesh, source)) in lost.meshes.into_iter().zip(lost.sources).enumerate() {
            let shading = mesh.map(|(_, shading)| shading);
            let made = match (&source, shading) {
                (Some(MeshSource::Bytes { label, vertices, indices }), Some(shading)) if same_format => {
                    Some((Mesh::new(device, queue, label, vertices.as_slice(), indices.as_slice()), shading))
                }
                (Some(MeshSource::Merged), Some(shading)) => merge_sources[k]
                    .as_ref()
                    .map(|m| (self.mesh(device, queue, "static mesh", &m.vertices, &m.indices), shading)),
                (Some(MeshSource::Impostor(_)), Some(_)) => {
                    impostors.push(MeshId(k));
                    None
                }
                _ => None,
            };
            let kept = made.is_some() || matches!(source, Some(MeshSource::Impostor(_)));
            self.meshes.push(made);
            self.sources.push(source.filter(|_| kept));
        }
        (self.sways, self.bounds, self.merge_sources) = (lost.sways, lost.bounds, merge_sources);
        self.handed = lost.handed;
        // Surface maps are not kept: every one is lost, its id never handed out again.
        self.maps = (0..lost.maps.len()).map(|_| None).collect();
        let storage = self.culling.is_some();
        self.retained = lost
            .retained
            .into_iter()
            .map(|r| {
                r.filter(|r| r.lods.is_some() || self.sources[r.mesh.0].is_some()).map(|mut r| {
                    if r.source.is_some() {
                        r.source = self.merge_sources[r.mesh.0].clone();
                    }
                    r.on(device, queue, storage)
                })
            })
            .collect();
        self.revision = self.revision.wrapping_add(1);
        impostors
    }

    /// The bytes kept on the CPU to make the meshes again on a new device (`keep.rs`).
    /// Let go of what mesh `id` is made again from ([`Renderer::release_source`]).
    pub(crate) fn release_source(&mut self, id: MeshId) {
        if let Some(source) = self.sources.get_mut(id.0) {
            *source = None;
        }
    }

    /// What mesh `id` is made again from on a new device, if it is kept.
    pub(crate) fn source(&self, id: MeshId) -> Option<&MeshSource> {
        self.sources.get(id.0)?.as_ref()
    }

    /// The bytes kept to make the meshes again, and of those the buildings' ([`Shading::Built`]).
    pub(crate) fn kept_bytes(&self) -> (u64, u64) {
        let mut kept = (0, 0);
        for (source, mesh) in self.sources.iter().zip(&self.meshes) {
            let bytes = source.as_ref().map_or(0, MeshSource::bytes);
            kept.0 += bytes;
            if matches!(mesh, Some((_, Shading::Built))) {
                kept.1 += bytes;
            }
        }
        kept
    }
}

/// Each of `items` as `f` makes it, the bytes of each one after another.
pub(super) fn bytes_of_each<T, P: bytemuck::Pod>(items: &[T], f: impl Fn(&T) -> P) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(items.len() * size_of::<P>());
    for item in items {
        bytes.extend_from_slice(bytemuck::bytes_of(&f(item)));
    }
    bytes
}
