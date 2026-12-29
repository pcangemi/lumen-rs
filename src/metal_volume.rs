//! Light volumes on the graphics card: tracing the probes, then images for someone who walks.
use super::{MetalRenderer, Params, buffer, command_error, submission::SubmittedBatch};
use crate::{
    camera::Camera,
    geometry::pack_vec3,
    light_environment::EnvironmentTree,
    light_volume::{Air, Places, Sun},
    progressive::RenderControl,
    scene::Scene,
};
use anyhow::{Context, Result, ensure};
use bytemuck::Zeroable;
use glam::Vec3;
use metal::*;

pub(super) const SOURCE: &str = include_str!("volume.metal");
/// Rays for each direction of each probe, round after round. Each round adds a bounce of light
/// to the round before; the last ones are the ones to see.
const ROUNDS: [u32; 10] = [64, 64, 64, 64, 64, 64, 64, 128, 256, 768];
/// Short commands keep the display responsive: rays of a command, and commands of an image.
const RAYS: u32 = 1 << 18;
const BANDS: u32 = 4;

/// Traced probes, ready for the images of someone who walks.
pub(super) struct Volume {
    air: Air,
    cells: Buffer,
    light: Buffer,
    reach: Buffer,
}

impl Params {
    pub(super) fn new(scene: &Scene, camera: Camera, [width, height]: [u32; 2]) -> Self {
        Self {
            camera,
            sky: pack_vec3(scene.sky, 0.0),
            horizon: pack_vec3(scene.horizon, 0.0),
            environment: scene.packed_environment(),
            image: [width, height, 0, 1],
            config: [0; 4],
            adaptive: [0.0; 4],
            tile: [0; 4],
            medium: crate::medium::Medium::zeroed(),
        }
    }
}

impl MetalRenderer<'_> {
    /// Trace the light at these places. Returns false when cancelled.
    pub fn light_volume(&mut self, places: &Places, control: &RenderControl) -> Result<bool> {
        let count = places.list.len() * 6;
        ensure!(count > 0, "No probes");
        let [_, gather] = self.volume_pipelines.as_ref().context("No light volumes")?;
        let sky = self.sky.get_or_init(|| EnvironmentTree::build(self.scene));
        let sun = sky.as_ref().and_then(|sky| Sun::find(self.scene, sky));
        let mut light = vec![[0.0f32; 4]; count];
        let mut volume = Volume {
            air: Air::new(places, &light, sun),
            cells: buffer(&self.device, &places.cells),
            light: buffer(&self.device, &light),
            reach: buffer(&self.device, &places.reach),
        };
        let points: Vec<[f32; 4]> = places.list.iter().map(|p| p.extend(0.0).into()).collect();
        let points = buffer(&self.device, &points);
        let batch = (RAYS / count as u32).max(1);
        for (round, samples) in ROUNDS.into_iter().enumerate() {
            let film = buffer(&self.device, &vec![[0.0f32; 4]; count]);
            for first in (0..samples).step_by(batch as usize) {
                if !control.wait_until_ready() {
                    return Ok(false);
                }
                let mut params = Params::new(self.scene, Camera::zeroed(), [0, 0]);
                params.image = [0, 0, first, samples.min(first + batch)];
                params.config = [0, round as u32, self.scene.lights.len() as u32, 0];
                let extra = [(17, &points), (4, &film)];
                let command = self.walk(gather, &params, &volume, &extra, [count as u64, 1]);
                finish(command.commands())?;
            }
            // SAFETY: every command writing the film completed; it holds `count` float4s.
            let sums =
                unsafe { std::slice::from_raw_parts(film.contents().cast::<[f32; 4]>(), count) };
            for (out, sum) in light.iter_mut().zip(sums) {
                *out = sum.map(|value| value / sum[3].max(1.0));
            }
            volume.air = Air::new(places, &light, sun);
            volume.light = buffer(&self.device, &light);
        }
        self.volume = Some(volume);
        Ok(true)
    }

    /// Run one of the two kernels of light volumes over `size` threads.
    fn walk(
        &self,
        pipeline: &ComputePipelineState,
        params: &Params,
        volume: &Volume,
        extra: &[(u64, &Buffer)],
        size: [u64; 2],
    ) -> SubmittedBatch {
        let mut submitted = SubmittedBatch::new(1);
        objc::rc::autoreleasepool(|| {
            let command = self.queue.new_command_buffer();
            let encoder = command.new_compute_command_encoder();
            encoder.set_compute_pipeline_state(pipeline);
            let scene = [
                (0, &self.primitives),
                (1, &self.nodes),
                (2, &self.materials),
                (3, &self.lights),
                (7, &self.texels),
                (8, &self.texture_info),
                (9, &self.geometry),
                (14, &volume.cells),
                (15, &volume.light),
                (16, &volume.reach),
            ];
            for (index, resource) in scene.iter().chain(extra) {
                encoder.set_buffer(*index, Some(resource), 0);
            }
            encoder.set_bytes(
                6,
                size_of::<Params>() as u64,
                std::ptr::from_ref(params).cast(),
            );
            encoder.set_bytes(
                13,
                size_of::<Air>() as u64,
                std::ptr::from_ref(&volume.air).cast(),
            );
            let group = if size[1] == 1 { [64, 1] } else { [8, 8] };
            encoder.dispatch_threads(
                MTLSize::new(size[0], size[1], 1),
                MTLSize::new(group[0], group[1], 1),
            );
            encoder.end_encoding();
            command.commit();
            submitted.push(command);
        });
        submitted
    }

    pub fn has_light_volume(&self) -> bool {
        self.volume.is_some()
    }

    /// An image lit by the light volume, in the same units as a traced one.
    pub fn walk_preview(&mut self, camera: Camera, width: u32, height: u32) -> Result<Vec<Vec3>> {
        ensure!(
            width > 0 && height > 0 && width <= 1920 && height <= 1920,
            "Invalid preview dimensions"
        );
        let count = width as usize * height as usize;
        if self.preview_pixel_count != count {
            self.preview_film = self
                .device
                .new_buffer(16 * count as u64, MTLResourceOptions::StorageModeShared);
            self.preview_pixel_count = count;
        }
        let volume = self.volume.as_ref().context("No light volume")?;
        let [pipeline, _] = self.volume_pipelines.as_ref().context("No light volumes")?;
        let rows = height.div_ceil(BANDS);
        let bands: Vec<SubmittedBatch> = (0..height)
            .step_by(rows as usize)
            .map(|top| {
                let mut params = Params::new(self.scene, camera, [width, height]);
                params.tile = [0, top, width, rows.min(height - top)];
                let size = [width, params.tile[3]].map(u64::from);
                self.walk(pipeline, &params, volume, &[(4, &self.preview_film)], size)
            })
            .collect();
        for band in &bands {
            finish(band.commands())?;
        }
        // SAFETY: every band completed; the buffer contains exactly count float4s.
        let pixels = unsafe {
            std::slice::from_raw_parts(self.preview_film.contents().cast::<[f32; 4]>(), count)
        };
        Ok(pixels.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect())
    }
}

fn finish(commands: &[CommandBuffer]) -> Result<()> {
    for command in commands {
        command.wait_until_completed();
        ensure!(
            command.status() == MTLCommandBufferStatus::Completed,
            "Metal light volume failed: {}",
            command_error(command)
        );
    }
    Ok(())
}
