//! Optional Open Image Denoise integration through its documented C API.
//! Filtering only changes display/output pixels; Monte Carlo accumulators remain untouched.
use crate::{
    camera::Camera,
    geometry::{Ray, offset},
    progressive::RenderControl,
    rng::Rng,
    scene::Scene,
};
use anyhow::{Context, Result, bail, ensure};
use glam::Vec3;
use libloading::Library;
use rayon::prelude::*;
use std::{
    ffi::{CStr, c_char, c_void},
    path::PathBuf,
};

/// Primary rays averaged for the guides of each pixel.
const GUIDE_SAMPLES: u32 = 8;

type Handle = *mut c_void;
type NewDevice = unsafe extern "C" fn(i32) -> Handle;
type Commit = unsafe extern "C" fn(Handle);
type Release = unsafe extern "C" fn(Handle);
type GetError = unsafe extern "C" fn(Handle, *mut *const c_char) -> i32;
type NewFilter = unsafe extern "C" fn(Handle, *const c_char) -> Handle;
type NewBuffer = unsafe extern "C" fn(Handle, usize) -> Handle;
type WriteBuffer = unsafe extern "C" fn(Handle, usize, usize, *const c_void);
type ReadBuffer = unsafe extern "C" fn(Handle, usize, usize, *mut c_void);
type SetImage =
    unsafe extern "C" fn(Handle, *const c_char, Handle, i32, usize, usize, usize, usize, usize);
type SetBool = unsafe extern "C" fn(Handle, *const c_char, bool);
type SetInt = unsafe extern "C" fn(Handle, *const c_char, i32);

struct Api {
    new_filter: NewFilter,
    release_filter: Release,
    release_device: Release,
    get_error: GetError,
    new_buffer: NewBuffer,
    write_buffer: WriteBuffer,
    read_buffer: ReadBuffer,
    release_buffer: Release,
    set_image: SetImage,
    set_bool: SetBool,
    set_int: SetInt,
    commit_filter: Commit,
    execute_filter: Commit,
}
/// This handle stays on its owning worker thread. It is never shared with the window thread.
pub struct Denoiser {
    api: Api,
    device: Handle,
    gpu: bool,
    _library: Library,
}
/// Memory of the denoising device, which may not be able to read ours.
struct Image<'a> {
    api: &'a Api,
    handle: Handle,
    count: usize,
}
impl Image<'_> {
    fn write(&self, pixels: &[[f32; 3]]) {
        assert_eq!(pixels.len(), self.count);
        // SAFETY: The buffer holds exactly `count` packed float3s, as the slice does.
        unsafe {
            (self.api.write_buffer)(self.handle, 0, size_of_val(pixels), pixels.as_ptr().cast())
        }
    }
    fn read(&self) -> Vec<[f32; 3]> {
        let mut pixels = vec![[0.0f32; 3]; self.count];
        // SAFETY: The buffer holds exactly `count` packed float3s, as the vector does.
        unsafe {
            (self.api.read_buffer)(
                self.handle,
                0,
                size_of_val(pixels.as_slice()),
                pixels.as_mut_ptr().cast(),
            )
        }
        pixels
    }
}
impl Drop for Image<'_> {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of a buffer returned by oidnNewBuffer.
        unsafe { (self.api.release_buffer)(self.handle) }
    }
}
struct Filter<'a> {
    api: &'a Api,
    handle: Handle,
}
impl Drop for Filter<'_> {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of a filter returned by oidnNewFilter.
        unsafe { (self.api.release_filter)(self.handle) }
    }
}
impl Drop for Denoiser {
    fn drop(&mut self) {
        // SAFETY: All borrowed filter handles have been dropped before their owning device.
        unsafe { (self.api.release_device)(self.device) }
    }
}

pub struct Guides {
    albedo: Vec<[f32; 3]>,
    normal: Vec<[f32; 3]>,
}
impl Guides {
    /// Average primary surface features with the same camera model as the beauty image.
    pub fn new(scene: &Scene, width: u32, height: u32) -> Self {
        Self::for_camera(
            scene,
            scene.camera,
            width,
            height,
            &RenderControl::default(),
        )
        .unwrap()
    }

    /// Guides from fewer rays, for images that must come at once.
    pub fn quick(
        scene: &Scene,
        camera: Camera,
        width: u32,
        height: u32,
        control: &RenderControl,
    ) -> Option<Self> {
        Self::sampled(scene, camera, [width, height], 2, control)
    }

    /// Cancel feature extraction between pixels when navigation invalidates this camera.
    pub fn for_camera(
        scene: &Scene,
        camera: Camera,
        width: u32,
        height: u32,
        control: &RenderControl,
    ) -> Option<Self> {
        Self::sampled(scene, camera, [width, height], GUIDE_SAMPLES, control)
    }

    fn sampled(
        scene: &Scene,
        camera: Camera,
        [width, height]: [u32; 2],
        samples: u32,
        control: &RenderControl,
    ) -> Option<Self> {
        let values: Vec<([f32; 3], [f32; 3])> = (0..width * height)
            .into_par_iter()
            .map(|index| {
                if control.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                    return ([0.0; 3], [0.0; 3]);
                }
                let mut albedo = Vec3::ZERO;
                let mut normal = Vec3::ZERO;
                for sample in 0..samples {
                    let mut rng = Rng::new(index, sample, 0xa07);
                    let ray = camera.ray(index % width, index / width, width, height, &mut rng);
                    let (color, direction) = features(scene, scene.under_section(ray), &mut rng);
                    albedo += color;
                    normal += direction;
                }
                (
                    (albedo / samples as f32)
                        .clamp(Vec3::ZERO, Vec3::ONE)
                        .to_array(),
                    (normal / samples as f32).to_array(),
                )
            })
            .collect();
        if control.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        Some(Self {
            albedo: values.iter().map(|v| v.0).collect(),
            normal: values.into_iter().map(|v| v.1).collect(),
        })
    }
}
/// Color and normal of what a pixel shows: through panes, up to the photographed exterior.
fn features(scene: &Scene, mut ray: Ray, rng: &mut Rng) -> (Vec3, Vec3) {
    for _ in 0..6 {
        let hit = scene.intersect(ray, f32::INFINITY, false);
        let limit = hit.as_ref().map_or(f32::INFINITY, |hit| hit.t);
        if scene
            .medium
            .as_ref()
            .is_some_and(|medium| medium.sample(ray, limit, rng).is_some())
        {
            return (Vec3::ONE, Vec3::ZERO);
        }
        let Some(hit) = hit else {
            let outside = scene.environment_map.is_some();
            let color = if outside {
                scene.environment(ray.direction)
            } else {
                Vec3::ONE
            };
            return (color.clamp(Vec3::ZERO, Vec3::ONE), Vec3::ZERO);
        };
        let material = &scene.materials[hit.material];
        if material.is_thin_glass() {
            ray.origin = offset(hit.p, hit.geometric, ray.direction);
            continue;
        }
        let (shaded, normal) = scene.surface_shading(&hit, -ray.direction);
        if shaded.surface[1] > 0.5 && shaded.surface[0] < 0.1 && !material.is_glass() {
            // A mirror shows what it reflects.
            let direction = ray.direction - 2.0 * ray.direction.dot(normal) * normal;
            ray = Ray {
                origin: offset(hit.p, hit.geometric, direction),
                direction,
            };
            continue;
        }
        let color = if material.is_glass() || material.is_light() {
            Vec3::ONE
        } else {
            scene.surface_color(&hit)
        };
        return (color, normal);
    }
    (Vec3::ONE, Vec3::ZERO)
}
impl Denoiser {
    /// Run on the GPU when Open Image Denoise supports it, otherwise on the CPU.
    pub fn new() -> Result<Self> {
        const METAL: i32 = 5;
        const CPU: i32 = 1;
        if cfg!(target_os = "macos")
            && let Ok(denoiser) = Self::on_device(METAL)
        {
            return Ok(denoiser);
        }
        Self::on_device(CPU)
    }
    /// Short description for render statistics.
    pub fn name(&self) -> &'static str {
        if self.gpu {
            "Open Image Denoise 2.x / Metal / high"
        } else {
            "Open Image Denoise 2.x / CPU / high"
        }
    }
    fn on_device(kind: i32) -> Result<Self> {
        let filename = if cfg!(target_os = "macos") {
            "libOpenImageDenoise.dylib"
        } else if cfg!(target_os = "windows") {
            "OpenImageDenoise.dll"
        } else {
            "libOpenImageDenoise.so"
        };
        let path = std::env::var_os("OIDN_LIBRARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                crate::files::root()
                    .join(".runtime/oidn/lib")
                    .join(filename)
            });
        // SAFETY: Only the documented OIDN 2.x C ABI is loaded. The Library is retained
        // for the entire lifetime of every function pointer and every OIDN object.
        unsafe {
            let library = Library::new(&path).with_context(|| {
                format!(
                    "Cannot load {}. Run ./scripts/setup-denoiser.sh",
                    path.display()
                )
            })?;
            let new_device: NewDevice = *library.get(b"oidnNewDevice\0")?;
            let commit_device: Commit = *library.get(b"oidnCommitDevice\0")?;
            let api = Api {
                new_filter: *library.get(b"oidnNewFilter\0")?,
                release_filter: *library.get(b"oidnReleaseFilter\0")?,
                release_device: *library.get(b"oidnReleaseDevice\0")?,
                get_error: *library.get(b"oidnGetDeviceError\0")?,
                new_buffer: *library.get(b"oidnNewBuffer\0")?,
                write_buffer: *library.get(b"oidnWriteBuffer\0")?,
                read_buffer: *library.get(b"oidnReadBuffer\0")?,
                release_buffer: *library.get(b"oidnReleaseBuffer\0")?,
                set_image: *library.get(b"oidnSetFilterImage\0")?,
                set_bool: *library.get(b"oidnSetFilterBool\0")?,
                set_int: *library.get(b"oidnSetFilterInt\0")?,
                commit_filter: *library.get(b"oidnCommitFilter\0")?,
                execute_filter: *library.get(b"oidnExecuteFilter\0")?,
            };
            let device = new_device(kind);
            ensure!(
                !device.is_null(),
                "Open Image Denoise could not create its device"
            );
            let result = Self {
                api,
                device,
                gpu: kind != 1,
                _library: library,
            };
            commit_device(device);
            result.check_error()?;
            Ok(result)
        }
    }
    fn check_error(&self) -> Result<()> {
        let mut message = std::ptr::null();
        // SAFETY: The device is valid; OIDN owns the returned, NUL-terminated error message.
        unsafe {
            if (self.api.get_error)(self.device, &mut message) != 0 {
                let detail = if message.is_null() {
                    "unknown error".into()
                } else {
                    CStr::from_ptr(message).to_string_lossy()
                };
                bail!("Open Image Denoise: {detail}");
            }
        }
        Ok(())
    }
    pub fn filter(
        &self,
        pixels: &[Vec3],
        guides: &Guides,
        width: u32,
        height: u32,
    ) -> Result<Vec<Vec3>> {
        let mut sequence = self.sequence(width, height)?;
        sequence.guide(guides, &RenderControl::default())?;
        sequence.filter(pixels)
    }

    /// Keep the filters of one image size ready: preparing them takes far longer than running
    /// them, which matters for images that follow one another.
    pub fn sequence(&self, width: u32, height: u32) -> Result<Sequence<'_>> {
        ensure!(
            width > 0 && height > 0,
            "Denoising buffer dimensions do not match"
        );
        let size = [width, height];
        Ok(Sequence {
            albedo: self.pass(size, &[c"albedo"], false)?,
            normal: self.pass(size, &[c"normal"], false)?,
            color: self.pass(size, &[c"color", c"albedo", c"normal"], true)?,
            guided: false,
            denoiser: self,
        })
    }

    /// Prepare one filter over packed float3 images.
    fn pass(&self, size: [u32; 2], names: &[&CStr], hdr: bool) -> Result<Pass<'_>> {
        const FLOAT3: i32 = 3;
        const HIGH: i32 = 6;
        const MEMORY: i32 = 400;
        let [width, height] = size.map(|n| n as usize);
        let count = width * height;
        let api = &self.api;
        let image = || -> Result<Image> {
            // SAFETY: The device is valid; `Image` releases the buffer.
            let handle = unsafe { (api.new_buffer)(self.device, count * 12) };
            ensure!(!handle.is_null(), "Not enough memory for denoising");
            Ok(Image { api, handle, count })
        };
        let output = image()?;
        let inputs = names.iter().map(|_| image()).collect::<Result<Vec<_>>>()?;
        // SAFETY: Every image is count tightly packed float3s, in buffers that `Pass` keeps
        // for as long as the filter.
        let filter = unsafe {
            let handle = (api.new_filter)(self.device, c"RT".as_ptr());
            ensure!(
                !handle.is_null(),
                "Open Image Denoise could not create its RT filter"
            );
            let filter = Filter { api, handle };
            let all = names.iter().copied().zip(&inputs);
            for (name, image) in all.chain([(c"output", &output)]) {
                (api.set_image)(
                    handle,
                    name.as_ptr(),
                    image.handle,
                    FLOAT3,
                    width,
                    height,
                    0,
                    0,
                    0,
                );
            }
            if hdr {
                (api.set_bool)(handle, c"hdr".as_ptr(), true);
                (api.set_bool)(handle, c"cleanAux".as_ptr(), true);
            }
            (api.set_int)(handle, c"quality".as_ptr(), HIGH);
            // Larger images are cleaned tile by tile: the scene needs the memory more.
            (api.set_int)(handle, c"maxMemoryMB".as_ptr(), MEMORY);
            (api.commit_filter)(handle);
            filter
        };
        self.check_error()?;
        Ok(Pass {
            filter,
            inputs,
            output,
        })
    }
}

/// A prepared filter with the images it reads and writes.
struct Pass<'a> {
    // Released before its images.
    filter: Filter<'a>,
    inputs: Vec<Image<'a>>,
    output: Image<'a>,
}

impl Pass<'_> {
    fn run(&self, denoiser: &Denoiser) -> Result<Vec<[f32; 3]>> {
        // SAFETY: The filter was committed with buffers that `self` still owns. This call is
        // synchronous: it completes before any of them is read.
        unsafe { (self.filter.api.execute_filter)(self.filter.handle) };
        denoiser.check_error()?;
        Ok(self.output.read())
    }
}

/// Filters ready for images of one size.
pub struct Sequence<'a> {
    albedo: Pass<'a>,
    normal: Pass<'a>,
    color: Pass<'a>,
    guided: bool,
    denoiser: &'a Denoiser,
}

impl Sequence<'_> {
    /// Set what the next images show. Needed again only when the camera moves. Returns false,
    /// without guides, when cancelled between two passes.
    pub fn guide(&mut self, guides: &Guides, control: &RenderControl) -> Result<bool> {
        let count = self.color.output.count;
        ensure!(
            guides.albedo.len() == count && guides.normal.len() == count,
            "Denoising buffer dimensions do not match"
        );
        self.guided = false;
        // Filter the guides first: noise-free guides keep the texture of the surfaces.
        for (index, pass, values) in [
            (1, &self.albedo, &guides.albedo),
            (2, &self.normal, &guides.normal),
        ] {
            pass.inputs[0].write(values);
            self.color.inputs[index].write(&pass.run(self.denoiser)?);
            if control.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(false);
            }
        }
        self.guided = true;
        Ok(true)
    }

    pub fn filter(&self, pixels: &[Vec3]) -> Result<Vec<Vec3>> {
        ensure!(self.guided, "Denoising needs the guides of the image");
        ensure!(
            pixels.len() == self.color.output.count,
            "Denoising buffer dimensions do not match"
        );
        ensure!(
            pixels.iter().all(|pixel| pixel.is_finite()),
            "Denoising input contains non-finite values"
        );
        let color: Vec<[f32; 3]> = pixels
            .iter()
            .map(|pixel| pixel.max(Vec3::ZERO).to_array())
            .collect();
        self.color.inputs[0].write(&color);
        let output = self.color.run(self.denoiser)?;
        let output: Vec<Vec3> = output.into_iter().map(Vec3::from).collect();
        ensure!(
            output.iter().all(|pixel| pixel.is_finite()),
            "Denoiser returned non-finite values"
        );
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the optional Open Image Denoise runtime"]
    fn oidn_reduces_noise_without_changing_a_constant_field() {
        let width = 64;
        let height = 64;
        let count = (width * height) as usize;
        let mut rng = Rng::new(1, 0, 42);
        let input: Vec<Vec3> = (0..count)
            .map(|_| Vec3::splat(0.4 + (rng.uniform() - 0.5) * 0.2))
            .collect();
        let guides = Guides {
            albedo: vec![[0.4; 3]; count],
            normal: vec![[0.0, 0.0, 1.0]; count],
        };
        let denoiser = Denoiser::new().unwrap();
        let output = denoiser.filter(&input, &guides, width, height).unwrap();
        let error = |pixels: &[Vec3]| {
            pixels
                .iter()
                .map(|pixel| (*pixel - Vec3::splat(0.4)).length_squared())
                .sum::<f32>()
                / count as f32
        };
        assert!(error(&output) < error(&input) * 0.3);
        assert!(output.iter().all(|pixel| pixel.is_finite()));
        assert!(
            denoiser
                .filter(&input[..1], &guides, width, height)
                .is_err()
        );
    }
}
