//! A model's surface maps as the renderer takes them: whether they are whole, and what their mip
//! chains take on the GPU. Their levels are made on the GPU (`mipmaps.rs`, `mipmaps.wgsl`), or,
//! for block-compressed maps, by integra-model's one CPU filter (`tiers::resize_map`).

use integra_model::bake::Textures;

/// Whether all three RGBA8 maps fit their declared dimensions.
pub(crate) fn valid(t: &Textures) -> bool {
    let Some(n) = (t.width as usize).checked_mul(t.height as usize).and_then(|n| n.checked_mul(4)) else {
        return false;
    };
    t.width > 0 && t.height > 0 && [&t.base_color, &t.normal, &t.orm].iter().all(|m| m.len() == n)
}

/// One RGBA8 map's full GPU allocation, including odd-sized levels and the 1×1 tail.
pub(crate) fn mip_bytes(mut w: u32, mut h: u32) -> u64 {
    if w == 0 || h == 0 {
        return 0;
    }
    let mut bytes = 0;
    loop {
        bytes += u64::from(w) * u64::from(h) * 4;
        if w == 1 && h == 1 {
            return bytes;
        }
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
}
