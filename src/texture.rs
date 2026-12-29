//! CPU texture atlas shared conceptually with Metal's flat texel buffer.
use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use std::any::Any;
use std::path::Path;
use std::sync::{
    LazyLock, Mutex, PoisonError,
    atomic::{AtomicU32, Ordering::Relaxed},
    mpsc,
};

/// Texel encodings, stored in the last descriptor field.
pub const FLOAT: u32 = 0;
pub const LINEAR_8: u32 = 1;
pub const SRGB_8: u32 = 2;
/// Three mantissas and a shared exponent, exactly as stored in Radiance files.
pub const RGBE_8: u32 = 3;
const PENDING: u32 = u32::MAX;

/// Linear value of every byte, for `LINEAR_8` then `SRGB_8`.
pub static TABLES: LazyLock<[[f32; 256]; 2]> = LazyLock::new(|| {
    let bytes: [f32; 256] = std::array::from_fn(|i| i as f32 / 255.0);
    [bytes, bytes.map(srgb_to_linear)]
});

fn srgb_to_linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear value of one channel of a color given as on a screen, from 0 to 1.
pub fn linear(x: f32) -> f32 {
    srgb_to_linear(x)
}

fn linear_to_srgb(x: f32) -> f32 {
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Another color for one finish of a model. The rest of its image, such as wood or handles,
/// stays as it is, and so do the shades of that finish. Colors are given as on a screen.
#[derive(Clone, Copy, Debug)]
pub struct Dye {
    pub from: Vec3,
    pub to: Vec3,
    /// Distance from `from` at which a color belongs to something else.
    pub reach: f32,
}

impl Dye {
    fn screen(&self, color: Vec3) -> Vec3 {
        let far = color.distance(self.from) / self.reach;
        let t = ((far - 0.6) / 0.4).clamp(0.0, 1.0);
        let share = 1.0 - t * t * (3.0 - 2.0 * t);
        if share == 0.0 {
            return color;
        }
        let shade = color.map(linear) / self.from.map(linear).max(Vec3::splat(1e-3));
        let new = (self.to.map(linear) * shade).clamp(Vec3::ZERO, Vec3::ONE);
        color.lerp(new.map(linear_to_srgb), share)
    }

    fn bytes(&self, [r, g, b, a]: [u8; 4]) -> [u8; 4] {
        let color = Vec3::new(r.into(), g.into(), b.into()) / 255.0;
        let [r, g, b] = (self.screen(color) * 255.0)
            .to_array()
            .map(|x| x.round() as u8);
        [r, g, b, a]
    }

    /// The same for a linear color.
    pub fn linear(&self, color: Vec3) -> Vec3 {
        self.screen(color.map(linear_to_srgb)).map(linear)
    }
}

#[derive(Default)]
pub struct TextureAtlas {
    /// Texels of high-range images and of textures edited after loading.
    pub pixels: Vec<[f32; 4]>,
    /// Place, width, height and encoding. The place is an offset in `pixels` for floats, and
    /// an index in `images` for eight-bit texels.
    pub descriptors: Vec<[u32; 4]>,
    /// Texels of ordinary images, a quarter of the size of their linear floats. Each keeps the
    /// memory it was decoded in: a home holds gigabytes, too much to gather in one block.
    pub images: Vec<Vec<[u8; 4]>>,
    pending: Vec<Pending>,
    /// Where the texels are once a renderer has taken them over.
    shared: Option<Shared>,
    /// Check the files and read their sizes only, when nothing will be rendered.
    pub sizes_only: bool,
    /// Applied to the color images loaded from now on.
    pub dye: Option<Dye>,
}

/// Texels kept by a renderer in its own layout. Graphics and processor cores share their memory
/// on the machines that use this, and one copy of the textures of a home weighs gigabytes.
pub(crate) struct Shared {
    words: *const u32,
    len: usize,
    descriptors: Vec<[u32; 4]>,
    read: fn(&[u32], [u32; 4], u32, u32) -> Vec3,
    /// What the words belong to.
    pub(crate) owner: Box<dyn Any + Send + Sync>,
}

// SAFETY: The words are only read, for as long as their owner lives.
unsafe impl Send for Shared {}
// SAFETY: As above.
unsafe impl Sync for Shared {}

impl Shared {
    /// # Safety
    /// `owner` keeps the words where they are and unchanged for as long as it lives.
    pub(crate) unsafe fn new(
        words: &[u32],
        descriptors: Vec<[u32; 4]>,
        read: fn(&[u32], [u32; 4], u32, u32) -> Vec3,
        owner: Box<dyn Any + Send + Sync>,
    ) -> Self {
        Self {
            words: words.as_ptr(),
            len: words.len(),
            descriptors,
            read,
            owner,
        }
    }
    /// How the renderer placed the texels.
    #[cfg(target_os = "macos")]
    pub(crate) fn layout(&self) -> crate::metal_backend::PackedTextures {
        crate::metal_backend::PackedTextures {
            size: self.len,
            descriptors: self.descriptors.clone(),
        }
    }
    #[inline]
    fn texel(&self, index: usize, x: u32, y: u32) -> Vec3 {
        // SAFETY: Promised to `new`.
        let words = unsafe { std::slice::from_raw_parts(self.words, self.len) };
        (self.read)(words, self.descriptors[index], x, y)
    }
}

type Decoded = Result<(u32, u32, Texels)>;

/// A file being decoded on another thread.
struct Pending {
    index: usize,
    srgb: bool,
    /// Never contended: the lock only lets threads share a scene.
    texels: Mutex<mpsc::Receiver<Decoded>>,
}

impl Pending {
    fn wait(self) -> Decoded {
        let texels = self
            .texels
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        // A worker thread must keep working: what it waits for may be in its own queue.
        while rayon::current_thread_index().is_some() {
            match texels.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    if rayon::yield_now() == Some(rayon::Yield::Idle) {
                        std::thread::yield_now();
                    }
                }
                result => return result.context("Texture decoding stopped")?,
            }
        }
        texels.recv().context("Texture decoding stopped")?
    }
}

/// Linear color of a shared-exponent texel.
fn from_rgbe([r, g, b, e]: [u8; 4]) -> Vec3 {
    if e < 10 {
        return Vec3::ZERO;
    }
    let scale = f32::from_bits((u32::from(e) - 9) << 23);
    Vec3::new(f32::from(r), f32::from(g), f32::from(b)) * scale
}

/// Linear color of a texel of four bytes.
#[inline]
pub(crate) fn from_bytes(texel: [u8; 4], encoding: u32) -> Vec3 {
    if encoding == RGBE_8 {
        return from_rgbe(texel);
    }
    let table = &TABLES[encoding as usize - 1];
    let [r, g, b, _] = texel.map(usize::from);
    Vec3::new(table[r], table[g], table[b])
}

/// Exact for the colors of a shared-exponent file, down to about 1e-36.
fn to_rgbe(color: [f32; 3]) -> [u8; 4] {
    let largest = color[0].max(color[1]).max(color[2]);
    if largest.is_nan() || largest <= 0.0 {
        return [0; 4];
    }
    // The largest mantissa lies between 128 and 255.
    let exponent = ((largest.to_bits() >> 23) as i32 - 127 + 129).clamp(10, 255) as u32;
    let scale = f32::from_bits((exponent - 9) << 23);
    let [r, g, b] = color.map(|c| (c / scale).round().clamp(0.0, 255.0) as u8);
    [r, g, b, exponent as u8]
}

enum Texels {
    Bytes(Vec<[u8; 4]>),
    Shared(Vec<[u8; 4]>),
    Floats(Vec<[f32; 4]>),
}

impl Texels {
    fn dyed(mut self, dye: Option<Dye>) -> Self {
        if let (Some(dye), Self::Bytes(texels)) = (dye, &mut self) {
            use rayon::prelude::*;
            texels.par_chunks_mut(1 << 14).for_each(|texels| {
                // Such images are mostly flat areas of one color.
                let mut last = ([0; 4], dye.bytes([0; 4]));
                for texel in texels {
                    if *texel != last.0 {
                        last = (*texel, dye.bytes(*texel));
                    }
                    *texel = last.1;
                }
            });
        }
        self
    }
}

/// Longest side of the images decoded from now on, in texels.
static LARGEST: AtomicU32 = AtomicU32::new(u32::MAX);

/// Reduce larger images while they are loaded. A home can hold ten gigabytes of texels, more than
/// a small picture shows or than some machines have.
pub fn limit_images(side: u32) {
    LARGEST.store(side.max(1), Relaxed);
}

fn decode(path: &Path, srgb: bool, dye: Option<Dye>) -> Decoded {
    let mut image =
        image::open(path).with_context(|| format!("Loading texture {}", path.display()))?;
    let most = LARGEST.load(Relaxed);
    let bytes = image.color().bits_per_pixel() == u16::from(image.color().channel_count()) * 8;
    if bytes && image.width().max(image.height()) > most {
        image = image.thumbnail(most, most);
    }
    let (width, height) = (image.width(), image.height());
    use image::DynamicImage::{ImageLuma8, ImageLumaA8, ImageRgb8, ImageRgba8};
    let texels = match image {
        ImageLuma8(_) | ImageLumaA8(_) | ImageRgb8(_) | ImageRgba8(_) => Texels::Bytes(
            image
                .into_rgb8()
                .pixels()
                .map(|p| [p[0], p[1], p[2], 0])
                .collect(),
        )
        .dyed(dye),
        image::DynamicImage::ImageRgb32F(image)
            if !srgb && path.extension().is_some_and(|e| e == "hdr") =>
        {
            Texels::Shared(image.pixels().map(|p| to_rgbe(p.0)).collect())
        }
        _ => {
            let convert = |x| if srgb { srgb_to_linear(x) } else { x };
            Texels::Floats(
                image
                    .into_rgb32f()
                    .pixels()
                    .map(|p| [convert(p[0]), convert(p[1]), convert(p[2]), 0.0])
                    .collect(),
            )
        }
    };
    Ok((width, height, texels))
}

impl TextureAtlas {
    /// An atlas holding one texture of linear float texels.
    pub fn from_linear(width: u32, height: u32, pixels: Vec<[f32; 4]>) -> Self {
        assert_eq!(pixels.len(), width as usize * height as usize);
        Self {
            pixels,
            descriptors: vec![[0, width, height, FLOAT]],
            ..Self::default()
        }
    }
    pub fn load(&mut self, path: &Path) -> Result<usize> {
        self.queue(path, true)
    }
    /// Normal, roughness and metallic maps contain linear data, not sRGB colors.
    pub fn load_data(&mut self, path: &Path) -> Result<usize> {
        self.queue(path, false)
    }
    /// Check the file now, and decode it while the scene is being built.
    fn queue(&mut self, path: &Path, srgb: bool) -> Result<usize> {
        let (width, height) = image::image_dimensions(path)
            .with_context(|| format!("Loading texture {}", path.display()))?;
        ensure!(
            width > 0 && height > 0 && width <= 8192 && height <= 8192,
            "Texture dimensions must be between 1 and 8192"
        );
        let index = self.descriptors.len();
        self.descriptors.push([0, width, height, PENDING]);
        if self.sizes_only {
            return Ok(index);
        }
        let (sender, texels) = mpsc::channel();
        let path = path.to_owned();
        // Nobody listens any more if the scene was given up.
        let dye = self.dye.filter(|_| srgb);
        rayon::spawn(move || drop(sender.send(decode(&path, srgb, dye))));
        self.pending.push(Pending {
            index,
            srgb,
            texels: Mutex::new(texels),
        });
        Ok(index)
    }
    /// Collect every queued file. `Scene::finish` does this; call it earlier only to read
    /// texels while a scene is still being built.
    pub fn decode_pending(&mut self) -> Result<()> {
        for pending in std::mem::take(&mut self.pending) {
            let (index, srgb) = (pending.index, pending.srgb);
            let (width, height, texels) = pending.wait()?;
            let (place, encoding) = match texels {
                Texels::Bytes(texels) => {
                    self.images.push(texels);
                    let encoding = if srgb { SRGB_8 } else { LINEAR_8 };
                    (self.images.len() - 1, encoding)
                }
                Texels::Shared(texels) => {
                    self.images.push(texels);
                    (self.images.len() - 1, RGBE_8)
                }
                Texels::Floats(texels) => {
                    let offset = self.pixels.len();
                    self.pixels.extend(texels);
                    (offset, FLOAT)
                }
            };
            ensure!(
                self.pixels.len() as u64 <= u64::from(u32::MAX),
                "Texture atlas exceeds its index capacity"
            );
            self.descriptors[index] = [place as u32, width, height, encoding];
        }
        Ok(())
    }
    #[inline]
    fn texel(&self, index: usize, x: u32, y: u32) -> Vec3 {
        if let Some(shared) = &self.shared {
            return shared.texel(index, x, y);
        }
        let [place, width, _, encoding] = self.descriptors[index];
        let (place, at) = (place as usize, (y * width + x) as usize);
        if encoding == FLOAT {
            let p = self.pixels[place + at];
            Vec3::new(p[0], p[1], p[2])
        } else {
            from_bytes(self.images[place][at], encoding)
        }
    }
    /// Linear texels of one decoded texture, row by row from the top.
    pub fn texels(&self, index: usize) -> impl ExactSizeIterator<Item = Vec3> + '_ {
        let [_, width, height, encoding] = self.descriptors[index];
        assert_ne!(encoding, PENDING, "Texture {index} is not decoded yet");
        (0..width as usize * height as usize)
            .map(move |i| self.texel(index, i as u32 % width, i as u32 / width))
    }
    /// Read the texels from now on where a renderer keeps them.
    pub(crate) fn share(&mut self, shared: Shared) {
        self.pixels = Vec::new();
        self.images = Vec::new();
        self.shared = Some(shared);
    }
    pub(crate) fn shared(&self) -> Option<&Shared> {
        self.shared.as_ref()
    }
    /// Replace every texel of one decoded texture, keeping full float precision.
    pub fn edit(&mut self, index: usize, change: impl Fn(Vec3) -> Vec3) {
        assert!(self.shared.is_none(), "A renderer reads these texels");
        let texels: Vec<_> = self
            .texels(index)
            .map(|p| change(p).extend(0.0).to_array())
            .collect();
        self.descriptors[index][0] = self.pixels.len() as u32;
        self.descriptors[index][3] = FLOAT;
        self.pixels.extend(texels);
    }
    /// Bytes held by texels.
    pub fn size(&self) -> usize {
        let images = self.images.iter().map(|i| size_of_val(i.as_slice()));
        let shared = self.shared.as_ref().map_or(0, |s| 4 * s.len);
        size_of_val(self.pixels.as_slice()) + images.sum::<usize>() + shared
    }
    #[inline]
    pub fn sample(&self, index: usize, uv: Vec2) -> Vec3 {
        let [_, width, height, _] = self.descriptors[index];
        let x = uv.x.rem_euclid(1.0) * width as f32 - 0.5;
        let y = (1.0 - uv.y.rem_euclid(1.0)) * height as f32 - 0.5;
        let ix = x.floor() as i32;
        let iy = y.floor() as i32;
        let texel = |x: i32, y: i32| {
            let x = x.rem_euclid(width as i32) as u32;
            let y = y.rem_euclid(height as i32) as u32;
            self.texel(index, x, y)
        };
        let top = texel(ix, iy).lerp(texel(ix + 1, iy), x - x.floor());
        let bottom = texel(ix, iy + 1).lerp(texel(ix + 1, iy + 1), x - x.floor());
        top.lerp(bottom, y - y.floor())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_exponent_texels_survive_a_round_trip() {
        for exponent in [10u8, 90, 128, 140, 200] {
            for texel in [[255, 1, 0, exponent], [128, 200, 77, exponent]] {
                assert_eq!(to_rgbe(from_rgbe(texel).to_array()), texel);
            }
        }
        // A file may store a color with a needlessly large exponent.
        let loose = from_rgbe([3, 60, 7, 130]);
        assert_eq!(from_rgbe(to_rgbe(loose.to_array())), loose);
        assert_eq!(to_rgbe([0.0; 3]), [0; 4]);
    }
}
