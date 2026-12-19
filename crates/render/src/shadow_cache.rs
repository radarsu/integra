//! What static casters wrote into the shadow maps, kept from frame to frame
//! ([`Settings::shadow_cache`](crate::Settings::shadow_cache)).
//!
//! **The sun's cascades.** Each cascade's casters are split in two layers: the static one (boxes
//! and spheres, retained static meshes that do not sway in this frame's wind) and the moving one
//! (models with their hair and strands, transient meshes, what sways). A cascade whose slice
//! begins past `SWAY_SHADOWS` draws what sways as it stands (its view's `wind`, prepare.rs), so
//! there it is static: a wood's far trees are drawn into the cache once, not every frame of wind,
//! and that far off their sway is lost in a texel. The static layer of every
//! cascade is drawn into a tile of its own atlas, laid out as the sun's ([`ShadowCache::atlas`]),
//! and only when what it is made of changed: the cascade's projection (held where it can be,
//! shadow.rs *Holding*), the static casters it covers, the boxes and spheres in it, the retained
//! sets' revision. A cascade's tile of the sun's atlas is then restored from it (a full-screen
//! draw writing the cached depth: WebGPU copies a depth texture only whole, and the tiles are
//! drawn one by one) and the moving casters drawn over it, with the same depth test as ever, so
//! the result is bit for bit what drawing everything would give (the far cascades' sway aside).
//! Only the part of the tile the moving casters reached last frame or reach this one is restored
//! ([`TileWork::Reuse`]); a tile nothing moves in keeps what it holds, with no draw at all.
//!
//! What is fresh for one frame only is not worth caching: a cascade whose key changed since the
//! last frame is drawn whole, straight into the sun's atlas ([`TileWork::Direct`], what every
//! frame did before), and cached only once the same key comes round a second time in a row
//! ([`TileWork::Refill`]). A camera on the move pays nothing for the cache; one standing still or
//! only turning a little draws its static casters once.
//!
//! **Hero shadows** (lights.rs): a lamp's tile, of boxes and static meshes only, is drawn again
//! only when its view or its casters changed, or something moving was in it this frame or the
//! last one; otherwise the hero atlas keeps it as it is.
//!
//! Stills ([`Renderer::render_image`](crate::Renderer::render_image)) draw every tile whole, so
//! they never depend on what earlier frames drew.

use integra_math::hash::Fnv64;

use crate::gpu::Tex;
use crate::math::Mat4;
use crate::shadow::Cascade;
use crate::tier::{self, Tier, Variant};

/// Texels round a moving caster's bounds restored with it: the depth bias's and the
/// rasteriser's reach past its sphere.
pub(crate) const MOVING_MARGIN: f32 = 4.0;

/// What a frame does with one tile of the sun's shadow atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TileWork {
    /// Every caster drawn into it, over a cleared tile (as without the cache).
    Direct,
    /// The static layer drawn into the cache's tile first; the whole tile restored from it, then
    /// the moving casters drawn.
    Refill,
    /// The cached static layer is current: the rectangle given (texels from the tile's corner,
    /// `[x0, y0, x1, y1]`; none: nothing) restored from it, then the moving casters drawn.
    Reuse(Option<[u32; 4]>),
}

/// A frame's shadow work, decided with its plan: per cascade, per hero tile.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShadowWork {
    pub(crate) cascades: Vec<TileWork>,
    /// Per hero shadow, whether its tile is drawn this frame (else it keeps what it holds).
    pub(crate) heroes: Vec<bool>,
}

impl ShadowWork {
    /// Every cascade and hero tile drawn whole (no cache).
    pub(crate) fn direct(cascades: usize, heroes: usize) -> ShadowWork {
        ShadowWork { cascades: vec![TileWork::Direct; cascades], heroes: vec![true; heroes] }
    }

    /// Whether the sun's atlas keeps what it held (some tile is not drawn whole), so tiles drawn
    /// whole are cleared one by one rather than the atlas at once.
    pub(crate) fn sun_kept(&self) -> bool {
        self.cascades.iter().any(|w| *w != TileWork::Direct)
    }

    /// Whether the hero atlas keeps a tile it held.
    pub(crate) fn heroes_kept(&self) -> bool {
        self.heroes.iter().any(|drawn| !drawn)
    }
}

/// What one cascade's tiles hold, by key (a fingerprint of what its static layer is made of).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Tile {
    /// The key the cache's tile was drawn for.
    cached: Option<u64>,
    /// The key of the frame before.
    last: Option<u64>,
    /// What the sun atlas's tile holds: the cached layer of this key, and the moving casters
    /// drawn over it within this rectangle (none: nothing moving). None: not known.
    main: Option<(u64, Option<[u32; 4]>)>,
}

impl Tile {
    /// This frame's work for a cascade whose static layer is `key`, with moving casters within
    /// `moving` (texels from the tile's corner) and `full` the whole tile.
    pub(crate) fn decide(&mut self, key: u64, moving: Option<[u32; 4]>, full: [u32; 4]) -> TileWork {
        let work = if self.cached == Some(key) {
            match self.main {
                Some((held, before)) if held == key => TileWork::Reuse(union(before, moving)),
                _ => TileWork::Reuse(Some(full)),
            }
        } else if self.last == Some(key) {
            self.cached = Some(key);
            TileWork::Refill
        } else {
            TileWork::Direct
        };
        self.main = match work {
            TileWork::Direct => None,
            _ => Some((key, moving)),
        };
        self.last = Some(key);
        work
    }

    /// The sun atlas's tile was drawn whole (a still): what it holds is no longer known.
    pub(crate) fn drawn_whole(&mut self) {
        self.main = None;
        self.last = None;
    }
}

/// What one hero tile holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HeroTile {
    /// The key it was drawn for, and whether something moving was in it.
    drawn: Option<(u64, bool)>,
}

impl HeroTile {
    /// Whether the tile is drawn this frame: its key is `key`, `moving` whether a moving caster
    /// is in it.
    pub(crate) fn decide(&mut self, key: u64, moving: bool) -> bool {
        let draw = moving || self.drawn != Some((key, false));
        self.drawn = Some((key, moving));
        draw
    }
}

/// The bounding rectangle of two (either may be none).
pub(crate) fn union(a: Option<[u32; 4]>, b: Option<[u32; 4]>) -> Option<[u32; 4]> {
    match (a, b) {
        (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        (a, None) => a,
        (None, b) => b,
    }
}

/// The cache's restore and clear pipelines, compiled lazily on first actual cached tile use.
struct CachePipelines {
    restore: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
}

/// The cache's atlas and what restores and clears a tile.
pub(crate) struct ShadowCache {
    device: wgpu::Device,
    tier: Tier,
    format: wgpu::TextureFormat,
    pipeline_cache: Option<wgpu::PipelineCache>,
    layout: wgpu::BindGroupLayout,
    /// The static layers, laid out as the sun's atlas (a tile per cascade).
    pub(crate) atlas: Tex,
    group: wgpu::BindGroup,
    pipelines: std::cell::OnceCell<CachePipelines>,
    pub(crate) tiles: Vec<Tile>,
    pub(crate) heroes: Vec<HeroTile>,
}

/// The pipelines the cache makes: restore and clear.
pub(crate) const PIPELINES: usize = 2;
/// Its shader module's label (`tier.rs`).
pub(crate) const MODULE: &str = "shadow cache";

impl ShadowCache {
    /// A cache for a sun's atlas of `tile`-texel tiles in `format`, at `tier`.
    pub(crate) fn new(
        device: &wgpu::Device,
        tier: Tier,
        tile: u32,
        format: wgpu::TextureFormat,
        pipeline_cache: Option<wgpu::PipelineCache>,
    ) -> ShadowCache {
        let atlas = Tex::new(device, "shadow cache", (tile * 2, tile * 2), format, 1);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow cache"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow cache"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&atlas.view) }],
        });
        ShadowCache {
            device: device.clone(),
            tier,
            format,
            pipeline_cache,
            layout,
            atlas,
            group,
            pipelines: std::cell::OnceCell::new(),
            tiles: Vec::new(),
            heroes: Vec::new(),
        }
    }

    pub(crate) fn prewarm(&self) {
        self.pipelines();
    }

    fn pipelines(&self) -> &CachePipelines {
        self.pipelines.get_or_init(|| {
            let module = tier::shader_module(&self.device, self.tier, MODULE, Variant::FULL);
            let depth = |compare| {
                Some(wgpu::DepthStencilState {
                    format: self.format,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(compare),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                })
            };
            let pipeline = |label, layouts: &[Option<&wgpu::BindGroupLayout>], vertex, fragment: Option<&str>| {
                let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(label),
                    bind_group_layouts: layouts,
                    immediate_size: 0,
                });
                self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(vertex),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: depth(wgpu::CompareFunction::Always),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: fragment.map(|entry| wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &[],
                    }),
                    multiview_mask: None,
                    cache: self.pipeline_cache.as_ref(),
                })
            };
            CachePipelines {
                restore: pipeline("shadow restore", &[Some(&self.layout)], "vs_tile", Some("fs_restore")),
                clear: pipeline("shadow clear", &[], "vs_far", None),
            }
        })
    }

    /// Whether the cache's pipelines have been built yet.
    pub(crate) fn built(&self) -> bool {
        self.pipelines.get().is_some()
    }

    /// Forget what every tile holds (after its atlases were made anew or its pipelines changed).
    pub(crate) fn forget(&mut self) {
        self.tiles.clear();
        self.heroes.clear();
    }

    /// The bytes of WGSL its module is.
    pub(crate) fn shader_bytes(tier: Tier) -> usize {
        tier::module_bytes(tier, MODULE, Variant::FULL)
    }

    /// Clear the pass's scissor rectangle to the far plane (the caller sets it).
    pub(crate) fn clear(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipelines().clear);
        pass.draw(0..3, 0..1);
    }

    /// Restore the pass's scissor rectangle from the cache (the caller sets it; the pass's group
    /// 0 is the cache's after this).
    pub(crate) fn restore(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipelines().restore);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl crate::Renderer {
    /// What this frame's shadow passes draw of each tile: the cascades `cascades`, whose models
    /// reach `moving` (texels of each tile), and the hero shadows whose views are `heroes` (their
    /// lists of the static meshes' views). `still`: a still, drawn whole.
    pub(crate) fn plan_shadows(
        &mut self,
        cascades: &[Cascade],
        moving: &[Option<[u32; 4]>],
        heroes: &[usize],
        still: bool,
    ) -> ShadowWork {
        let Some(cache) = &mut self.shadow_cache else { return ShadowWork::direct(cascades.len(), heroes.len()) };
        if still {
            cache.tiles.iter_mut().for_each(Tile::drawn_whole);
            cache.heroes.clear();
            return ShadowWork::direct(cascades.len(), heroes.len());
        }
        let tile = self.settings.shadow_resolution;
        let full = [0, 0, tile, tile];
        let shadow = self.pipelines.mesh_passes(crate::Pass::Shadow);
        // What a view's static layer is made of (a fingerprint, `key` the view's projection so
        // far): whether the wind sorts what sways into the other layer, its boxes and spheres, its
        // static meshes.
        let layer = |view: usize, mut key: Fnv64| {
            key.write(&[self.meshes.windy as u8]);
            self.box_instances.view_key(view, &mut key);
            self.box_sets.view_key(view, &mut key);
            self.sphere_instances.view_key(view, &mut key);
            let moves = self.meshes.shadow_layers(&shadow, view, &mut key);
            (key.finish(), moves)
        };
        let projection = |view_proj: &Mat4| {
            let mut key = Fnv64::new();
            view_proj.0.as_flattened().iter().for_each(|&x| key.write_f32(x));
            key
        };
        cache.tiles.resize(cascades.len(), Tile::default());
        let mut work = ShadowWork::default();
        for (c, cascade) in cascades.iter().enumerate() {
            let (key, moves) = layer(1 + c, projection(&cascade.view_proj));
            let moving = if moves { Some(full) } else { moving[c] };
            work.cascades.push(cache.tiles[c].decide(key, moving, full));
        }
        cache.heroes.resize(heroes.len(), HeroTile::default());
        for ((i, &list), hero) in heroes.iter().enumerate().zip(&self.local.heroes) {
            let mut key = projection(&hero.view_proj);
            key.write_f32(hero.scale);
            let (key, moves) = layer(list, key);
            work.heroes.push(cache.heroes[i].decide(key, moves || self.shatters.drawn(list)));
        }
        work
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: [u32; 4] = [0, 0, 64, 64];

    #[test]
    fn a_layer_is_cached_once_its_key_holds_for_two_frames() {
        let mut tile = Tile::default();
        assert_eq!(tile.decide(1, None, FULL), TileWork::Direct, "a new key is drawn straight");
        assert_eq!(tile.decide(2, None, FULL), TileWork::Direct, "and so is one that keeps changing");
        assert_eq!(tile.decide(2, None, FULL), TileWork::Refill, "a key seen twice is cached");
        assert_eq!(tile.decide(2, None, FULL), TileWork::Reuse(None), "then nothing is drawn while nothing moves");
        let a = [10, 10, 20, 20];
        assert_eq!(tile.decide(2, Some(a), FULL), TileWork::Reuse(Some(a)), "what moves is drawn over its part");
        let b = [30, 12, 40, 18];
        assert_eq!(
            tile.decide(2, Some(b), FULL),
            TileWork::Reuse(Some([10, 10, 40, 20])),
            "where it was is restored with where it is"
        );
        assert_eq!(tile.decide(2, None, FULL), TileWork::Reuse(Some(b)), "where it left is restored");
        assert_eq!(tile.decide(3, None, FULL), TileWork::Direct, "a change is drawn straight");
        assert_eq!(tile.decide(2, None, FULL), TileWork::Reuse(Some(FULL)), "a key cached before is restored whole");
        tile.drawn_whole();
        assert_eq!(tile.decide(2, None, FULL), TileWork::Reuse(Some(FULL)), "after a still, restored whole");
    }

    #[test]
    fn a_hero_tile_is_drawn_while_anything_in_it_changes() {
        let mut tile = HeroTile::default();
        assert!(tile.decide(1, false), "first drawn");
        assert!(!tile.decide(1, false), "then kept");
        assert!(tile.decide(1, true), "drawn while something moves in it");
        assert!(tile.decide(1, false), "and once after, to clear it");
        assert!(!tile.decide(1, false));
        assert!(tile.decide(2, false), "drawn when it changes");
    }
}
