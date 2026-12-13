//! Decals: SVG drawn on the CPU (resvg) into one atlas per model, with mipmaps, ready to upload.
//!
//! SVG is the texture format models already write well: faces, emblems, markings, patterns are a
//! few hundred bytes of paths. Text is not supported (no fonts are loaded): draw glyphs as paths.
//!
//! The atlas is packed as a model's surface atlas is ([`AtlasPlan`]), with a [`GUTTER`] of its own,
//! and its mipmaps are made by the CPU's one mip filter ([`tiers::map_chain`], colour in linear
//! light), which keeps a colour premultiplied in linear light premultiplied.

use integra_math::color::{linear_to_srgb8, srgb_to_linear, srgb8_to_linear};
use resvg::{tiny_skia, usvg};

use crate::gltf::Image;
use crate::recipe::Decal;
use crate::texture::{AtlasPlan, Fill, Gutter};
use crate::tiers::{self, Texels};

/// Round every decal in the atlas: transparent texels, wide enough that the first few mip levels
/// do not bleed one decal into the next; each decal's rect inset half a texel, so bilinear
/// filtering at its edge never reads them.
const GUTTER: Gutter = Gutter { texels: 8, fill: Fill::Clear, inset: true };

/// An RGBA8 texture, premultiplied alpha (in linear light), sRGB-encoded, with its mip chain
/// (level 0 first).
#[derive(Clone, Debug, PartialEq)]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub levels: Vec<Vec<u8>>,
}

impl Atlas {
    /// A 1×1 transparent atlas, for models without decals.
    pub fn empty() -> Atlas {
        Atlas { width: 1, height: 1, levels: vec![vec![0; 4]] }
    }

    /// An atlas of one image painted at run time (a name on a signboard): `rgba` its texels,
    /// sRGB colour not premultiplied, `width × height`; kept premultiplied in linear light, with
    /// its mip chain, as a baked atlas is.
    pub fn painted(width: u32, height: u32, rgba: &[u8]) -> Atlas {
        assert_eq!(rgba.len(), (width * height * 4) as usize, "a {width}×{height} image");
        let base = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| {
                let alpha = a as f32 / 255.0;
                let premultiply = |c: u8| linear_to_srgb8(srgb8_to_linear(c) * alpha);
                [premultiply(r), premultiply(g), premultiply(b), a]
            })
            .collect();
        Atlas { width, height, levels: mip_chain(base, width, height) }
    }
}

/// The atlas and, for each decal, where its image is in it: `[u0, v0, u1, v1]` in 0..1.
pub struct Rasterised {
    pub atlas: Atlas,
    pub rects: Vec<[f32; 4]>,
}

/// Draw every decal's SVG at its pixel size and pack them into one atlas.
pub fn rasterise(decals: &[Decal]) -> Result<Rasterised, String> {
    if decals.is_empty() {
        return Ok(Rasterised { atlas: Atlas::empty(), rects: Vec::new() });
    }
    let mut images = Vec::with_capacity(decals.len());
    for decal in decals {
        images.push(draw(decal).map_err(|e| format!("decal `{}` ({}): {e}", decal.name, decal.source))?);
    }

    let mut plan = AtlasPlan::new(GUTTER);
    let ids: Vec<_> = images.iter().map(|p| plan.request(p.width(), p.height())).collect();
    let layout = plan.pack(u32::MAX);
    let (width, height) = (layout.width, layout.height);
    let mut base = vec![0u8; (width * height * 4) as usize];
    for (pixmap, &id) in images.iter().zip(&ids) {
        let rgba = pixmap.data().as_chunks::<4>().0.iter().flat_map(|&p| linear_premultiplied(p)).collect();
        layout.blit_map(&mut base, id, &Image { width: pixmap.width(), height: pixmap.height(), rgba });
    }
    let rects = ids.iter().map(|&id| layout.rect(id)).collect();
    Ok(Rasterised { atlas: Atlas { width, height, levels: mip_chain(base, width, height) }, rects })
}

/// A rasterised pixel (premultiplied in sRGB, as tiny-skia draws) as the atlas keeps it: colour
/// premultiplied in linear light, then sRGB-encoded, so that the GPU's sRGB decode gives the
/// linear premultiplied colour the shader composites (`src + dst * (1 - a)`). Premultiplying the
/// encoded values instead would decode too dark wherever a decal is partly transparent (its edges,
/// a faint tint), darkening what it sits on rather than tinting it.
fn linear_premultiplied([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    if a == 0 || a == 255 {
        return [r, g, b, a];
    }
    let alpha = a as f32 / 255.0;
    let encode = |c: u8| linear_to_srgb8(srgb_to_linear(c as f32 / 255.0 / alpha) * alpha);
    [encode(r), encode(g), encode(b), a]
}

fn draw(decal: &Decal) -> Result<tiny_skia::Pixmap, String> {
    let tree = usvg::Tree::from_str(&decal.svg, &usvg::Options::default()).map_err(|e| e.to_string())?;
    let aspect = decal.size[0] / decal.size[1];
    let (w, h) = if aspect >= 1.0 {
        (decal.pixels, ((decal.pixels as f32 / aspect).round() as u32).max(1))
    } else {
        (((decal.pixels as f32 * aspect).round() as u32).max(1), decal.pixels)
    };
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("empty image")?;
    let size = tree.size();
    let (sx, sy) = (w as f32 / size.width(), h as f32 / size.height());
    let transform = if decal.flip {
        tiny_skia::Transform::from_row(-sx, 0.0, 0.0, sy, w as f32, 0.0)
    } else {
        tiny_skia::Transform::from_scale(sx, sy)
    };
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}

/// An atlas's mip levels from its level 0, down to 1×1: its colour, premultiplied in linear
/// light, averaged in linear light (the sRGB bytes decoded first), so a partly transparent edge
/// keeps its colour rather than darkening; odd sizes keep their last row and column.
pub(crate) fn mip_chain(base: Vec<u8>, width: u32, height: u32) -> Vec<Vec<u8>> {
    tiers::map_chain(base, width, height, Texels::Color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mips_average_premultiplied_colour_in_linear_light_and_keep_odd_edges() {
        // A white decal's half-covered edge beside a transparent texel: premultiplied in linear
        // light, half white is linear 0.5 (sRGB byte 188) at alpha 128.
        let edge = linear_premultiplied([128, 128, 128, 128]);
        assert_eq!(edge, [188, 188, 188, 128]);
        let base = [edge, [0; 4]].concat();
        let levels = mip_chain(base, 2, 1);
        // Linear 0.25 at alpha 64: the same white, a quarter covered. Averaging the bytes would
        // have given 94, a grey darker than the white it is a quarter of.
        assert_eq!(levels[1], [137, 137, 137, 64]);
        // A 5-wide level keeps its last column: 5×1 to 2×1 to 1×1.
        let row: Vec<u8> = (0..5).flat_map(|i| if i == 4 { [255; 4] } else { [0; 4] }).collect();
        let levels = mip_chain(row, 5, 1);
        assert_eq!(levels.len(), 3);
        assert!(levels[1][7] > 0 && levels[2][3] > 0, "the last column reaches every level: {levels:?}");
    }

    #[test]
    fn decals_pack_apart_with_clear_gutters_and_inset_rects() {
        let decal = |name: &str, pixels: u32| Decal {
            name: name.into(),
            svg: concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">"##,
                r##"<rect width="10" height="10" fill="#ffffff"/></svg>"##
            )
            .into(),
            source: format!("{name}.svg"),
            bone: 0,
            origin: Default::default(),
            facing: Default::default(),
            up: Default::default(),
            right: Default::default(),
            size: [1.0, 1.0],
            depth: 0.1,
            materials: 1,
            pixels,
            flip: false,
        };
        let r = rasterise(&[decal("a", 16), decal("b", 8)]).unwrap();
        let (w, h) = (r.atlas.width, r.atlas.height);
        assert_eq!(r.atlas.levels.len() as u32, 32 - w.max(h).leading_zeros());
        for rect in &r.rects {
            // Half a texel in from the decal's own texels.
            let [x0, y0, x1, y1] = [rect[0] * w as f32, rect[1] * h as f32, rect[2] * w as f32, rect[3] * h as f32];
            for v in [x0, y0, x1, y1] {
                assert!((v.fract() - 0.5).abs() < 1e-3, "{rect:?} in {w}×{h}");
            }
            let at = |x: f32, y: f32| r.atlas.levels[0][((y as u32 * w + x as u32) * 4) as usize..][..4].to_vec();
            assert_eq!(at(x0, y0), [255; 4], "the decal's corner texel");
            if x0 >= 1.0 {
                assert_eq!(at(x0 - 1.0, y0), [0; 4], "its gutter is clear");
            }
        }
    }
}
