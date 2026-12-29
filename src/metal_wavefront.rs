//! Wavefront scheduling: small kernels over queues of live paths, sized by the GPU itself.
use super::{MetalRenderer, MetalTuning, Params, command_error, gpu_seconds, submission};
use crate::light_environment::EnvironmentTree;
use crate::light_grid::{self, LightGrid};
use crate::progressive::{RenderControl, Tile, TileUpdate, tiles_with_size};
use crate::render::{GpuDispatchStats, RenderSettings};
use anyhow::{Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use metal::*;
use std::time::Instant;

pub(super) const SOURCE: &str = include_str!("wavefront.metal");
const TILE: u32 = 128;
/// Short commands keep the display responsive.
const TARGET_COMMAND_SECONDS: f64 = 0.020;
/// Overlap two command buffers so the GPU never waits for the CPU between them.
const WINDOW: usize = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct WaveParams {
    current: u32,
    item_count: u32,
    fresh: u32,
    group_size: u32,
    tiles_x: u32,
    tile_size: u32,
    pad: [u32; 2],
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Counters {
    active: [u32; 2],
    shadows: u32,
    done: u32,
    next_item: u32,
    finished: u32,
}

/// Light patches, selection tables, and the patch count when the tables are in use.
pub(super) type LightTables = (Buffer, Buffer, Option<u32>);

pub(super) struct Wavefront {
    prepare_trace: ComputePipelineState,
    prepare_resolve: ComputePipelineState,
    intersect: ComputePipelineState,
    shade: ComputePipelineState,
    shadow: ComputePipelineState,
    regenerate: ComputePipelineState,
    light_tests: Option<[ComputePipelineState; 2]>,
    group_size: u32,
    pool: u32,
    rays: Buffer,
    paths: Buffer,
    hits: Buffer,
    media: Buffer,
    counters: Buffer,
    arguments: Buffer,
    queues: [Buffer; 2],
    done: Buffer,
    shadows: Buffer,
}

impl Wavefront {
    pub(super) fn new(
        device: &Device,
        tuning: MetalTuning,
        media: usize,
        light_grid: bool,
        pipeline: impl Fn(&str) -> Result<ComputePipelineState>,
    ) -> Result<Self> {
        let pool = if tuning.pool == 0 {
            1 << 17
        } else {
            tuning.pool
        };
        let group_size = if tuning.simd_groups == 0 {
            128
        } else {
            tuning.simd_groups as u32 * 32
        };
        let private = |bytes: u64| {
            device.new_buffer(
                bytes * u64::from(pool),
                MTLResourceOptions::StorageModePrivate,
            )
        };
        let shared = |bytes: u64| device.new_buffer(bytes, MTLResourceOptions::StorageModeShared);
        let wave = Self {
            prepare_trace: pipeline("wave_prepare_trace")?,
            prepare_resolve: pipeline("wave_prepare_resolve")?,
            intersect: pipeline("wave_intersect")?,
            shade: pipeline("wave_shade")?,
            shadow: pipeline("wave_shadow")?,
            regenerate: pipeline("wave_regenerate")?,
            light_tests: light_grid
                .then(|| {
                    Ok::<_, anyhow::Error>([
                        pipeline("wave_light_test")?,
                        pipeline("wave_gather_test")?,
                    ])
                })
                .transpose()?,
            group_size,
            pool,
            rays: private(32),
            paths: private(64),
            hits: private(16),
            media: private(4 * media as u64),
            counters: shared(std::mem::size_of::<Counters>() as u64),
            arguments: shared(48),
            queues: [private(4), private(4)],
            done: shared(4 * u64::from(pool)),
            shadows: private(64),
        };
        for p in [&wave.intersect, &wave.shade, &wave.shadow, &wave.regenerate] {
            ensure!(
                p.max_total_threads_per_threadgroup() >= u64::from(group_size),
                "Wavefront kernels do not support {group_size} threads per group"
            );
        }
        Ok(wave)
    }
}

/// Pixels in center-first tiles, Morton-ordered inside each tile for coherent neighbours.
fn pixel_order(tiles: &[Tile], width: u32) -> Vec<u32> {
    let mut order = Vec::new();
    for tile in tiles {
        for code in 0..TILE * TILE {
            let (mut x, mut y) = (0, 0);
            for bit in 0..TILE.ilog2() {
                x |= (code >> (2 * bit) & 1) << bit;
                y |= (code >> (2 * bit + 1) & 1) << bit;
            }
            if x < tile.width && y < tile.height {
                order.push((tile.y + y) * width + tile.x + x);
            }
        }
    }
    order
}

impl MetalRenderer<'_> {
    /// Render every requested sample into the film. Pixels accumulate their own samples in
    /// order, so the image does not depend on queue order, pool size or command length.
    pub(super) fn trace_wavefront(
        &self,
        wave: &Wavefront,
        params: &Params,
        s: RenderSettings,
        control: &RenderControl,
        progressive: bool,
        mut on_tile: impl FnMut(TileUpdate),
    ) -> Result<GpuDispatchStats> {
        let start = Instant::now();
        let lights = self.light_buffers(wave, params)?;
        let mut params = *params;
        if let Some(count) = lights.2 {
            params.config[2] = count;
        }
        let params = &params;
        let tiles = tiles_with_size(s.width, s.height, TILE);
        let tiles_x = s.width.div_ceil(TILE);
        let order = pixel_order(&tiles, s.width);
        let items = super::buffer(&self.device, &order);
        let tile_bytes = u64::from(tiles_x * s.height.div_ceil(TILE)) * 4;
        let shared = MTLResourceOptions::StorageModeShared;
        let tile_counts = self.device.new_buffer(tile_bytes, shared);
        let reports: Vec<_> = (0..WINDOW)
            .map(|_| self.device.new_buffer(tile_bytes, shared))
            .collect();
        let slots = wave.pool.min(order.len() as u32);
        let mut stats = GpuDispatchStats {
            command_count: 0,
            gpu_seconds: 0.0,
            max_command_seconds: 0.0,
            max_samples_per_command: 0,
            threads_per_threadgroup: u64::from(wave.group_size),
            tile_size: TILE,
        };
        let mut previous_samples = vec![0u32; if progressive { order.len() } else { 0 }];
        let (mut completed_samples, mut completed_work) = (0u64, 0u64);
        let mut iterations = 4u32;
        // The viewer refreshes early, then lengthens passes. Offline work needs no refresh.
        let mut batch = if progressive { 1 } else { s.batch };
        let mut sample = 0;
        while sample < s.samples {
            let pass_end = s.samples.min(sample + batch);
            // SAFETY: Every earlier command completed, so the CPU owns these shared buffers.
            // Each is at least as long as the range written here.
            unsafe {
                let done = wave.done.contents().cast::<u32>();
                for i in 0..slots {
                    done.add(i as usize).write(i);
                }
                wave.counters.contents().cast::<Counters>().write(Counters {
                    done: slots,
                    ..Counters::zeroed()
                });
                std::ptr::write_bytes(tile_counts.contents().cast::<u8>(), 0, tile_bytes as usize);
            }
            let mut params = *params;
            params.image = [s.width, s.height, sample, pass_end];
            let mut emitted = vec![false; tiles.len()];
            let mut remaining = tiles.len();
            let mut pending: std::collections::VecDeque<(submission::SubmittedBatch, usize, u32)> =
                Default::default();
            let (mut submitted, mut finished, mut stopped) = (0usize, false, false);
            loop {
                while !finished && !stopped && pending.len() < WINDOW {
                    if !control.wait_until_ready() {
                        stopped = true;
                        break;
                    }
                    let report = submitted % WINDOW;
                    let command = self.encode(
                        wave,
                        &params,
                        &items,
                        order.len() as u32,
                        tiles_x,
                        &tile_counts,
                        progressive.then(|| &reports[report]),
                        submitted == 0,
                        iterations,
                        &lights,
                    );
                    pending.push_back((command, report, iterations));
                    submitted += 1;
                }
                let Some((batch, report, encoded)) = pending.pop_front() else {
                    break;
                };
                let command = &batch.commands()[0];
                command.wait_until_completed();
                ensure!(
                    command.status() == MTLCommandBufferStatus::Completed,
                    "Metal wavefront command failed: {} (samples {sample}..{pass_end})",
                    command_error(command)
                );
                let seconds = gpu_seconds(command);
                stats.command_count += 1;
                stats.gpu_seconds += seconds;
                stats.max_command_seconds = stats.max_command_seconds.max(seconds);
                // SAFETY: `finished` only ever changes from zero to one within a pass.
                finished |= unsafe {
                    std::ptr::read_volatile(
                        &raw const (*wave.counters.contents().cast::<Counters>()).finished,
                    )
                } != 0;
                let suggested = f64::from(encoded) * TARGET_COMMAND_SECONDS / seconds.max(1e-5);
                iterations = (suggested as u32).clamp(2, encoded * 2).clamp(2, 64) & !1;
                if !progressive {
                    continue;
                }
                // SAFETY: The completed command copied these counts; the slot is reused only
                // by a command submitted after this read.
                let counts = unsafe {
                    std::slice::from_raw_parts(
                        reports[report].contents().cast::<u32>(),
                        tile_bytes as usize / 4,
                    )
                }
                .to_vec();
                for (index, tile) in tiles.iter().enumerate() {
                    let count = counts[(tile.y / TILE * tiles_x + tile.x / TILE) as usize];
                    if emitted[index] || (count as usize) < tile.pixel_count() {
                        continue;
                    }
                    emitted[index] = true;
                    remaining -= 1;
                    let mut pixels = Vec::with_capacity(tile.pixel_count());
                    for local in 0..tile.pixel_count() {
                        let at = tile.image_index(local, s.width);
                        // SAFETY: This tile's pixels are complete for the pass and no longer
                        // written; other tiles may still be, so the film is not borrowed.
                        let value =
                            unsafe { self.film.contents().cast::<[f32; 4]>().add(at).read() };
                        let samples = value[3] as u32;
                        completed_samples += u64::from(samples - previous_samples[at]);
                        previous_samples[at] = samples;
                        pixels.push(Vec3::new(value[0], value[1], value[2]) / value[3].max(1.0));
                    }
                    completed_work += tile.pixel_count() as u64 * u64::from(pass_end - sample);
                    on_tile(TileUpdate {
                        tile: *tile,
                        pixels,
                        completed_samples,
                        progress: completed_work as f32 / (order.len() as f32 * s.samples as f32),
                        pass_samples: pass_end,
                        pass_complete: remaining == 0,
                        elapsed: start.elapsed(),
                    });
                }
            }
            if stopped {
                break;
            }
            stats.max_samples_per_command = stats.max_samples_per_command.max(pass_end - sample);
            sample = pass_end;
            batch = (batch * 2).min(s.batch);
        }
        Ok(stats)
    }

    /// Light records and selection tables, rebuilt when the view changes.
    fn light_buffers(&self, wave: &Wavefront, params: &Params) -> Result<LightTables> {
        let Some([light_test, gather_test]) = &wave.light_tests else {
            let empty = super::buffer::<u32>(&self.device, &[]);
            return Ok((self.lights.clone(), empty, None));
        };
        let key = bytemuck::bytes_of(&params.camera).to_vec();
        let mut cached = self.light_tables.lock().unwrap();
        if let Some((view, tables)) = &*cached
            && *view == key
        {
            return Ok(tables.clone());
        }
        let sky = self.sky.get_or_init(|| EnvironmentTree::build(self.scene));
        let Some(mut grid) = LightGrid::build(self.scene, sky.as_ref(), params.camera) else {
            // Black lights: the kernels never sample them, nor read the tables.
            let empty = super::buffer(&self.device, &[0u32; 64]);
            let tables = (self.lights.clone(), empty, Some(0));
            *cached = Some((key, tables.clone()));
            return Ok(tables);
        };
        let patches = super::buffer(&self.device, &grid.patches);
        let words = super::buffer(&self.device, &grid.words);
        let vertices = super::buffer(&self.device, &grid.vertices);
        // Short commands keep the display responsive.
        const PAIRS: u32 = 1 << 19;
        let mut commands = Vec::new();
        let mut submit = |test: &ComputePipelineState, pairs: u32, bytes: u64, tests: u32| {
            let results = self.device.new_buffer(
                u64::from(pairs) * bytes,
                MTLResourceOptions::StorageModeShared,
            );
            for first in (0..pairs).step_by(PAIRS as usize) {
                let count = PAIRS.min(pairs - first);
                let mut submitted = submission::SubmittedBatch::new(1);
                objc::rc::autoreleasepool(|| {
                    let command = self.queue.new_command_buffer();
                    let encoder = command.new_compute_command_encoder();
                    encoder.set_compute_pipeline_state(test);
                    for (index, resource) in [
                        (0, &self.primitives),
                        (1, &self.nodes),
                        (2, &self.materials),
                        (3, &patches),
                        (7, &self.texels),
                        (8, &self.texture_info),
                        (9, &self.geometry),
                        (13, &vertices),
                        (14, &results),
                        (26, &words),
                    ] {
                        encoder.set_buffer(index, Some(resource), 0);
                    }
                    encoder.set_bytes(
                        6,
                        std::mem::size_of::<Params>() as u64,
                        std::ptr::from_ref(params).cast(),
                    );
                    let range = [first, count, light_grid::REPRESENTATIVES as u32, tests];
                    encoder.set_bytes(24, 16, range.as_ptr().cast());
                    let group = u64::from(wave.group_size);
                    encoder.dispatch_thread_groups(
                        MTLSize::new(u64::from(count).div_ceil(group), 1, 1),
                        MTLSize::new(group, 1, 1),
                    );
                    encoder.end_encoding();
                    command.commit();
                    submitted.push(command);
                });
                commands.push(submitted);
            }
            results
        };
        let pairs = grid.regions * grid.clusters;
        let bins = grid.regions * light_grid::GUIDE_BINS;
        let rays = light_grid::GUIDE_RAYS;
        let lit = submit(light_test, pairs as u32, 12, light_grid::TESTS);
        let gathered = submit(gather_test, (bins * rays) as u32, 8, rays as u32);
        for batch in &commands {
            let command = &batch.commands()[0];
            command.wait_until_completed();
            ensure!(
                command.status() == MTLCommandBufferStatus::Completed,
                "Metal light test failed: {}",
                command_error(command)
            );
        }
        // SAFETY: Every command writing these results has completed, and each buffer holds
        // exactly the requested number of records. Region indices are at most `regions`.
        unsafe {
            grid.finish(
                std::slice::from_raw_parts(lit.contents().cast::<[f32; 3]>(), pairs),
                std::slice::from_raw_parts(gathered.contents().cast(), bins),
            );
        }
        let tables = (
            patches,
            super::buffer(&self.device, &grid.words),
            Some(grid.patches.len() as u32),
        );
        *cached = Some((key, tables.clone()));
        Ok(tables)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode(
        &self,
        wave: &Wavefront,
        params: &Params,
        items: &Buffer,
        item_count: u32,
        tiles_x: u32,
        tile_counts: &Buffer,
        report: Option<&Buffer>,
        first: bool,
        iterations: u32,
        lights: &LightTables,
    ) -> submission::SubmittedBatch {
        let mut submitted = submission::SubmittedBatch::new(1);
        objc::rc::autoreleasepool(|| {
            let command = self.queue.new_command_buffer();
            // Serial dispatch: each kernel observes the previous kernel's writes.
            let encoder = command.new_compute_command_encoder();
            for (index, resource) in [
                (0, &self.primitives),
                (1, &self.nodes),
                (2, &self.materials),
                (3, &lights.0),
                (4, &self.film),
                (5, &self.moments),
                (7, &self.texels),
                (8, &self.texture_info),
                (9, &self.geometry),
                (13, &wave.rays),
                (14, &wave.paths),
                (15, &wave.hits),
                (16, &wave.media),
                (17, &wave.counters),
                (18, &wave.arguments),
                (21, &wave.done),
                (22, &wave.shadows),
                (26, &lights.1),
                (23, items),
                (25, tile_counts),
            ] {
                encoder.set_buffer(index, Some(resource), 0);
            }
            encoder.set_bytes(
                6,
                std::mem::size_of::<Params>() as u64,
                std::ptr::from_ref(params).cast(),
            );
            let configure = |current: u32, fresh: bool| {
                let values = WaveParams {
                    current,
                    item_count,
                    fresh: u32::from(fresh),
                    group_size: wave.group_size,
                    tiles_x,
                    tile_size: TILE,
                    pad: [0; 2],
                };
                encoder.set_bytes(
                    24,
                    std::mem::size_of::<WaveParams>() as u64,
                    std::ptr::from_ref(&values).cast(),
                );
            };
            let group = MTLSize::new(u64::from(wave.group_size), 1, 1);
            let single = |pipeline: &ComputePipelineState| {
                encoder.set_compute_pipeline_state(pipeline);
                encoder.dispatch_thread_groups(MTLSize::new(1, 1, 1), MTLSize::new(1, 1, 1));
            };
            let queued = |pipeline: &ComputePipelineState, argument: u64| {
                encoder.set_compute_pipeline_state(pipeline);
                encoder.dispatch_thread_groups_indirect(&wave.arguments, argument * 16, group);
            };
            if first {
                configure(0, true);
                encoder.set_buffer(20, Some(&wave.queues[0]), 0);
                single(&wave.prepare_resolve);
                queued(&wave.regenerate, 2);
            }
            // An even count returns to queue zero, where the next command starts.
            for iteration in 0..iterations {
                let current = iteration & 1;
                configure(current, false);
                encoder.set_buffer(19, Some(&wave.queues[current as usize]), 0);
                encoder.set_buffer(20, Some(&wave.queues[1 - current as usize]), 0);
                single(&wave.prepare_trace);
                queued(&wave.intersect, 0);
                queued(&wave.shade, 0);
                single(&wave.prepare_resolve);
                queued(&wave.shadow, 1);
                configure(1 - current, false);
                queued(&wave.regenerate, 2);
            }
            encoder.end_encoding();
            if let Some(report) = report {
                let blit = command.new_blit_command_encoder();
                blit.copy_from_buffer(tile_counts, 0, report, 0, report.length());
                blit.end_encoding();
            }
            command.commit();
            submitted.push(command);
        });
        submitted
    }
}
