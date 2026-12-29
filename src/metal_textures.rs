//! Lossless GPU texture layout.
//!
//! Eight-bit textures take four bytes per texel and read their exact linear values from a
//! table. They are stored in 4 by 4 blocks, so that a bilinear footprint usually stays in
//! one 64-byte cache line. Grey ones, as most maps of roughness are, take a single byte.
//! High-range textures keep their floats.
use crate::texture::{FLOAT, RGBE_8, TABLES, TextureAtlas, from_bytes};
use glam::Vec3;
use rayon::prelude::*;

const BLOCK: usize = 4;
const FLOATS: u32 = 0;
const SHARED: u32 = 1;
/// Set on the first table word of textures of one byte per texel.
const GREY: u32 = 1 << 31;

pub(crate) struct PackedTextures {
    /// Length of the buffer, in 32-bit words: value tables, then each texture.
    pub size: usize,
    /// First word, width, height, and the first table word: `FLOATS` for float texels and
    /// `SHARED` for shared exponents, which need no table. `GREY` marks single bytes.
    pub descriptors: Vec<[u32; 4]>,
}

fn blocks(texels: &[[u8; 4]], width: usize, words: &mut [u32]) {
    let columns = width.div_ceil(BLOCK);
    words
        .par_chunks_exact_mut(columns * BLOCK * BLOCK)
        .zip(texels.par_chunks(width * BLOCK))
        .for_each(|(words, rows)| {
            for (y, row) in rows.chunks_exact(width).enumerate() {
                for (x, texel) in row.iter().enumerate() {
                    words[(x / BLOCK * BLOCK + y) * BLOCK + x % BLOCK] = u32::from_le_bytes(*texel);
                }
            }
        });
}

/// The same for a texture whose texels are all grey: a word holds four neighbours of a row.
fn grey_blocks(texels: &[[u8; 4]], width: usize, words: &mut [u32]) {
    let columns = width.div_ceil(BLOCK);
    words
        .par_chunks_exact_mut(columns * BLOCK)
        .zip(texels.par_chunks(width * BLOCK))
        .for_each(|(words, rows)| {
            for (y, row) in rows.chunks_exact(width).enumerate() {
                for (block, texels) in row.chunks(BLOCK).enumerate() {
                    let mut bytes = [0; BLOCK];
                    for (byte, texel) in bytes.iter_mut().zip(texels) {
                        *byte = texel[0];
                    }
                    words[block * BLOCK + y] = u32::from_le_bytes(bytes);
                }
            }
        });
}

fn is_grey(texels: &[[u8; 4]]) -> bool {
    texels
        .par_chunks(1 << 16)
        .all(|texels| texels.iter().all(|[r, g, b, _]| r == g && g == b))
}

pub(crate) fn plan(atlas: &TextureAtlas) -> anyhow::Result<PackedTextures> {
    // Texels already taken over by a renderer stay where it put them.
    if let Some(shared) = atlas.shared() {
        return Ok(shared.layout());
    }
    // Four unused words come first, so a table never starts at `FLOATS` or `SHARED`.
    let mut size = 4 + 2 * 256;
    let descriptors: Vec<[u32; 4]> = atlas
        .descriptors
        .iter()
        .map(|&[place, width, height, encoding]| {
            let first = size;
            let (w, h) = (width as usize, height as usize);
            let table = if encoding == FLOAT {
                size += w * h * 4;
                FLOATS
            } else {
                let blocks = w.div_ceil(BLOCK) * h.div_ceil(BLOCK);
                let grey = encoding != RGBE_8 && is_grey(&atlas.images[place as usize]);
                size += blocks * BLOCK * if grey { 1 } else { BLOCK };
                match encoding {
                    RGBE_8 => SHARED,
                    _ => (4 + 256 * (encoding - 1)) | if grey { GREY } else { 0 },
                }
            };
            [first as u32, width, height, table]
        })
        .collect();
    anyhow::ensure!(
        size <= u32::MAX as usize,
        "Packed textures exceed their address range"
    );
    Ok(PackedTextures { size, descriptors })
}

/// Write the texels where `plan` located them, for instance straight into a GPU buffer.
pub(crate) fn write(atlas: &TextureAtlas, packed: &PackedTextures, words: &mut [u32]) {
    write_tables(packed, words);
    for index in 0..atlas.descriptors.len() {
        write_one(atlas, packed, index, words);
    }
}

/// The same, giving back the memory of each texture once it is written.
pub(crate) fn drain(atlas: &mut TextureAtlas, packed: &PackedTextures, words: &mut [u32]) {
    write_tables(packed, words);
    for index in 0..atlas.descriptors.len() {
        write_one(atlas, packed, index, words);
        let [place, _, _, encoding] = atlas.descriptors[index];
        if encoding != FLOAT {
            // Every file is decoded in a block of its own.
            atlas.images[place as usize] = Vec::new();
        }
    }
}

fn write_tables(packed: &PackedTextures, words: &mut [u32]) {
    assert_eq!(words.len(), packed.size);
    for (words, value) in words[4..].iter_mut().zip(TABLES.iter().flatten()) {
        *words = value.to_bits();
    }
}

fn write_one(atlas: &TextureAtlas, packed: &PackedTextures, index: usize, words: &mut [u32]) {
    let [place, width, height, encoding] = atlas.descriptors[index];
    let (place, width, height) = (place as usize, width as usize, height as usize);
    let count = width * height;
    let out = &mut words[packed.descriptors[index][0] as usize..];
    if encoding == FLOAT {
        let texels = &atlas.pixels[place..place + count];
        out[..count * 4].copy_from_slice(bytemuck::cast_slice(texels));
    } else {
        let size = width.div_ceil(BLOCK) * height.div_ceil(BLOCK) * BLOCK;
        let texels = &atlas.images[place][..count];
        if packed.descriptors[index][3] & GREY != 0 {
            grey_blocks(texels, width, &mut out[..size]);
        } else {
            blocks(texels, width, &mut out[..size * BLOCK]);
        }
    }
}

/// Linear color of one texel, as the kernels read it.
pub(crate) fn read(words: &[u32], descriptor: [u32; 4], x: u32, y: u32) -> Vec3 {
    let [first, width, _, table] = descriptor.map(|v| v as usize);
    let (x, y) = (x as usize, y as usize);
    if table == FLOATS as usize {
        let at = first + (y * width + x) * 4;
        return Vec3::from_array([0, 1, 2].map(|c| f32::from_bits(words[at + c])));
    }
    let block = y / BLOCK * width.div_ceil(BLOCK) + x / BLOCK;
    if table == SHARED as usize {
        let texel = words[first + (block * BLOCK + y % BLOCK) * BLOCK + x % BLOCK];
        return from_bytes(texel.to_le_bytes(), RGBE_8);
    }
    let encoding = (descriptor[3] & !GREY) / 256 + 1;
    if descriptor[3] & GREY != 0 {
        let grey = words[first + block * BLOCK + y % BLOCK].to_le_bytes()[x % BLOCK];
        return from_bytes([grey; 4], encoding);
    }
    let texel = words[first + (block * BLOCK + y % BLOCK) * BLOCK + x % BLOCK];
    from_bytes(texel.to_le_bytes(), encoding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::{LINEAR_8, SRGB_8, Shared};

    #[test]
    fn packed_textures_preserve_every_float_bit() {
        let mut atlas = TextureAtlas::default();
        for (width, height, encoding, grey) in [
            (7u32, 5u32, SRGB_8, false),
            (4, 9, FLOAT, false),
            (33, 18, LINEAR_8, false),
            (9, 6, RGBE_8, false),
            (13, 7, LINEAR_8, true),
            (6, 11, SRGB_8, true),
        ] {
            let offset = if encoding == FLOAT {
                atlas.pixels.len()
            } else {
                atlas.images.push(Vec::new());
                atlas.images.len() - 1
            };
            atlas
                .descriptors
                .push([offset as u32, width, height, encoding]);
            for i in 0..width * height {
                if encoding == FLOAT {
                    atlas
                        .pixels
                        .push([i as f32 * 1.37, 3e4 + i as f32, 0.1, 0.0]);
                } else if grey {
                    let value = (i * 37) as u8;
                    atlas.images[offset].push([value, value, value, i as u8]);
                } else {
                    atlas.images[offset].push([(i * 37) as u8, (i * 11) as u8, i as u8, 120]);
                }
            }
        }
        let packed = plan(&atlas).unwrap();
        let grey = packed.descriptors.iter().map(|d| d[3] & GREY != 0);
        assert!(grey.eq([false, false, false, false, true, true]));
        let mut words = vec![0; packed.size];
        write(&atlas, &packed, &mut words);
        let mut drained = vec![0; packed.size];
        let kept: Vec<Vec<Vec3>> = (0..6).map(|i| atlas.texels(i).collect()).collect();
        for (index, descriptor) in atlas.descriptors.iter().enumerate() {
            let width = descriptor[1] as usize;
            for (i, texel) in atlas.texels(index).enumerate() {
                let (x, y) = ((i % width) as u32, (i / width) as u32);
                let stored = read(&words, packed.descriptors[index], x, y);
                let bits = |color: Vec3| color.to_array().map(f32::to_bits);
                assert_eq!(bits(stored), bits(texel));
            }
        }
        // Taken over by a renderer, the atlas still shows the same colors.
        let corner = glam::Vec2::new(0.013, 0.02);
        let color = atlas.sample(2, corner);
        drain(&mut atlas, &packed, &mut drained);
        assert_eq!(words, drained);
        let packed_descriptors = packed.descriptors.clone();
        // SAFETY: The vector is not touched again, and moving it does not move its words.
        let shared = unsafe {
            let words = std::slice::from_raw_parts(drained.as_ptr(), drained.len());
            Shared::new(words, packed.descriptors, read, Box::new(drained))
        };
        let layout = packed_descriptors.clone();
        atlas.share(shared);
        // Renderers made later must find the texels where they are.
        let again = plan(&atlas).unwrap();
        assert_eq!((again.size, again.descriptors), (packed.size, layout));
        for (index, texels) in kept.iter().enumerate() {
            assert!(atlas.texels(index).eq(texels.iter().copied()));
        }
        assert_eq!(atlas.sample(2, corner), color);
    }
}
