//! Baked models as compact binary assets: bake once, offline (`integra model pack`), and load in
//! milliseconds where baking would take seconds (the browser).
//!
//! ```text
//! "INTEGRAM"  magic (8 bytes)
//! u32         format version (VERSION)
//! u64         content hash: FNV-1a 64 of everything after the header
//! u64         source hash: of the recipe files and bake settings it was baked from
//! sections    [tag: 4 bytes, length: u64, bytes] ...
//!   META      name, skeleton, slung gear (each slung bone's gear shapes and the body points
//!             that push it: `sling`), materials, decal rects, bounds, report counts, its
//!             levels of detail (each its index count and error), least share of strands
//!   VERT      vertices, quantised (positions 16-bit within their bounds, normals and
//!             tangents octahedral 16-bit, UVs 16-bit, centres of rotation 16-bit within the
//!             same bounds), as byte planes (every vertex's byte 0,
//!             then byte 1, ...), deflated
//!   INDX      indices: the mesh's, then each of its levels' (`far`; META says how many), as byte
//!             planes, deflated
//!   DCAL      decal atlas level 0 (PNG; mips are rebuilt on load)
//!   CLTH      cloth (if any): render ranges, particles (with their collider slots and thin-box
//!             sides), constraints, triangles, pieces, colliders (body capsules and gear: capsule,
//!             box or ellipsoid), render vertices; deflated
//!   GROM      strand hair (if any): a head's hair or a beast's coat: its scalp (if any), the
//!             locks (points 16-bit about its origin within its reach, frames octahedral, how
//!             far out in the hair each point is, the bones each moves with and how the lock
//!             meets what the head wears) and the cover maps of what the head wears and of the skull
//!             (a byte per cell each), deflated; strands are grown from it on load
//!   TEXS      surface textures: width, height; base colour RGB (JPEG) and alpha (PNG); normal
//!             (JPEG); ORM (PNG: it is smooth, and lossless keeps metalness edges exact)
//!   TBLK      or block-compressed surface textures (`tiers::Blocks`): format, width, height,
//!             levels; then base colour's, normal's and ORM's chains, each level's blocks;
//!             deflated
//! ```
//!
//! An asset has at most one of `TEXS` and `TBLK`: `integra model pack` writes one asset per
//! texture tier and format of a model (`tiers`), and a client fetches the one it can afford.
//!
//! Quantisation keeps positions within 0.03 mm on a 2 m model and normals within a hundredth
//! of a degree; JPEG at high quality keeps colour and normal maps visually lossless at a
//! quarter of PNG's size.
//!
//! All numbers little-endian. Unknown sections and a different version are refused. The content hash names the file (`<name>.<hash>.imodel`), so
//! a server can cache it forever; the source hash tells a build whether to bake again.

use integra_math::hash::{Fnv64, fnv64};
use integra_math::vec;

use crate::bake::{Baked, Report, Textures, Vertex};
use crate::decal::Atlas;
use crate::math::V3;
use crate::recipe::{Bone, Material, Skeleton};
use crate::tiers::{BlockFormat, Blocks};

pub const MAGIC: &[u8; 8] = b"INTEGRAM";
/// Bump whenever the layout of a section, the [`Vertex`] or how baking works changes.
pub const VERSION: u32 = 20;
/// The file extension of model assets.
pub const EXTENSION: &str = "imodel";

/// What a model is coarsened to before baking it for a target (a browser build: fewer
/// triangles, smaller textures). Part of an asset's source hash.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// Grid no finer than this (metres).
    pub resolution: f32,
    /// Imported mesh textures no larger than this (texels, longer side).
    pub texture_size: u32,
    /// Detail texels no smaller than this (metres).
    pub texel: f32,
}

impl Budget {
    pub fn apply(&self, model: &mut crate::Model) {
        model.resolution = model.resolution.max(self.resolution);
        for mesh in &mut model.meshes {
            mesh.texture_size = Some(mesh.texture_size.unwrap_or(self.texture_size).min(self.texture_size));
        }
        if let Some(detail) = &mut model.detail {
            detail.texel = detail.texel.max(self.texel);
        }
    }

    /// Mixed into a source hash.
    pub fn hash(&self, h: u64) -> u64 {
        let mut h = Fnv64::resume(h);
        h.write(&self.resolution.to_le_bytes());
        h.write(&self.texture_size.to_le_bytes());
        h.write(&self.texel.to_le_bytes());
        h.finish()
    }
}

/// [`crate::Files`] that hashes every file read through it (path and contents, in order): the
/// source hash of what a recipe was baked from.
pub struct Hashing<'a> {
    pub inner: &'a dyn crate::Files,
    hash: std::cell::Cell<Fnv64>,
}

impl<'a> Hashing<'a> {
    pub fn new(inner: &'a dyn crate::Files) -> Hashing<'a> {
        let mut hash = Fnv64::new();
        hash.write(MAGIC);
        hash.write(&VERSION.to_le_bytes());
        Hashing { inner, hash: std::cell::Cell::new(hash) }
    }

    pub fn hash(&self) -> u64 {
        self.hash.get().finish()
    }

    fn mix(&self, path: &str, bytes: Option<&[u8]>) {
        let mut h = self.hash.get();
        h.write(path.as_bytes());
        h.write(bytes.unwrap_or(b"\0missing"));
        self.hash.set(h);
    }
}

impl crate::Files for Hashing<'_> {
    fn read(&self, path: &str) -> Option<String> {
        let text = self.inner.read(path);
        self.mix(path, text.as_deref().map(str::as_bytes));
        text
    }

    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        let bytes = self.inner.read_bytes(path);
        self.mix(path, bytes.as_deref());
        bytes
    }
}

/// The header of an asset, readable without decoding the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: u32,
    pub content: u64,
    pub source: u64,
}

const HEADER: usize = 8 + 4 + 8 + 8;

pub fn header(bytes: &[u8]) -> Result<Header, String> {
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return Err("not an integra model asset".into());
    }
    let mut r = Reader { bytes: &bytes[8..HEADER], at: 0 };
    Ok(Header { version: r.u32()?, content: r.u64()?, source: r.u64()? })
}

/// Encode a baked model. `source` is the hash of what it was baked from (see [`header`]). Its
/// surface maps go as `blocks` if given (the same maps, compressed: `tiers`), else as baked.
pub fn write(baked: &Baked, source: u64, blocks: Option<&Blocks>) -> Result<Vec<u8>, String> {
    let mut payload = Vec::new();
    let mut section = |tag: &[u8; 4], body: Vec<u8>| {
        payload.extend_from_slice(tag);
        payload.extend_from_slice(&(body.len() as u64).to_le_bytes());
        payload.extend_from_slice(&body);
    };

    section(b"META", write_meta(baked));

    let (lo, hi) = vertex_bounds(&baked.vertices);
    let mut w = Writer::default();
    w.v3(lo);
    w.v3(hi);
    let packed: Vec<u8> = baked.vertices.iter().flat_map(|v| quantise(v, lo, hi)).collect();
    w.0.extend_from_slice(&deflate(&planes(&packed, PACKED)));
    section(b"VERT", w.0);
    section(b"INDX", deflate(&planes(bytemuck::cast_slice(&with_levels(baked)), 4)));

    let atlas = &baked.atlas;
    let mut w = Writer::default();
    w.u32(atlas.width);
    w.u32(atlas.height);
    w.u32(atlas.levels.len() as u32);
    w.blob(&png(atlas.width, atlas.height, &atlas.levels[0])?);
    section(b"DCAL", w.0);

    if let Some(cloth) = &baked.cloth {
        section(b"CLTH", deflate(&write_cloth(cloth)));
    }
    if let Some(groom) = &baked.groom {
        section(b"GROM", deflate(&write_groom(groom)));
    }

    if let Some(b) = blocks.or(baked.blocks.as_ref()) {
        if !b.valid() {
            return Err(format!("{}: its compressed maps are not whole chains", baked.name));
        }
        let mut w = Writer::default();
        w.u32(b.format.code());
        w.u32(b.width);
        w.u32(b.height);
        w.u32(b.base_color.len() as u32);
        for level in b.base_color.iter().chain(&b.normal).chain(&b.orm) {
            w.0.extend_from_slice(level);
        }
        section(b"TBLK", deflate(&w.0));
    } else if let Some(t) = &baked.textures {
        let mut w = Writer::default();
        w.u32(t.width);
        w.u32(t.height);
        let rgb = |rgba: &[u8]| rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>();
        let alpha = |rgba: &[u8]| rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<u8>>();
        w.blob(&jpeg(t.width, t.height, &rgb(&t.base_color), 92)?);
        w.blob(&png_gray(t.width, t.height, &alpha(&t.base_color))?);
        w.blob(&jpeg(t.width, t.height, &rgb(&t.normal), 95)?);
        w.blob(&png(t.width, t.height, &t.orm)?);
        section(b"TEXS", w.0);
    }

    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&fnv64(&payload).to_le_bytes());
    out.extend_from_slice(&source.to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// The indices an asset keeps: the mesh's, then each of its levels'.
fn with_levels(baked: &Baked) -> Vec<u32> {
    let levels = baked.levels.iter().map(|l| l.indices.as_slice());
    std::iter::once(baked.indices.as_slice()).chain(levels).collect::<Vec<_>>().concat()
}

/// The `META` section of `baked`.
fn write_meta(baked: &Baked) -> Vec<u8> {
    let mut w = Writer::default();
    w.str(&baked.name);
    w.u32(baked.skeleton.bones.len() as u32);
    for b in &baked.skeleton.bones {
        w.str(&b.name);
        w.u32(b.parent.map_or(u32::MAX, |p| p as u32));
        w.v3(b.at);
    }
    w.u32(baked.slings.len() as u32);
    for s in &baked.slings {
        w.0.push(s.bone);
        w.f32(s.turn);
        w.u32(s.gear.len() as u32);
        for g in &s.gear {
            write_shape(&mut w, &g.shape);
            w.f32(g.side);
        }
        w.u32(s.sentinels.len() as u32);
        for p in &s.sentinels {
            w.v3(p.rest);
            w.0.extend_from_slice(&p.joints);
            w.0.extend_from_slice(&p.weights);
            w.v3(p.centre);
            w.f32(p.clearance);
        }
    }
    w.u32(baked.materials.len() as u32);
    for m in &baked.materials {
        w.str(&m.name);
        m.color.iter().for_each(|&c| w.f32(c));
        w.f32(m.rim);
        m.outline.iter().for_each(|&c| w.f32(c));
        for x in [
            m.outline_width,
            m.roughness,
            m.metalness,
            m.subsurface,
            m.sheen,
            m.anisotropy,
            m.coat,
            m.coat_roughness,
            m.emissive,
        ] {
            w.f32(x);
        }
    }
    w.u32(baked.decal_rects.len() as u32);
    baked.decal_rects.iter().flatten().for_each(|&x| w.f32(x));
    w.v3(baked.bounds.0);
    w.v3(baked.bounds.1);
    let r = &baked.report;
    for x in [
        r.vertices,
        r.triangles,
        r.culled,
        r.charts,
        r.texels,
        r.seams,
        r.part_vertices,
        r.hair_cards,
        r.hair_strands,
        r.cloth_particles,
        r.cloth_pins,
    ] {
        w.u32(x as u32);
    }
    w.f32(r.texel);
    w.u32(baked.levels.len() as u32);
    for level in &baked.levels {
        w.u32(level.indices.len() as u32);
        w.f32(level.error);
    }
    w.f32(baked.least_strands.unwrap_or(0.0));
    w.0
}

/// An asset decoded but not yet put together: the costly part of [`read`] done (checking it,
/// inflating, decoding its images), the rest kept as the bytes it was stored as, cheap to parse
/// ([`Decoded::assemble`]). Every part is a plain buffer, so the costly part can run on another
/// thread (a browser's worker) and hand the parts over.
pub struct Decoded {
    /// The `META` section, as stored.
    pub meta: Vec<u8>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub atlas: Atlas,
    pub textures: Option<Textures>,
    /// Its surface maps block-compressed (an asset has these or `textures`, or neither).
    pub blocks: Option<Blocks>,
    /// The `CLTH` section, inflated.
    pub cloth: Option<Vec<u8>>,
    /// The `GROM` section, inflated.
    pub groom: Option<Vec<u8>>,
}

/// Decode an asset into a model ready to draw ([`decode`], then [`Decoded::assemble`]). Material
/// detail layers are not stored (they are baked into the textures already); the report keeps
/// counts, not warnings.
pub fn read(bytes: &[u8]) -> Result<Baked, String> {
    decode(bytes)?.assemble()
}

/// The costly part of [`read`]: check the asset, inflate its sections and decode its images.
pub fn decode(bytes: &[u8]) -> Result<Decoded, String> {
    let sections = sections(bytes)?;
    let missing = |what: &str| format!("model asset has no {what} section");
    let meta = sections.meta.ok_or_else(|| missing("META"))?.to_vec();

    let mut r = Reader { bytes: sections.verts.ok_or_else(|| missing("VERT"))?, at: 0 };
    let (lo, hi) = (r.v3()?, r.v3()?);
    let packed = unplanes(&inflate(&r.bytes[r.at..])?, PACKED)?;
    let vertices: Vec<Vertex> = packed.as_chunks::<PACKED>().0.iter().map(|p| unquantise(p, lo, hi)).collect();
    let index_bytes = unplanes(&inflate(sections.indices.ok_or_else(|| missing("INDX"))?)?, 4)?;
    let indices: Vec<u32> = bytemuck::pod_collect_to_vec(&index_bytes);
    if indices.iter().any(|&i| i as usize >= vertices.len()) {
        return Err("model asset has indices past its vertices".into());
    }

    let mut r = Reader { bytes: sections.decals.ok_or_else(|| missing("DCAL"))?, at: 0 };
    let (width, height, _levels) = (r.u32()?, r.u32()?, r.u32()?);
    let level0 = unpng(r.blob()?, width, height)?;
    let atlas = Atlas { width, height, levels: crate::decal::mip_chain(level0, width, height) };

    let (textures, blocks) = sections.maps()?;
    Ok(Decoded {
        meta,
        vertices,
        indices,
        atlas,
        textures,
        blocks,
        cloth: sections.cloth.map(inflate).transpose()?,
        groom: sections.groom.map(inflate).transpose()?,
    })
}

/// An asset's surface maps alone (as [`decode`] has them: decoded, or block-compressed), the
/// rest of it checked and left as it is: a finer tier of a model already had
/// (`integra model pack` writes each tier as a whole asset).
pub fn decode_maps(bytes: &[u8]) -> Result<(Option<Textures>, Option<Blocks>), String> {
    sections(bytes)?.maps()
}

/// An asset's sections, as stored.
#[derive(Default)]
struct Sections<'a> {
    meta: Option<&'a [u8]>,
    verts: Option<&'a [u8]>,
    indices: Option<&'a [u8]>,
    decals: Option<&'a [u8]>,
    textures: Option<&'a [u8]>,
    blocks: Option<&'a [u8]>,
    cloth: Option<&'a [u8]>,
    groom: Option<&'a [u8]>,
}

/// Check the asset (its version and content hash) and find its sections.
fn sections(bytes: &[u8]) -> Result<Sections<'_>, String> {
    let head = header(bytes)?;
    if head.version != VERSION {
        return Err(format!("model asset version {} (this build reads {VERSION}): pack it again", head.version));
    }
    let payload = &bytes[HEADER..];
    if fnv64(payload) != head.content {
        return Err("model asset is damaged (content hash mismatch)".into());
    }
    let mut r = Reader { bytes: payload, at: 0 };
    let mut s = Sections::default();
    while r.at < payload.len() {
        let tag: [u8; 4] = r.take(4)?.try_into().unwrap();
        let len = r.u64()? as usize;
        let body = Some(r.take(len)?);
        match &tag {
            b"META" => s.meta = body,
            b"VERT" => s.verts = body,
            b"INDX" => s.indices = body,
            b"DCAL" => s.decals = body,
            b"TEXS" => s.textures = body,
            b"TBLK" => s.blocks = body,
            b"CLTH" => s.cloth = body,
            b"GROM" => s.groom = body,
            _ => return Err(format!("unknown model asset section: {tag:?}")),
        }
    }
    Ok(s)
}

impl Sections<'_> {
    /// The surface maps, decoded (`TEXS`) or inflated (`TBLK`).
    fn maps(&self) -> Result<(Option<Textures>, Option<Blocks>), String> {
        let textures = match self.textures {
            Some(body) => {
                let mut r = Reader { bytes: body, at: 0 };
                let (width, height) = (r.u32()?, r.u32()?);
                let with_alpha = |r: &mut Reader| -> Result<Vec<u8>, String> {
                    let mut rgba = unpng(r.blob()?, width, height)?;
                    let alpha = unpng(r.blob()?, width, height)?;
                    for (px, a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(alpha.as_chunks::<4>().0.iter()) {
                        // A gray PNG decodes to RGBA with the gray value in every colour channel.
                        px[3] = a[0];
                    }
                    Ok(rgba)
                };
                let base_color = with_alpha(&mut r)?;
                let normal = unpng(r.blob()?, width, height)?;
                let orm = unpng(r.blob()?, width, height)?;
                Some(Textures { width, height, base_color, normal, orm })
            }
            None => None,
        };
        let blocks = match self.blocks {
            Some(body) => {
                let body = inflate(body)?;
                let mut r = Reader { bytes: &body, at: 0 };
                let format = BlockFormat::of_code(r.u32()?).ok_or("model asset has maps in an unknown format")?;
                let (width, height, levels) = (r.u32()?, r.u32()?, r.u32()? as usize);
                let mut chain = || -> Result<Vec<Vec<u8>>, String> {
                    (0..levels).map(|l| Ok(r.take(Blocks::level_bytes(width, height, l))?.to_vec())).collect()
                };
                let (base_color, normal, orm) = (chain()?, chain()?, chain()?);
                let blocks = Blocks { format, width, height, base_color, normal, orm };
                if !blocks.valid() {
                    return Err("model asset's compressed maps are not whole chains".into());
                }
                Some(blocks)
            }
            None => None,
        };
        Ok((textures, blocks))
    }
}

impl Decoded {
    /// A baked model as the parts [`decode`] makes of its asset, without encoding it: its
    /// vertices, indices, decal atlas and maps go as baked (neither quantised nor compressed),
    /// its strand hair and cloth as an asset keeps them, and what an asset leaves out is left out
    /// here too (material detail layers, the report's warnings). For handing a model baked on
    /// another thread over in plain buffers.
    pub fn of(baked: Baked) -> Decoded {
        let meta = write_meta(&baked);
        Decoded {
            meta,
            cloth: baked.cloth.as_ref().map(write_cloth),
            groom: baked.groom.as_ref().map(write_groom),
            indices: with_levels(&baked),
            vertices: baked.vertices,
            atlas: baked.atlas,
            textures: baked.textures,
            blocks: baked.blocks,
        }
    }

    /// Put the model together (parsing what is left: cheap).
    pub fn assemble(mut self) -> Result<Baked, String> {
        let Meta { name, skeleton, slings, materials, decal_rects, bounds, report, levels, least_strands } =
            read_meta(&self.meta)?;
        // Each cut off the end, coarsest first.
        let mut levels = levels
            .into_iter()
            .rev()
            .map(|(count, error)| match self.indices.len().checked_sub(count) {
                Some(at) if count % 3 == 0 => Ok(crate::far::Level { indices: self.indices.split_off(at), error }),
                _ => Err("a model asset's level of detail is not whole triangles of its indices".to_string()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        levels.reverse();
        let cloth = match &self.cloth {
            Some(bytes) => Some(read_cloth(bytes, self.vertices.len(), self.indices.len())?),
            None => None,
        };
        let groom = match &self.groom {
            Some(bytes) => Some(read_groom(bytes, skeleton.bones.len(), materials.len())?),
            None => None,
        };
        Ok(Baked {
            name,
            vertices: self.vertices,
            indices: self.indices,
            skeleton,
            materials,
            atlas: self.atlas,
            textures: self.textures,
            blocks: self.blocks,
            decal_rects,
            bounds,
            cloth,
            groom,
            slings,
            levels,
            least_strands,
            report,
        })
    }

    /// The model's strand hair, as [`Decoded::assemble`] parses it (if it has any).
    pub fn groom(&self) -> Result<Option<crate::hair::Groom>, String> {
        let Some(bytes) = &self.groom else { return Ok(None) };
        let meta = read_meta(&self.meta)?;
        read_groom(bytes, meta.skeleton.bones.len(), meta.materials.len()).map(Some)
    }
}

/// What the `META` section says.
struct Meta {
    name: String,
    skeleton: Skeleton,
    slings: Vec<crate::sling::Sling>,
    materials: Vec<Material>,
    decal_rects: Vec<[f32; 4]>,
    bounds: (V3, V3),
    report: Report,
    /// Each level of detail's index count (their indices follow the mesh's: `INDX`) and error.
    levels: Vec<(usize, f32)>,
    least_strands: Option<f32>,
}

fn read_meta(bytes: &[u8]) -> Result<Meta, String> {
    let mut r = Reader { bytes, at: 0 };
    let name = r.str()?;
    let mut skeleton = Skeleton::default();
    for _ in 0..r.u32()? {
        let name = r.str()?;
        let parent = r.u32()?;
        skeleton.bones.push(Bone { name, parent: (parent != u32::MAX).then_some(parent as usize), at: r.v3()? });
    }
    let bad = || "model asset has bad slung gear".to_string();
    let mut slings = Vec::new();
    for _ in 0..r.u32()? {
        let bone = r.take(1)?[0];
        let turn = r.f32()?;
        let mut gear = Vec::new();
        for _ in 0..r.u32()? {
            gear.push(crate::sling::Gear { shape: read_shape(&mut r)?, side: r.f32()? });
        }
        let mut sentinels = Vec::new();
        let n = r.u32()? as usize;
        if n.saturating_mul(36) > r.bytes.len() - r.at {
            return Err(bad());
        }
        for _ in 0..n {
            let rest = r.v3()?;
            let joints: [u8; 4] = r.take(4)?.try_into().unwrap();
            let weights: [u8; 4] = r.take(4)?.try_into().unwrap();
            sentinels.push(crate::sling::Sentinel { rest, joints, weights, centre: r.v3()?, clearance: r.f32()? });
        }
        let bones = skeleton.bones.len();
        if bone as usize >= bones || sentinels.iter().any(|s| s.joints.iter().any(|&j| j as usize >= bones)) {
            return Err(bad());
        }
        slings.push(crate::sling::Sling::new(bone, gear, turn, sentinels));
    }
    let mut materials = Vec::new();
    for _ in 0..r.u32()? {
        let name = r.str()?;
        let color = [r.f32()?, r.f32()?, r.f32()?];
        let rim = r.f32()?;
        let outline = [r.f32()?, r.f32()?, r.f32()?];
        materials.push(Material {
            name,
            color,
            rim,
            outline,
            outline_width: r.f32()?,
            roughness: r.f32()?,
            metalness: r.f32()?,
            subsurface: r.f32()?,
            sheen: r.f32()?,
            anisotropy: r.f32()?,
            coat: r.f32()?,
            coat_roughness: r.f32()?,
            emissive: r.f32()?,
            detail: Vec::new(),
        });
    }
    let mut decal_rects = Vec::new();
    for _ in 0..r.u32()? {
        decal_rects.push([r.f32()?, r.f32()?, r.f32()?, r.f32()?]);
    }
    let bounds = (r.v3()?, r.v3()?);
    let report = Report {
        vertices: r.u32()? as usize,
        triangles: r.u32()? as usize,
        culled: r.u32()? as usize,
        charts: r.u32()? as usize,
        texels: r.u32()? as usize,
        seams: r.u32()? as usize,
        part_vertices: r.u32()? as usize,
        hair_cards: r.u32()? as usize,
        hair_strands: r.u32()? as usize,
        cloth_particles: r.u32()? as usize,
        cloth_pins: r.u32()? as usize,
        texel: r.f32()?,
        ..Report::default()
    };
    let levels = (0..r.u32()?).map(|_| Ok((r.u32()? as usize, r.f32()?))).collect::<Result<_, String>>()?;
    let least_strands = Some(r.f32()?).filter(|&s| s > 0.0);

    Ok(Meta { name, skeleton, slings, materials, decal_rects, bounds, report, levels, least_strands })
}

// ---- strand hair --------------------------------------------------------------------------------

/// The least reach a groom's 16-bit positions are kept within (metres from its origin): a head's.
const GROOM_REACH: f32 = 0.8;

/// A groom's origin (its scalp's centre, or a coat's middle) and the reach its points lie within.
fn groom_frame(g: &crate::hair::Groom) -> (V3, f32) {
    let points = || g.locks.iter().flat_map(|l| l.points.iter().copied());
    let origin = match &g.scalp {
        Some(scalp) => scalp.c,
        None => {
            let (lo, hi) = points().fold((V3::splat(f32::MAX), V3::splat(f32::MIN)), |(lo, hi), p| (lo.min(p), hi.max(p)));
            if lo.x > hi.x { V3::ZERO } else { (lo + hi) * 0.5 }
        }
    };
    let reach = points().map(|p| (p - origin).abs().max_element()).fold(GROOM_REACH, f32::max);
    (origin, reach)
}

fn write_groom(g: &crate::hair::Groom) -> Vec<u8> {
    let mut w = Writer::default();
    let (origin, reach) = groom_frame(g);
    w.u32(g.material as u32);
    w.u32(g.scalp.is_some() as u32);
    if let Some(scalp) = &g.scalp {
        w.v3(scalp.c);
        w.v3(scalp.r);
        scalp.hairline.iter().for_each(|&x| w.f32(x));
    }
    w.v3(origin);
    w.f32(reach);
    w.f32(g.width);
    w.f32(g.detail);
    w.f32(g.segment);
    w.u32(g.locks.len() as u32);
    let coord = |x: f32| ((x / reach).clamp(-1.0, 1.0) * 32767.0).round() as i16;
    for l in &g.locks {
        w.u32(l.points.len() as u32);
        for k in 0..l.points.len() {
            let p = l.points[k] - origin;
            for c in [p.x, p.y, p.z] {
                w.0.extend_from_slice(&coord(c).to_le_bytes());
            }
            w.0.extend_from_slice(&octahedral(l.across[k].to_array()));
            w.0.extend_from_slice(&octahedral(l.out[k].to_array()));
            w.0.push((l.outer.get(k).copied().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        for x in [l.width, l.taper, l.clump, l.round, l.wave, l.stagger, l.depth, l.random] {
            w.f32(x);
        }
        l.root.iter().chain(&l.tip).for_each(|&c| w.f32(c));
        w.u32(l.count as u32);
        w.0.extend_from_slice(&[l.root_bone, l.tip_bone]);
        l.blend.iter().for_each(|&b| w.f32(b));
        w.u32(match l.pass {
            crate::hair::Pass::Under => 0,
            crate::hair::Pass::Over => 1,
            crate::hair::Pass::Free => 2,
        });
    }
    for map in [g.cover.as_ref().map(|c| &c.heights), g.cover.as_ref().map(|c| &c.skull)] {
        let map = map.map_or(&[][..], |m| m.as_slice());
        w.u32(map.len() as u32);
        w.0.extend_from_slice(map);
    }
    w.0
}

fn read_groom(bytes: &[u8], bones: usize, materials: usize) -> Result<crate::hair::Groom, String> {
    use crate::hair::{Groom, Lock, Scalp};
    let bad = || "model asset has a bad groom".to_string();
    let mut r = Reader { bytes, at: 0 };
    let material = r.u32()?;
    if material as usize >= materials.max(1) {
        return Err(bad());
    }
    let scalp = match r.u32()? {
        0 => None,
        1 => {
            let (c, radii) = (r.v3()?, r.v3()?);
            Some(Scalp { c, r: radii, hairline: [r.f32()?, r.f32()?, r.f32()?] })
        }
        _ => return Err(bad()),
    };
    let (origin, reach) = (r.v3()?, r.f32()?);
    let (width, detail, segment) = (r.f32()?, r.f32()?, r.f32()?);
    if !(reach.is_finite() && reach > 0.0) {
        return Err(bad());
    }
    let count = r.u32()? as usize;
    if count > bytes.len() / 16 {
        return Err(bad());
    }
    let mut locks = Vec::with_capacity(count);
    for _ in 0..count {
        let n = r.u32()? as usize;
        if !(2..=64).contains(&n) {
            return Err(bad());
        }
        let (mut points, mut across, mut out) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        let mut outer = Vec::with_capacity(n);
        for _ in 0..n {
            let raw = r.take(15)?;
            outer.push(raw[14] as f32 / 255.0);
            let coord = |k: usize| i16::from_le_bytes([raw[k], raw[k + 1]]) as f32 / 32767.0 * reach;
            points.push(origin + V3::new(coord(0), coord(2), coord(4)));
            across.push(V3::from(from_octahedral(&raw[6..10])));
            out.push(V3::from(from_octahedral(&raw[10..14])));
        }
        let mut f = [0.0f32; 8];
        for x in &mut f {
            *x = r.f32()?;
        }
        let root = [r.f32()?, r.f32()?, r.f32()?];
        let tip = [r.f32()?, r.f32()?, r.f32()?];
        let lock_count = r.u32()?;
        let [root_bone, tip_bone] = [r.take(1)?[0], r.take(1)?[0]];
        let blend = [r.f32()?, r.f32()?];
        let pass = match r.u32()? {
            0 => crate::hair::Pass::Under,
            1 => crate::hair::Pass::Over,
            2 => crate::hair::Pass::Free,
            _ => return Err(bad()),
        };
        if root_bone as usize >= bones || tip_bone as usize >= bones || lock_count > u16::MAX as u32 {
            return Err(bad());
        }
        let [width, taper, clump, round, wave, stagger, depth, random] = f;
        locks.push(Lock {
            points,
            across,
            out,
            width,
            taper,
            clump,
            round,
            wave,
            stagger,
            count: lock_count as u16,
            depth,
            random,
            root,
            tip,
            root_bone,
            tip_bone,
            blend,
            pass,
            outer,
        });
    }
    let mut map = || -> Result<Vec<u8>, String> {
        match r.u32()? as usize {
            0 => Ok(Vec::new()),
            n if n == crate::hair::cover::AROUND * crate::hair::cover::UP => Ok(r.take(n)?.to_vec()),
            _ => Err(bad()),
        }
    };
    let (heights, skull) = (map()?, map()?);
    let cover = (!heights.is_empty() || !skull.is_empty()).then_some(crate::hair::Cover { heights, skull });
    Ok(Groom { material: material as u8, scalp, width, detail, segment, locks, cover })
}

// ---- cloth --------------------------------------------------------------------------------------

fn write_cloth(c: &crate::cloth::Cloth) -> Vec<u8> {
    let mut w = Writer::default();
    w.u32(c.first_vertex);
    w.u32(c.first_index);
    w.u32(c.particles.len() as u32);
    for p in &c.particles {
        w.v3(p.rest);
        w.0.extend_from_slice(&p.joints);
        w.0.extend_from_slice(&p.weights);
        w.v3(p.centre);
        w.f32(p.inv_mass);
        w.f32(p.reach);
        w.u32(p.anchor);
        w.f32(p.anchor_length);
        w.u32(p.frame);
        w.f32(p.frame_sign);
        w.u32(p.piece as u32);
        w.0.extend_from_slice(&p.colliders);
        w.0.push(p.sides);
    }
    w.u32(c.constraints.len() as u32);
    for k in &c.constraints {
        w.u32(k.a);
        w.u32(k.b);
        w.f32(k.rest);
        w.f32(k.stiffness);
    }
    w.u32(c.triangles.len() as u32);
    c.triangles.iter().flatten().for_each(|&i| w.u32(i));
    w.u32(c.pieces.len() as u32);
    for p in &c.pieces {
        w.str(&p.name);
        w.u32(p.start);
        w.u32(p.end);
        let q = &p.params;
        for x in [q.stiffness, q.shear, q.bend, q.drag, q.mass, q.thickness, q.reach, q.damping, q.gravity] {
            w.f32(x);
        }
    }
    w.u32(c.colliders.len() as u32);
    for k in &c.colliders {
        w.0.extend_from_slice(&[k.bone, k.gear as u8]);
        write_shape(&mut w, &k.shape);
    }
    w.u32(c.render.len() as u32);
    for r in &c.render {
        w.u32(r.particle | (r.inner as u32) << 31);
        r.tangent.iter().for_each(|&x| w.f32(x));
    }
    w.0
}

/// A collider's shape: its kind (0 capsule, 1 box, 2 ellipsoid), then its numbers.
fn write_shape(w: &mut Writer, shape: &crate::cloth::ColliderShape) {
    use crate::cloth::ColliderShape;
    let rotation = |w: &mut Writer, q: crate::math::Quat| [q.x, q.y, q.z, q.w].into_iter().for_each(|x| w.f32(x));
    match *shape {
        ColliderShape::Capsule { a, b, ra, rb } => {
            w.0.push(0);
            w.v3(a);
            w.v3(b);
            w.f32(ra);
            w.f32(rb);
        }
        ColliderShape::Box { c, rotation: q, core, round } => {
            w.0.push(1);
            w.v3(c);
            rotation(w, q);
            w.v3(core);
            w.f32(round);
        }
        ColliderShape::Ellipsoid { c, rotation: q, r } => {
            w.0.push(2);
            w.v3(c);
            rotation(w, q);
            w.v3(r);
        }
    }
}

/// [`write_shape`]'s shape back.
fn read_shape(r: &mut Reader) -> Result<crate::cloth::ColliderShape, String> {
    use crate::cloth::ColliderShape;
    let rotation = |r: &mut Reader| -> Result<crate::math::Quat, String> {
        Ok(crate::math::Quat { x: r.f32()?, y: r.f32()?, z: r.f32()?, w: r.f32()? })
    };
    Ok(match r.take(1)?[0] {
        0 => ColliderShape::Capsule { a: r.v3()?, b: r.v3()?, ra: r.f32()?, rb: r.f32()? },
        1 => ColliderShape::Box { c: r.v3()?, rotation: rotation(r)?, core: r.v3()?, round: r.f32()? },
        2 => ColliderShape::Ellipsoid { c: r.v3()?, rotation: rotation(r)?, r: r.v3()? },
        _ => return Err("model asset has a collider of an unknown shape".into()),
    })
}

fn read_cloth(bytes: &[u8], vertices: usize, indices: usize) -> Result<crate::cloth::Cloth, String> {
    use crate::cloth::{Cloth, Collider, Constraint, Params, Particle, PieceInfo, RenderVertex, SLOTS};
    let mut r = Reader { bytes, at: 0 };
    let mut c = Cloth::default();
    c.first_vertex = r.u32()?;
    c.first_index = r.u32()?;
    let bad = || "model asset has bad cloth".to_string();
    let count = |r: &mut Reader, each: usize| -> Result<usize, String> {
        let n = r.u32()? as usize;
        if n.saturating_mul(each) > r.bytes.len() - r.at { Err(bad()) } else { Ok(n) }
    };
    for _ in 0..count(&mut r, 61 + SLOTS)? {
        let rest = r.v3()?;
        let joints: [u8; 4] = r.take(4)?.try_into().unwrap();
        let weights: [u8; 4] = r.take(4)?.try_into().unwrap();
        c.particles.push(Particle {
            rest,
            joints,
            weights,
            centre: r.v3()?,
            inv_mass: r.f32()?,
            reach: r.f32()?,
            anchor: r.u32()?,
            anchor_length: r.f32()?,
            frame: r.u32()?,
            frame_sign: r.f32()?,
            piece: r.u32()? as u16,
            colliders: r.take(SLOTS)?.try_into().unwrap(),
            sides: r.take(1)?[0],
        });
    }
    for _ in 0..count(&mut r, 16)? {
        c.constraints.push(Constraint { a: r.u32()?, b: r.u32()?, rest: r.f32()?, stiffness: r.f32()? });
    }
    for _ in 0..count(&mut r, 12)? {
        c.triangles.push([r.u32()?, r.u32()?, r.u32()?]);
    }
    for _ in 0..count(&mut r, 8)? {
        let name = r.str()?;
        let (start, end) = (r.u32()?, r.u32()?);
        let mut q = [0.0f32; 9];
        for x in &mut q {
            *x = r.f32()?;
        }
        let [stiffness, shear, bend, drag, mass, thickness, reach, damping, gravity] = q;
        let params = Params { stiffness, shear, bend, drag, mass, thickness, reach, damping, gravity };
        c.pieces.push(PieceInfo { name, start, end, params });
    }
    for _ in 0..count(&mut r, 35)? {
        let [bone, gear]: [u8; 2] = r.take(2)?.try_into().unwrap();
        let shape = read_shape(&mut r)?;
        c.colliders.push(Collider { bone, gear: gear != 0, shape });
    }
    for _ in 0..count(&mut r, 16)? {
        let p = r.u32()?;
        c.render.push(RenderVertex {
            particle: p & 0x7fff_ffff,
            inner: p >> 31 != 0,
            tangent: [r.f32()?, r.f32()?, r.f32()?],
        });
    }
    // Everything must point within itself and the mesh.
    let n = c.particles.len() as u32;
    let ok = c.first_vertex as usize + c.render.len() == vertices
        && c.first_index as usize <= indices
        && c.particles.iter().all(|p| {
            p.frame < n
                && p.anchor < n
                && (p.piece as usize) < c.pieces.len()
                && p.colliders.iter().all(|&k| k == crate::cloth::NONE || (k as usize) < c.colliders.len())
        })
        && c.constraints.iter().all(|k| k.a < n && k.b < n)
        && c.triangles.iter().flatten().all(|&i| i < n)
        && c.render.iter().all(|v| v.particle < n)
        && c.pieces.iter().all(|p| p.start <= p.end && p.end <= n);
    if !ok {
        return Err(bad());
    }
    c.prepare_normals();
    Ok(c)
}

// ---- vertices -----------------------------------------------------------------------------------

/// Bytes per quantised vertex.
const PACKED: usize = 42;

fn vertex_bounds(vertices: &[Vertex]) -> (V3, V3) {
    let mut lo = V3::splat(f32::MAX);
    let mut hi = V3::splat(f32::MIN);
    for v in vertices {
        for p in [v.position, v.centre] {
            lo = lo.min(V3::from(p));
            hi = hi.max(V3::from(p));
        }
    }
    if vertices.is_empty() { (V3::ZERO, V3::ZERO) } else { (lo, hi) }
}

fn unorm16(x: f32) -> [u8; 2] {
    ((x.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes()
}

fn from_unorm16(b: &[u8]) -> f32 {
    u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0
}

/// A direction as two 16-bit coordinates on the octahedron ([`vec::octahedral`] quantised).
fn octahedral(v: [f32; 3]) -> [u8; 4] {
    let [x, y] = vec::octahedral(v);
    let [a, b] = unorm16(x * 0.5 + 0.5);
    let [c, d] = unorm16(y * 0.5 + 0.5);
    [a, b, c, d]
}

fn from_octahedral(b: &[u8]) -> [f32; 3] {
    vec::from_octahedral([from_unorm16(&b[0..2]) * 2.0 - 1.0, from_unorm16(&b[2..4]) * 2.0 - 1.0])
}

fn quantise(v: &Vertex, lo: V3, hi: V3) -> [u8; PACKED] {
    let mut out = [0u8; PACKED];
    let size = (hi - lo).max(V3::splat(1e-6));
    let p = (V3::from(v.position) - lo).div_elem(size).to_array();
    for k in 0..3 {
        out[k * 2..k * 2 + 2].copy_from_slice(&unorm16(p[k]));
    }
    out[6..10].copy_from_slice(&octahedral(v.normal));
    let t = [v.tangent[0], v.tangent[1], v.tangent[2]];
    let has_tangent = t.iter().any(|&c| c != 0.0);
    out[10..14].copy_from_slice(&octahedral(t));
    out[14..16].copy_from_slice(&unorm16(v.uv[0]));
    out[16..18].copy_from_slice(&unorm16(v.uv[1]));
    out[18..22].copy_from_slice(&v.joints);
    out[22..26].copy_from_slice(&v.weights);
    // Decal coordinates may run a little outside 0..1.
    out[26..28].copy_from_slice(&unorm16((v.decal_uv[0] + 0.5) * 0.5));
    out[28..30].copy_from_slice(&unorm16((v.decal_uv[1] + 0.5) * 0.5));
    out[30] = (v.decal_fade.clamp(0.0, 1.0) * 255.0).round() as u8;
    out[31..35].copy_from_slice(&v.material.to_le_bytes());
    out[35] = has_tangent as u8 | ((v.tangent[3] < 0.0) as u8) << 1;
    let c = (V3::from(v.centre) - lo).div_elem(size).to_array();
    for k in 0..3 {
        out[36 + k * 2..38 + k * 2].copy_from_slice(&unorm16(c[k]));
    }
    out
}

fn unquantise(b: &[u8], lo: V3, hi: V3) -> Vertex {
    let size = hi - lo;
    let position = [0, 1, 2].map(|k| lo.to_array()[k] + from_unorm16(&b[k * 2..]) * size.to_array()[k]);
    let t = from_octahedral(&b[10..14]);
    let tangent = if b[35] & 1 != 0 { [t[0], t[1], t[2], if b[35] & 2 != 0 { -1.0 } else { 1.0 }] } else { [0.0; 4] };
    Vertex {
        position,
        normal: from_octahedral(&b[6..10]),
        tangent,
        uv: [from_unorm16(&b[14..]), from_unorm16(&b[16..])],
        joints: [b[18], b[19], b[20], b[21]],
        weights: [b[22], b[23], b[24], b[25]],
        decal_uv: [from_unorm16(&b[26..]) * 2.0 - 0.5, from_unorm16(&b[28..]) * 2.0 - 0.5],
        decal_fade: b[30] as f32 / 255.0,
        material: u32::from_le_bytes([b[31], b[32], b[33], b[34]]),
        centre: [0, 1, 2].map(|k| lo.to_array()[k] + from_unorm16(&b[36 + k * 2..]) * size.to_array()[k]),
    }
}

// ---- encoding helpers ---------------------------------------------------------------------------

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, x: u32) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    fn f32(&mut self, x: f32) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    fn v3(&mut self, v: V3) {
        v.to_array().iter().for_each(|&c| self.f32(c));
    }
    fn blob(&mut self, b: &[u8]) {
        self.0.extend_from_slice(&(b.len() as u64).to_le_bytes());
        self.0.extend_from_slice(b);
    }
    fn str(&mut self, s: &str) {
        self.blob(s.as_bytes());
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.bytes.len()).ok_or("model asset is truncated")?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn v3(&mut self) -> Result<V3, String> {
        Ok(V3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn blob(&mut self) -> Result<&'a [u8], String> {
        let n = self.u64()? as usize;
        self.take(n)
    }
    fn str(&mut self) -> Result<String, String> {
        String::from_utf8(self.blob()?.to_vec()).map_err(|_| "model asset has a bad string".to_string())
    }
}

/// Records of `stride` bytes as byte planes (all first bytes, then all second bytes, ...):
/// similar bytes end up together, which deflate compresses far better.
fn planes(bytes: &[u8], stride: usize) -> Vec<u8> {
    let n = bytes.len() / stride;
    let mut out = vec![0u8; bytes.len()];
    for (i, record) in bytes.chunks_exact(stride).enumerate() {
        for (k, &b) in record.iter().enumerate() {
            out[k * n + i] = b;
        }
    }
    out
}

fn unplanes(bytes: &[u8], stride: usize) -> Result<Vec<u8>, String> {
    if !bytes.len().is_multiple_of(stride) {
        return Err("model asset section has a bad length".into());
    }
    let n = bytes.len() / stride;
    let mut out = vec![0u8; bytes.len()];
    for i in 0..n {
        for k in 0..stride {
            out[i * stride + k] = bytes[k * n + i];
        }
    }
    Ok(out)
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec(bytes, 9)
}

fn inflate(bytes: &[u8]) -> Result<Vec<u8>, String> {
    miniz_oxide::inflate::decompress_to_vec(bytes).map_err(|e| format!("model asset: bad compressed data ({e:?})"))
}

fn png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::Adaptive);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn png_gray(width: u32, height: u32, gray: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(gray).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn jpeg(width: u32, height: u32, rgb: &[u8], quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    // Full-resolution colour (no chroma subsampling): thin stitches and seams keep their hue.
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
    let (w, h) = (u16::try_from(width), u16::try_from(height));
    let (Ok(w), Ok(h)) = (w, h) else { return Err("texture too large for JPEG".into()) };
    encoder.encode(rgb, w, h, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A PNG or JPEG as RGBA of the expected size.
fn unpng(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let image = crate::gltf::EncodedImage { name: "model asset".into(), bytes: bytes.to_vec() }.decode()?;
    if (image.width, image.height) != (width, height) {
        return Err("model asset image has the wrong size".into());
    }
    Ok(image.rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finer_tier_s_maps_are_had_without_the_rest_of_its_asset() {
        let text = r##"{ "name": "pebble", "resolution": 0.03,
          "bones": [ { "name": "root", "at": [0, 0, 0] } ],
          "materials": { "stone": { "color": "#8a8580", "roughness": 0.8 } },
          "parts": [ { "name": "body", "bone": "root", "material": "stone",
                       "shape": { "sphere": { "c": [0, 0.3, 0], "r": 0.3 } } } ] }"##;
        let files = crate::FileSet {
            text: |p: &str| (p == "pebble.model.json").then(|| text.to_string()),
            bytes: |_: &str| None,
        };
        let mut baked = crate::bake_file("pebble.model.json", &files).expect("baked");
        let n = 16 * 8;
        baked.textures = Some(Textures {
            width: 16,
            height: 8,
            base_color: (0..n * 4).map(|i| (i * 7 % 251) as u8).collect(),
            normal: [128, 128, 255, 255].repeat(n),
            orm: [255, 128, 0, 0].repeat(n),
        });
        let bytes = write(&baked, 0, None).expect("written");
        let (textures, blocks) = decode_maps(&bytes).expect("decoded");
        assert!(blocks.is_none());
        let (whole, maps) = (decode(&bytes).expect("decoded").textures.expect("maps"), textures.expect("maps"));
        assert_eq!(
            (maps.width, maps.height, &maps.orm, &maps.normal),
            (whole.width, whole.height, &whole.orm, &whole.normal)
        );
        assert_eq!(maps.base_color, whole.base_color);
        let mut damaged = bytes.clone();
        *damaged.last_mut().unwrap() ^= 1;
        assert!(decode_maps(&damaged).is_err(), "checked as a whole asset is");
    }
}
