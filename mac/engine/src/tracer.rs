//! The scene of a home on the graphics card, for its photographs and its visits.
use anyhow::Result;
use glam::Vec3;
use lumen_rs::{
    camera::Camera,
    light_volume::{Floor, Places},
    progressive::{RenderControl, TileUpdate},
    render::{RenderOutput, RenderSettings},
    scene::Scene,
};

/// Metal when this machine has it, all processor cores otherwise.
pub struct Tracer<'a> {
    scene: &'a Scene,
    #[cfg(target_os = "macos")]
    metal: Option<lumen_rs::metal_backend::MetalRenderer<'a>>,
}

impl<'a> Tracer<'a> {
    /// Get a scene ready before it is lent to a tracer.
    pub fn prepare(scene: &mut Scene) -> Result<()> {
        #[cfg(target_os = "macos")]
        if lumen_rs::metal_backend::available().is_some() {
            lumen_rs::metal_backend::adopt_textures(scene)?;
        }
        Ok(())
    }

    pub fn new(scene: &'a Scene) -> Result<Self> {
        Ok(Self {
            scene,
            #[cfg(target_os = "macos")]
            metal: lumen_rs::metal_backend::available()
                .map(|_| lumen_rs::metal_backend::MetalRenderer::new(scene))
                .transpose()?,
        })
    }

    pub fn trace(
        &mut self,
        camera: Camera,
        settings: RenderSettings,
        control: &RenderControl,
        on_tile: &mut dyn FnMut(TileUpdate),
    ) -> Result<RenderOutput> {
        #[cfg(target_os = "macos")]
        if let Some(metal) = &mut self.metal {
            return metal.render(camera, settings, control, true, on_tile);
        }
        // Tiles come from many threads there; the caller gets them on its own.
        let scene = self.scene;
        std::thread::scope(|threads| {
            let (sender, tiles) = std::sync::mpsc::channel();
            let work = threads.spawn(move || {
                let send = move |tile| drop(sender.send(tile));
                lumen_rs::progressive::cpu_with_camera(scene, camera, settings, control, send)
            });
            tiles.into_iter().for_each(on_tile);
            work.join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }

    /// Trace the light of a whole home for the images of someone who moves through it. Without
    /// it, these images show the home under a plain lamp. Returns false when cancelled.
    pub fn light(&mut self, floors: &[Floor], control: &RenderControl) -> Result<bool> {
        #[cfg(target_os = "macos")]
        if let Some(metal) = &mut self.metal
            && !metal.has_light_volume()
            && let Some(places) = Places::new(self.scene, floors)
        {
            return metal.light_volume(&places, control);
        }
        Ok(true)
    }

    /// Whether `glance` shows the light of the home.
    pub fn is_lit(&self) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(metal) = &self.metal {
            return metal.has_light_volume();
        }
        false
    }

    /// An image for someone who moves.
    pub fn glance(&mut self, camera: Camera, width: u32, height: u32) -> Result<Vec<Vec3>> {
        let control = RenderControl::default();
        #[cfg(target_os = "macos")]
        if let Some(metal) = &mut self.metal {
            if metal.has_light_volume() {
                return metal.walk_preview(camera, width, height);
            }
            let pixels = metal.preview(camera, width, height, &control)?;
            return Ok(pixels.unwrap_or_default());
        }
        let pixels = lumen_rs::navigation::preview_cpu(self.scene, camera, width, height, &control);
        Ok(pixels.unwrap_or_default())
    }
}
