//! The VFX library on the GPU: made, uploaded whole or a layer at a time (RGBA8 or BC7), its layers
//! let go and moved between slots, and its tables written.

use super::*;

/// `material` naming the slots its layers are in (`main.x`, `tiling.z`), [`NO_SLOT`] for a layer
/// not in (or no layer at all).
pub(super) fn in_slots(material: &VfxMaterial, slots: &Slots) -> VfxMaterial {
    let slot = |layer: f32| match layer >= 0.0 && layer.is_finite() {
        true => slots.slot(layer as u32).map_or(NO_SLOT, |s| s as f32),
        false => NO_SLOT,
    };
    let (main, tiling) = (material.main, material.tiling);
    VfxMaterial {
        main: [slot(main[0]), main[1], main[2], main[3]],
        tiling: [tiling[0], tiling[1], slot(tiling[2]), tiling[3]],
        ..*material
    }
}

impl VfxBuffers {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, layout: wgpu::BindGroupLayout) -> VfxBuffers {
        let layers = layer_texture(device, 1, 1, 1, wgpu::TextureFormat::Rgba8Unorm);
        let ramps = ramp_texture(device, 1);
        uploads::write_texture(
            queue,
            layers.as_image_copy(),
            &[0; 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let zero = [0u16; RAMP_WIDTH * 4];
        write_ramps(queue, &ramps, bytemuck::cast_slice(&zero), 1);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let tables = Box::new(Tables::zeroed());
        let tables_buffer = uploads::buffer_init(
            device,
            queue,
            &wgpu::util::BufferInitDescriptor {
                label: Some("vfx tables"),
                contents: bytemuck::bytes_of(&*tables),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            },
        );
        let group = bind(device, &layout, &layers, &ramps, &sampler, &tables_buffer);
        VfxBuffers {
            layout,
            layers,
            ramps,
            sampler,
            tables_buffer,
            tables,
            group,
            books: 0,
            kept: None,
            held: Held::default(),
            slots: Slots::default(),
            book_layers: Vec::new(),
            materials: Box::new([VfxMaterial::zeroed(); MAX_MATERIALS]),
            sprites: InstanceBuffer::new(device, "vfx sprites"),
            sorted: Vec::new(),
            sprite_depths: Vec::new(),
            keys: Vec::new(),
            distort_keys: Vec::new(),
            scratch: Vec::new(),
            fill: Fill::default(),
            ribbons: InstanceBuffer::new(device, "vfx ribbons"),
            vertices: Vec::new(),
            ribbon_starts: Vec::new(),
            ribbon_depths: Vec::new(),
            meshes: InstanceBuffer::new(device, "vfx meshes"),
            sorted_meshes: Vec::new(),
            mesh_depths: Vec::new(),
            distortions: [0; 3],
            joined: Vec::new(),
            gpu: None,
            sim: None,
            sim_view: None,
            emitted: Vec::new(),
            chunks: Vec::new(),
            emitted_depths: Vec::new(),
        }
    }

    /// Replace the library: its layers (cut down to `most` texels a side, mipmapped) all written
    /// or, [`VfxLayers::Resident`], none yet; its books and ramps. A resident array grows and
    /// shrinks with what is written in by copying its slots on the GPU; where a compressed array
    /// cannot be copied (BC7 at `Fallback`: WebGL2 reads texels only through a framebuffer, which a
    /// compressed image cannot be) it is given a slot for every layer at once. Panics on a library
    /// that does not hold together (layers of the wrong size, a book reaching past them): it is the
    /// caller's data, wrong before it got here.
    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, library: &VfxLibrary, most: u32, tier: crate::Tier) {
        let VfxLibrary { size, layers, books, ramps } = *library;
        assert!(size.is_power_of_two(), "vfx layers are {size} texels a side: not a power of two");
        assert!(books.len() <= MAX_BOOKS, "{} vfx books: at most {MAX_BOOKS}", books.len());
        for (i, b) in books.iter().enumerate() {
            assert!(
                (b.layer as usize + 1) < layers.len().max(1) && b.frames >= 1 && b.frames <= b.cols * b.rows,
                "vfx book {i} ({b:?}) does not fit {} layers",
                layers.len()
            );
        }
        let count = layers.len() as u32;
        let (held, slots) = match layers {
            VfxLayers::Rgba8(_) => (Held::rgba8(size, most), Slots::whole(count)),
            VfxLayers::Bc7(chains) => {
                let levels = chains.iter().map(Vec::len).min().unwrap_or(1) as u32;
                (Held::bc7(size, levels, most), Slots::whole(count))
            }
            VfxLayers::Resident { bc7: None, .. } => (Held::rgba8(size, most), Slots::empty(count, true)),
            VfxLayers::Resident { bc7: Some(levels), .. } => {
                (Held::bc7(size, levels, most), Slots::empty(count, tier == crate::Tier::High))
            }
        };
        assert!(
            !held.bc7 || device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            "BC7 vfx layers on a device that does not decode BC7: give it the RGBA8 ones"
        );
        // What is let go is destroyed (gpu.rs): the old library goes now.
        self.layers.destroy();
        self.layers = held.texture(device, slots.capacity());
        self.held = held;
        self.slots = slots;
        match layers {
            VfxLayers::Rgba8(layers) => {
                for (i, layer) in layers.iter().enumerate() {
                    self.write_rgba8(queue, i as u32, layer);
                }
            }
            VfxLayers::Bc7(layers) => {
                for (i, layer) in layers.iter().enumerate() {
                    self.write_bc7(queue, i as u32, layer);
                }
            }
            VfxLayers::Resident { .. } => {}
        }
        let rows = ramps.len().max(1) as u32;

        self.ramps.destroy();
        self.ramps = ramp_texture(device, rows);
        let mut halves = Vec::with_capacity(rows as usize * RAMP_WIDTH * 4);
        for ramp in ramps {
            halves.extend(ramp.iter().flatten().map(|&c| half(c)));
        }
        halves.resize(rows as usize * RAMP_WIDTH * 4, 0);
        write_ramps(queue, &self.ramps, &halves, rows);
        for (i, b) in books.iter().enumerate() {
            let flags = (b.looped as u32 | (b.liquid as u32) << 1 | (b.one_way as u32) << 2) as f32;
            // Their slots are the slots' to say (`write_tables`).
            self.tables.books[i * BOOK_ROWS] = [b.cols as f32, b.rows as f32, b.frames as f32, b.motion_scale];
            self.tables.books[i * BOOK_ROWS + 1] = [b.pivot[0], b.pivot[1], NO_SLOT, flags];
            self.tables.books[i * BOOK_ROWS + 2] = [NO_SLOT, 0.0, 0.0, 0.0];
        }
        self.books = books.len() as u32;
        self.book_layers = books.iter().map(|b| b.layer).collect();
        self.write_tables(queue);
        self.group = bind(device, &self.layout, &self.layers, &self.ramps, &self.sampler, &self.tables_buffer);
        self.kept = Some(KeptLibrary {
            size,
            count,
            bc7: self.held.bc7.then_some(match layers {
                VfxLayers::Bc7(chains) => chains.iter().map(Vec::len).min().unwrap_or(1) as u32,
                VfxLayers::Resident { bc7, .. } => bc7.unwrap_or(1),
                VfxLayers::Rgba8(_) => 1,
            }),
            books: books.to_vec(),
            ramps: ramps.to_vec(),
        });
    }

    /// Upload the library `lost` (a renderer's whose device is gone) held, none of its layers in:
    /// they were not kept, and are written in again as they are wanted (`keep.rs`).
    pub(crate) fn take_over(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lost: &VfxBuffers,
        most: u32,
        tier: crate::Tier,
    ) {
        let Some(kept) = &lost.kept else { return };
        let library = VfxLibrary {
            size: kept.size,
            // BC7 where the new device decodes it (else RGBA8: its layers are written in as such).
            layers: VfxLayers::Resident {
                count: kept.count,
                bc7: kept.bc7.filter(|_| device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC)),
            },
            books: &kept.books,
            ramps: &kept.ramps,
        };
        self.upload(device, queue, &library, most, tier);
    }

    /// RGBA8 layer in `slot` (as many texels square as the library's [`Held`] says), cut down and
    /// mipmapped here.
    fn write_rgba8(&self, queue: &wgpu::Queue, slot: u32, layer: &[u8]) {
        let Held { size, skip, mips, bc7 } = self.held;
        assert!(!bc7, "an RGBA8 vfx layer for layers held as BC7");
        let bytes = (size * size * 4) as usize;
        assert_eq!(layer.len(), bytes, "a vfx layer of {} bytes, not {bytes}", layer.len());
        let mut level = layer.to_vec();
        let mut side = size;
        for _ in 0..skip {
            level = halve(&level, side);
            side /= 2;
        }
        for mip in 0..mips {
            uploads::write_texture(
                queue,
                wgpu::TexelCopyTextureInfo {
                    texture: &self.layers,
                    mip_level: mip,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: slot },
                    aspect: wgpu::TextureAspect::All,
                },
                &level,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side * 4), rows_per_image: Some(side) },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
            if mip + 1 < mips {
                level = halve(&level, side);
                side /= 2;
            }
        }
    }

    /// BC7 layer in `slot`: its mip chain, level 0 first, as the library's [`Held`] says.
    fn write_bc7(&self, queue: &wgpu::Queue, slot: u32, layer: &[&[u8]]) {
        let Held { size, skip, mips, bc7 } = self.held;
        assert!(bc7, "a BC7 vfx layer for layers held as RGBA8");
        let top = size >> skip;
        for mip in 0..mips {
            let side = top >> mip;
            let blocks = side.div_ceil(4);
            let level = layer[(skip + mip) as usize];
            assert_eq!(level.len(), (blocks * blocks * 16) as usize, "a vfx layer's level {mip}: not {side}² texels of BC7");
            uploads::write_texture(
                queue,
                wgpu::TexelCopyTextureInfo {
                    texture: &self.layers,
                    mip_level: mip,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: slot },
                    aspect: wgpu::TextureAspect::All,
                },
                level,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(blocks * 16), rows_per_image: Some(blocks) },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
        }
    }

    /// Layer `layer` of the library written in, in the form it was uploaded in: into the slot it
    /// has, else the lowest free one, the array grown first when none is free.
    pub(crate) fn write_layer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layer: u32, data: VfxLayer) {
        let form = |bc7: bool| if bc7 { "BC7" } else { "RGBA8" };
        let bc7 = matches!(data, VfxLayer::Bc7(_));
        assert_eq!(bc7, self.held.bc7, "vfx layer {layer} as {}, for a library held as {}", form(bc7), form(self.held.bc7));
        let was_in = self.slots.slot(layer).is_some();
        let (slot, moved) = self.slots.place(layer);
        if let Some(moved) = moved {
            self.reallocate(device, queue, &moved);
        }
        match data {
            VfxLayer::Rgba8(texels) => self.write_rgba8(queue, slot, texels),
            VfxLayer::Bc7(chain) => self.write_bc7(queue, slot, chain),
        }
        if !was_in {
            self.write_tables(queue);
        }
    }

    /// Layer `layer` of the library let go (nothing if it is not in): what draws from it draws
    /// clear, its slot is the next layer's, and the array shrinks when two thirds of it stand empty.
    pub(crate) fn release_layer(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layer: u32) {
        if self.slots.slot(layer).is_none() {
            return;
        }
        if let Some(moved) = self.slots.release(layer) {
            self.reallocate(device, queue, &moved);
        }
        self.write_tables(queue);
    }

    /// The array made anew as `moved` says, the slots it keeps copied over on the GPU (level by
    /// level, a run of slots at a time) and the old one destroyed once the copies have run. Writes
    /// still queued for the old array run first: they are part of what is copied.
    fn reallocate(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, moved: &Moved) {
        let layers = self.held.texture(device, moved.capacity);
        let format = layers.format();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("vfx layers moved") });
        for &[from, to, n] in &moved.runs {
            for mip in 0..self.held.mips {
                let side = (layers.width() >> mip).max(1);
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.layers,
                        mip_level: mip,
                        origin: wgpu::Origin3d { x: 0, y: 0, z: from },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &layers,
                        mip_level: mip,
                        origin: wgpu::Origin3d { x: 0, y: 0, z: to },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d { width: side, height: side, depth_or_array_layers: n }.physical_size(format),
                );
            }
        }
        queue.submit([encoder.finish()]);
        self.layers.destroy();
        self.layers = layers;
        self.group = bind(device, &self.layout, &self.layers, &self.ramps, &self.sampler, &self.tables_buffer);
    }

    /// The tables made to name the slots the layers are in now: each book's A and B, each
    /// material's two ([`NO_SLOT`] for a layer not in), written whole.
    fn write_tables(&mut self, queue: &wgpu::Queue) {
        let slot = |layer: u32| self.slots.slot(layer).map_or(NO_SLOT, |s| s as f32);
        for (i, &layer) in self.book_layers.iter().enumerate() {
            self.tables.books[i * BOOK_ROWS + 1][2] = slot(layer);
            self.tables.books[i * BOOK_ROWS + 2][0] = slot(layer + 1);
        }
        for (slotted, material) in self.tables.materials.iter_mut().zip(self.materials.iter()) {
            *slotted = in_slots(material, &self.slots);
        }
        uploads::write_buffer(queue, &self.tables_buffer, 0, bytemuck::bytes_of(&*self.tables));
    }
}
