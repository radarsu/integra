//! Independently culled pieces of one surface. A page is homogeneous by construction,
//! so consecutive visible draws from it can share all bindings without sorting.
use super::*;
use std::mem::size_of_val;

pub(crate) struct Page {
    pub(crate) positions: Option<wgpu::Buffer>,
}

const MULTI: wgpu::Features = wgpu::Features::INDIRECT_FIRST_INSTANCE.union(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT);

pub(crate) fn multi_draw_features(supported: wgpu::Features) -> wgpu::Features {
    // COUNT also guarantees native multi-draw rather than a loop emulated by wgpu.
    if supported.contains(MULTI) { MULTI } else { wgpu::Features::empty() }
}

type Chunk<'a> = (&'a [MeshVertex], &'a [u32]);

impl crate::Renderer {
    /// Upload chunks of one rigid surface together, in draw order. Each pair is a vertex
    /// slice and triangle indices local to that slice. IDs, bounds, placements and removal
    /// remain independent. Storage is released when the last chunk on the page goes away.
    /// Use for cells that stream together, with Plain, Ground or Stone shading.
    pub fn upload_mesh_chunks(&mut self, chunks: &[Chunk<'_>], shading: Shading) -> Vec<MeshId> {
        assert!(matches!(shading, Shading::Plain | Shading::Ground | Shading::Stone));
        self.upload_chunks(chunks, shading, None)
    }

    /// Like [`Self::upload_mesh_chunks`] for one set of surface maps. Packed scans
    /// share a page only if their position and UV ranges have the same decode.
    pub fn upload_textured_chunks(&mut self, chunks: &[Chunk<'_>], maps: SurfaceMapsId) -> Option<Vec<MeshId>> {
        self.meshes.maps.get(maps.0)?.as_ref()?;
        Some(self.upload_chunks(chunks, Shading::Textured, Some(maps)))
    }

    fn upload_chunks(&mut self, mut rest: &[Chunk<'_>], shading: Shading, maps: Option<SurfaceMapsId>) -> Vec<MeshId> {
        let multi = self.device.features().contains(MULTI);
        let packed_scan = self.meshes.packed_vertices && maps.is_some();
        let mut ids = Vec::with_capacity(rest.len());
        // Bound both the scratch space and the amount a single surviving cell can pin.
        let limit = self.device.limits().max_buffer_size.min(16 << 20) as usize;
        while let Some(&(vertices, indices)) = rest.first() {
            let decode = if multi && packed_scan { Some(packed::textured_decode(vertices)) } else { None };
            let mut size = 0;
            let mut count = 0;
            if multi {
                for &(v, ix) in rest {
                    size += size_of_val(v) + size_of_val(ix);
                    if size > limit
                        || ix.is_empty()
                        || (count > 0 && decode.is_some_and(|d| packed::textured_decode(v) != d))
                    {
                        break;
                    }
                    count += 1;
                }
            }
            if count < 2 {
                ids.push(match maps {
                    Some(maps) => self.upload_textured_mesh(vertices, indices, maps).unwrap(),
                    None => self.upload_mesh(vertices, indices, shading),
                });
                rest = &rest[1..];
                continue;
            }
            self.upload_page(&rest[..count], shading, maps, decode, &mut ids);
            rest = &rest[count..];
        }
        ids
    }

    fn upload_page(
        &mut self,
        page: &[Chunk<'_>],
        shading: Shading,
        maps: Option<SurfaceMapsId>,
        decode: Option<packed::TexturedDecode>,
        ids: &mut Vec<MeshId>,
    ) {
        let meshes = &mut self.meshes;
        let mut bytes = Vec::new();
        let mut xyz = Vec::new();
        let mut elements: Vec<u32> = Vec::new();
        let mut base = 0u32;
        // A position-only pass cannot apply wind or widen a blade. Keep the ordinary
        // shader for the entire page when any vertex needs it.
        let rigid = maps.is_none() && page.iter().all(|(v, _)| v.iter().all(|v| v.sway == 0.0 && v.params[2] <= 1.5));
        for &(vertices, indices) in page {
            assert!(indices.len().is_multiple_of(3));
            assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
            if rigid {
                xyz.extend(vertices.iter().map(|v| v.position));
            }
            if let Some(decode) = decode {
                bytes.extend_from_slice(bytemuck::cast_slice(&packed::pack_textured(vertices, decode)));
            } else if meshes.packed_vertices {
                bytes.extend(meshes.gpu_vertices(vertices));
            } else {
                bytes.extend_from_slice(bytemuck::cast_slice(vertices));
            }
            elements.extend(indices.iter().map(|&i| base + i));
            base += vertices.len() as u32;
        }
        let gpu = Mesh::new(&self.device, &self.queue, "static chunks", &bytes, &elements);
        let positions = (!xyz.is_empty()).then(|| {
            uploads::buffer_init(
                &self.device,
                &self.queue,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("rigid chunk positions"),
                    contents: bytemuck::cast_slice(&xyz),
                    usage: wgpu::BufferUsages::VERTEX,
                },
            )
        });
        let shared = Arc::new(Page { positions });
        let group = maps.map(|id| {
            let maps = meshes.maps[id.0].as_ref().unwrap();
            StaticMeshes::scan_group(
                &self.device,
                &self.queue,
                &self.layouts.textured,
                shading,
                decode.unwrap_or_default(),
                &maps.sampler,
                maps.views.clone(),
            )
        });
        let error = decode.map_or(0.0, |d| d.position_error());
        let mut first_index = 0;
        let mut offset = 0;
        for &(vertices, indices) in page {
            let mesh = Mesh {
                vertices: gpu.vertices.clone(),
                indices: gpu.indices.clone(),
                first_index,
                index_count: indices.len() as u32,
                page: Some(shared.clone()),
            };
            first_index += mesh.index_count;
            let id = MeshId(meshes.meshes.len());
            ids.push(id);
            let end = offset + vertices.len() * (bytes.len() / base as usize);
            let merge = meshes.merge_source(vertices, indices, shading);
            let source = if let Some(group) = &group {
                meshes.groups.insert(id.0, Arc::clone(group));
                None
            } else if merge.is_some() {
                Some(MeshSource::Merged)
            } else {
                // Recovery can upload a cell on its own. Keep its original local indices.
                Some(MeshSource::Bytes {
                    label: "static chunk",
                    vertices: bytes[offset..end].to_vec(),
                    indices: indices.to_vec(),
                })
            };
            offset = end;
            let (center, radius) = bounding_sphere(vertices.iter().map(|v| v.position));
            meshes.meshes.push(Some((mesh, shading)));
            meshes.bounds.push((center, radius + error));
            meshes.sways.push(maps.is_none() && vertices.iter().any(|v| v.sway > 0.0));
            meshes.sources.push(source);
            meshes.merge_sources.push(merge);
        }
        meshes.multi.get_or_insert_with(|| MultiDraw::new(&self.device));
    }
}

#[derive(Clone, Copy)]
pub(super) struct Run {
    pub first: usize,
    /// Logical draws consumed, including any consecutive ranges joined below.
    pub count: u32,
    pub command: Command,
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Direct { indices: u32 },
    Multi { offset: u64, draws: u32 },
}

pub(super) struct MultiDraw {
    pub runs: Vec<Vec<Run>>,
    pub args: InstanceBuffer<[u32; 5]>,
    words: Vec<[u32; 5]>,
}

impl MultiDraw {
    fn new(device: &wgpu::Device) -> Self {
        Self {
            runs: Vec::new(),
            args: InstanceBuffer::with_usage(
                device,
                "chunk draws",
                wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            ),
            words: Vec::new(),
        }
    }
}

impl StaticMeshes {
    pub(super) fn prepare_chunks(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(multi) = &mut self.multi else { return };
        multi.words.clear();
        multi.runs.resize_with(self.draws.len(), Vec::new);
        let chunk = |d: &Draw| {
            let (mesh, _) = self.meshes[d.mesh].as_ref()?;
            let page = mesh.page.as_ref()?;
            let single = match d.source {
                Source::Transient => false,
                Source::Single(_) if !self.sways[d.mesh] => true,
                _ => return None,
            };
            Some((page, mesh, single))
        };
        for (draws, runs) in self.draws.iter().zip(&mut multi.runs) {
            runs.clear();
            let mut i = 0;
            while i < draws.len() {
                let first = i;
                i += 1;
                let Some((page, mesh, single)) = chunk(&draws[first]) else { continue };
                // Transient and retained draws belong to different shadow layers.
                let placements = if single { &self.singles.placements } else { &self.packed };
                let args = |mesh: &Mesh, d: &Draw| {
                    [mesh.index_count, d.range.end - d.range.start, mesh.first_index, 0, d.range.start]
                };
                let start = multi.words.len();
                let mut last = args(mesh, &draws[first]);
                while let Some(draw) = draws.get(i) {
                    let Some((p, next, retained)) = chunk(draw) else { break };
                    if !Arc::ptr_eq(page, p) || single != retained {
                        break;
                    }
                    i += 1;
                    // A single placement can cover adjacent index ranges as one
                    // draw. Keep gaps (culled chunks) and distinct transforms apart.
                    // Joining multi-instance draws would change primitive order.
                    if last[1] == 1
                        && draw.range.len() == 1
                        && last[2] + last[0] == next.first_index
                        && bytemuck::bytes_of(&placements[last[4] as usize])
                            == bytemuck::bytes_of(&placements[draw.range.start as usize])
                    {
                        last[0] += next.index_count;
                    } else {
                        multi.words.push(last);
                        last = args(next, draw);
                    }
                }
                if i == first + 1 {
                    continue;
                }
                let command = if multi.words.len() == start {
                    Command::Direct { indices: last[0] }
                } else {
                    multi.words.push(last);
                    let offset = (start * size_of::<[u32; 5]>()) as u64;
                    Command::Multi { offset, draws: (multi.words.len() - start) as u32 }
                };
                runs.push(Run { first, count: (i - first) as u32, command });
            }
        }
        multi.args.upload(device, queue, &multi.words);
    }
}

#[cfg(test)]
impl StaticMeshes {
    pub(crate) fn chunk_draws(&self) -> u32 {
        self.multi.as_ref().map_or(0, |m| m.runs[0].iter().map(|r| r.count).sum())
    }

    /// Camera runs as (logical draws, indirect commands). Zero commands means one direct draw.
    pub(crate) fn chunk_runs(&self) -> Vec<(u32, u32)> {
        self.multi
            .iter()
            .flat_map(|m| &m.runs[0])
            .map(|r| {
                let commands = match r.command {
                    Command::Direct { .. } => 0,
                    Command::Multi { draws, .. } => draws,
                };
                (r.count, commands)
            })
            .collect()
    }
}
