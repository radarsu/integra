//! Where an upload's texels are in its source, and uploads into block-compressed textures (BC,
//! ETC2, ASTC).
//!
//! WebGL2 takes compressed texels only as whole, tightly packed images
//! (`compressedTexSubImage*`): the unpack row length and image height do not apply to them. wgpu's
//! copies describe the source with a row pitch and image height of their own (a buffer copy's
//! rows are padded to 256 bytes), so [`BlockLayout`] says where each row of blocks is, and an
//! upload goes as one call when the source is tight, else one call per image or per row of
//! blocks (from a buffer), or one call after packing the rows tight (from memory). An uncompressed
//! format's texels are its blocks: they are packed only where their rows are not a whole number of
//! texels apart, which GL has no way to be told.

use crate::command::TextureRegion;
use glow::HasContext;
use std::borrow::Cow;
use std::ops::Range;

/// Where the blocks (an uncompressed format's texels) of a copy into a texture are in its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlockLayout {
    /// Bytes per block.
    pub(crate) block_bytes: u32,
    /// Block size in texels.
    pub(crate) block: (u32, u32),
    /// Blocks per row and rows of blocks per image.
    pub(crate) blocks: (u32, u32),
    /// The copy's size in texels (clipped to the mip level) and images.
    pub(crate) size: wgpu::Extent3d,
    /// Where the first block is.
    pub(crate) offset: u64,
    /// Bytes from one row of blocks to the next.
    pub(crate) bytes_per_row: u64,
    /// Rows of blocks from one image to the next.
    pub(crate) rows_per_image: u64,
}

impl BlockLayout {
    /// The layout of a copy of `size` texels (clipped to the mip level, so a last block may
    /// overhang it) of a compressed `format` from a source laid out as `layout` says (its
    /// `rows_per_image` counts rows of blocks, as wgpu's does). An uncompressed format's blocks are
    /// its texels. `None` for one whose aspects are copied apart.
    pub(crate) fn new(
        format: wgpu::TextureFormat,
        size: wgpu::Extent3d,
        layout: wgpu::TexelCopyBufferLayout,
    ) -> Option<BlockLayout> {
        let block = format.block_dimensions();
        let block_bytes = format.block_copy_size(None)?;
        let blocks = (size.width.div_ceil(block.0), size.height.div_ceil(block.1));
        let row_bytes = u64::from(blocks.0 * block_bytes);
        Some(BlockLayout {
            block_bytes,
            block,
            blocks,
            size,
            offset: layout.offset,
            bytes_per_row: layout.bytes_per_row.map_or(row_bytes, u64::from),
            rows_per_image: layout.rows_per_image.map_or(u64::from(blocks.1), u64::from),
        })
    }

    /// Whether rows start a whole number of blocks apart, the only way an uncompressed upload can
    /// tell GL of them (`execute::unpack_layout`).
    pub(crate) fn whole_rows(&self) -> bool {
        self.bytes_per_row.is_multiple_of(u64::from(self.block_bytes))
    }

    /// Bytes of one row of blocks, packed.
    pub(crate) fn row_bytes(&self) -> u64 {
        u64::from(self.blocks.0 * self.block_bytes)
    }

    /// Bytes of one image, packed: what GL takes per image.
    pub(crate) fn image_bytes(&self) -> u64 {
        self.row_bytes() * u64::from(self.blocks.1)
    }

    /// Whether every row and image follows the last with no gap: the source is what GL takes.
    pub(crate) fn tight(&self) -> bool {
        self.bytes_per_row == self.row_bytes()
            && (self.size.depth_or_array_layers <= 1 || self.rows_per_image == u64::from(self.blocks.1))
    }

    /// The bytes the source must hold past `offset`.
    pub(crate) fn source_len(&self) -> u64 {
        if self.blocks.0 == 0 || self.blocks.1 == 0 || self.size.depth_or_array_layers == 0 {
            return 0;
        }
        let images = u64::from(self.size.depth_or_array_layers);
        self.bytes_per_row * self.rows_per_image * (images - 1)
            + self.bytes_per_row * (u64::from(self.blocks.1) - 1)
            + self.row_bytes()
    }

    /// Where row `row` of image `image` starts in the source.
    fn row_start(&self, image: u32, row: u32) -> u64 {
        self.offset + self.bytes_per_row * (self.rows_per_image * u64::from(image) + u64::from(row))
    }

    /// The calls an upload from a buffer takes, each with its first image, image count, first
    /// texel row, texel height, and byte range in the buffer: one for a tight source, else one
    /// per image where only images are apart, else one per row of blocks.
    pub(crate) fn buffer_uploads(&self) -> Vec<BlockUpload> {
        let images = self.size.depth_or_array_layers;
        if self.tight() {
            let start = self.offset;
            return vec![BlockUpload {
                image: 0,
                images,
                y: 0,
                height: self.size.height,
                bytes: start..start + self.image_bytes() * u64::from(images),
            }];
        }
        let mut uploads = Vec::new();
        for image in 0..images {
            if self.bytes_per_row == self.row_bytes() {
                let start = self.row_start(image, 0);
                uploads.push(BlockUpload {
                    image,
                    images: 1,
                    y: 0,
                    height: self.size.height,
                    bytes: start..start + self.image_bytes(),
                });
                continue;
            }
            for row in 0..self.blocks.1 {
                let y = row * self.block.1;
                let start = self.row_start(image, row);
                uploads.push(BlockUpload {
                    image,
                    images: 1,
                    y,
                    height: self.block.1.min(self.size.height - y),
                    bytes: start..start + self.row_bytes(),
                });
            }
        }
        uploads
    }

    /// Every image of the copy, packed tight, from `data` (the whole source, `offset` included):
    /// borrowed if it already is.
    pub(crate) fn pack<'a>(&self, data: &'a [u8]) -> Cow<'a, [u8]> {
        if self.tight() {
            let start = self.offset as usize;
            return Cow::Borrowed(
                &data[start..start + (self.image_bytes() * u64::from(self.size.depth_or_array_layers)) as usize],
            );
        }
        let row = self.row_bytes() as usize;
        let mut packed = Vec::with_capacity((self.image_bytes() * u64::from(self.size.depth_or_array_layers)) as usize);
        for image in 0..self.size.depth_or_array_layers {
            for block_row in 0..self.blocks.1 {
                let start = self.row_start(image, block_row) as usize;
                packed.extend_from_slice(&data[start..start + row]);
            }
        }
        Cow::Owned(packed)
    }
}

/// One `compressedTexSubImage*` call of an upload from a buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlockUpload {
    pub(crate) image: u32,
    pub(crate) images: u32,
    pub(crate) y: u32,
    pub(crate) height: u32,
    pub(crate) bytes: Range<u64>,
}

/// Upload compressed blocks of `images` images (layers or slices), `width × height` texels, at
/// `region` offset by `image` images and `y` texel rows, from `data` (packed tight), into the
/// texture bound on the active unit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compressed_sub_image(
    gl: &glow::Context,
    region: &TextureRegion,
    internal: u32,
    image: u32,
    images: u32,
    y: u32,
    (width, height): (u32, u32),
    data: glow::CompressedPixelUnpackData<'_>,
) {
    let (x, y, z) = (region.origin.x as i32, (region.origin.y + y) as i32, region.origin.z + image);
    // SAFETY: the texture is bound on the active unit, and `data` holds exactly the blocks of the
    // region.
    unsafe {
        if crate::conv::is_layered_target(region.target) {
            gl.compressed_tex_sub_image_3d(
                region.target,
                region.level as i32,
                x,
                y,
                z as i32,
                width as i32,
                height as i32,
                images as i32,
                internal,
                data,
            );
        } else {
            gl.compressed_tex_sub_image_2d(
                region.target,
                region.level as i32,
                x,
                y,
                width as i32,
                height as i32,
                internal,
                data,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(offset: u64, bytes_per_row: Option<u32>, rows_per_image: Option<u32>) -> wgpu::TexelCopyBufferLayout {
        wgpu::TexelCopyBufferLayout { offset, bytes_per_row, rows_per_image }
    }

    fn extent(width: u32, height: u32, depth: u32) -> wgpu::Extent3d {
        wgpu::Extent3d { width, height, depth_or_array_layers: depth }
    }

    const BC7: wgpu::TextureFormat = wgpu::TextureFormat::Bc7RgbaUnorm;
    const ASTC_4X4: wgpu::TextureFormat =
        wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel: wgpu::AstcChannel::UnormSrgb };
    const ASTC_6X5: wgpu::TextureFormat =
        wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B6x5, channel: wgpu::AstcChannel::Unorm };

    #[test]
    fn an_uncompressed_format_s_blocks_are_its_texels() {
        let of = |format, bytes_per_row| BlockLayout::new(format, extent(3, 2, 2), layout(1, bytes_per_row, Some(4)));
        let layout = of(wgpu::TextureFormat::Rgba8Unorm, Some(14)).unwrap();
        assert_eq!((layout.row_bytes(), layout.whole_rows()), (12, false));
        assert_eq!(layout.source_len(), 14 * 4 + 14 + 12, "two images of two rows, four rows apart");
        let data: Vec<u8> = (0..1 + layout.source_len() as u8).collect();
        let packed = layout.pack(&data);
        assert_eq!(packed.chunks(12).map(|row| row[0]).collect::<Vec<_>>(), [1, 15, 57, 71]);
        assert!(of(wgpu::TextureFormat::Rgba8Unorm, Some(16)).unwrap().whole_rows());
        assert_eq!(of(wgpu::TextureFormat::Depth24PlusStencil8, None), None, "two aspects, copied apart");
    }

    #[test]
    fn a_mip_chain_of_bc7_takes_whole_blocks_per_level() {
        // 64×64 down to 1×1: a level smaller than a block still takes one whole block.
        let sizes: Vec<u64> = (0..7)
            .map(|level| {
                let side = 64u32 >> level;
                BlockLayout::new(BC7, extent(side, side, 1), layout(0, None, None)).unwrap().image_bytes()
            })
            .collect();
        assert_eq!(sizes, [16 * 16 * 16, 8 * 8 * 16, 4 * 4 * 16, 2 * 2 * 16, 16, 16, 16]);
    }

    #[test]
    fn astc_blocks_round_up_on_both_axes() {
        let layout = BlockLayout::new(ASTC_6X5, extent(13, 11, 1), layout(0, None, None)).unwrap();
        assert_eq!(layout.blocks, (3, 3));
        assert_eq!((layout.row_bytes(), layout.image_bytes()), (48, 144));
        let layout = BlockLayout::new(ASTC_4X4, extent(8, 8, 1), self::layout(0, None, None)).unwrap();
        assert_eq!((layout.blocks, layout.image_bytes()), ((2, 2), 64));
    }

    #[test]
    fn a_tight_source_is_one_upload() {
        let layout = BlockLayout::new(BC7, extent(64, 64, 2), layout(512, Some(256), Some(16))).unwrap();
        assert!(layout.tight());
        assert_eq!(layout.source_len(), 2 * 16 * 256);
        assert_eq!(
            layout.buffer_uploads(),
            [BlockUpload { image: 0, images: 2, y: 0, height: 64, bytes: 512..512 + 2 * 16 * 256 }]
        );
        let data = vec![7u8; 512 + 2 * 16 * 256];
        assert!(matches!(layout.pack(&data), Cow::Borrowed(bytes) if bytes.len() == 2 * 16 * 256));
    }

    #[test]
    fn padded_rows_upload_row_by_row_from_a_buffer() {
        // A 32×12 BC7 level: 8 blocks (128 bytes) per row, padded to buffer copies' 256.
        let layout = BlockLayout::new(BC7, extent(32, 12, 1), layout(0, Some(256), None)).unwrap();
        assert!(!layout.tight());
        assert_eq!(layout.source_len(), 2 * 256 + 128);
        let uploads = layout.buffer_uploads();
        assert_eq!(
            uploads,
            [
                BlockUpload { image: 0, images: 1, y: 0, height: 4, bytes: 0..128 },
                BlockUpload { image: 0, images: 1, y: 4, height: 4, bytes: 256..384 },
                BlockUpload { image: 0, images: 1, y: 8, height: 4, bytes: 512..640 },
            ]
        );
    }

    #[test]
    fn a_last_row_of_blocks_overhanging_the_level_uploads_its_texel_height() {
        // A 6×6 level (the copy clipped to it) of 4×4 blocks: the second row is 2 texels high.
        let layout = BlockLayout::new(ASTC_4X4, extent(6, 6, 1), layout(0, Some(256), None)).unwrap();
        let heights: Vec<(u32, u32)> = layout.buffer_uploads().iter().map(|u| (u.y, u.height)).collect();
        assert_eq!(heights, [(0, 4), (4, 2)]);
    }

    #[test]
    fn images_apart_upload_one_by_one() {
        // Two layers of 16×16 BC7 with rows tight but each image padded by two rows of blocks.
        let layout = BlockLayout::new(BC7, extent(16, 16, 2), layout(64, Some(64), Some(6))).unwrap();
        assert!(!layout.tight());
        assert_eq!(layout.source_len(), 64 * 6 + 64 * 4);
        assert_eq!(
            layout.buffer_uploads(),
            [
                BlockUpload { image: 0, images: 1, y: 0, height: 16, bytes: 64..64 + 256 },
                BlockUpload { image: 1, images: 1, y: 0, height: 16, bytes: 64 + 384..64 + 384 + 256 },
            ]
        );
    }

    #[test]
    fn packing_drops_row_and_image_padding() {
        // 8×8 BC7 (2×2 blocks, 32 bytes a row) with rows padded to 40 bytes, two images 3 rows apart.
        let layout = BlockLayout::new(BC7, extent(8, 8, 2), layout(4, Some(40), Some(3))).unwrap();
        let mut data = vec![0u8; 4 + layout.source_len() as usize];
        for image in 0..2u32 {
            for row in 0..2u32 {
                let start = layout.row_start(image, row) as usize;
                data[start..start + 32].fill((image * 2 + row + 1) as u8);
            }
        }
        let packed = layout.pack(&data);
        assert_eq!(packed.len(), 2 * 64);
        let rows: Vec<u8> = packed.chunks(32).map(|row| row[0]).collect();
        assert_eq!(rows, [1, 2, 3, 4]);
        assert!(packed.chunks(32).all(|row| row.iter().all(|&b| b == row[0])));
    }
}
