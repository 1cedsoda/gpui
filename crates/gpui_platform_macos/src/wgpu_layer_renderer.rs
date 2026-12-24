//! GPUI's wgpu renderer behind the interface of `gpui_renderer_metal`: it draws into a
//! `CAMetalLayer` that the window's view hosts.
//!
//! Embedders get the window's wgpu device ([`WgpuEmbedding`]) and can show textures they drew on
//! it. In exchange, CoreVideo image buffers and native views are not composited; those need the
//! `metal` renderer.

use anyhow::Result;
use gpui::{DevicePixels, Scene, Size, size};
use gpui_renderer_wgpu::{
    GpuContext, RenderingParameters, WgpuAtlas, WgpuEmbedding, WgpuRenderer, WgpuSurfaceConfig,
    wgpu,
};
use objc2::rc::Retained;
use objc2_quartz_core::{CAAutoresizingMask, CAMetalLayer};
use std::{ffi::c_void, ptr::NonNull, sync::Arc};

pub(crate) type Context = GpuContext;

pub(crate) fn new_renderer(
    context: Context,
    transparent: bool,
    use_display_p3: bool,
) -> Result<Renderer> {
    let layer = CAMetalLayer::new();
    layer.setNeedsDisplayOnBoundsChange(true);
    layer.setAutoresizingMask(
        CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
    );
    let config = WgpuSurfaceConfig {
        // The window reports its drawable size once the view exists.
        size: size(DevicePixels(1), DevicePixels(1)),
        transparent,
        preferred_present_mode: None,
    };
    // SAFETY: `Renderer` retains the layer and drops it after the wgpu renderer.
    let renderer =
        unsafe { WgpuRenderer::new_for_metal_layer(context, layer_pointer(&layer), config)? };
    let mut renderer = Renderer {
        renderer,
        layer,
        use_display_p3,
        needs_full_redraw: false,
    };
    renderer.apply_settings();
    Ok(renderer)
}

fn layer_pointer(layer: &Retained<CAMetalLayer>) -> NonNull<c_void> {
    NonNull::from(&**layer).cast()
}

pub(crate) struct Renderer {
    // Declared before `layer`, which its surface borrows.
    renderer: WgpuRenderer,
    layer: Retained<CAMetalLayer>,
    use_display_p3: bool,
    needs_full_redraw: bool,
}

impl Renderer {
    /// Settings that a new device does not inherit.
    fn apply_settings(&mut self) {
        // Core Text rasterizes for direct blending, as the Metal renderer does.
        self.renderer
            .set_rendering_parameters(RenderingParameters::UNADJUSTED);
        if self.use_display_p3
            && let Err(error) = self
                .renderer
                .set_color_space(wgpu::SurfaceColorSpace::DisplayP3)
        {
            log::error!("unable to use the Display P3 color space: {error:#}");
        }
    }

    pub(crate) fn layer(&self) -> Option<&CAMetalLayer> {
        Some(&self.layer)
    }

    pub(crate) fn layer_ptr(&self) -> *mut CAMetalLayer {
        Retained::as_ptr(&self.layer).cast_mut()
    }

    pub(crate) fn sprite_atlas(&self) -> &Arc<WgpuAtlas> {
        self.renderer.sprite_atlas()
    }

    pub(crate) fn embedding(&self) -> Option<WgpuEmbedding> {
        self.renderer.embedding()
    }

    pub(crate) fn gpu_specs(&self) -> Option<gpui::GpuSpecs> {
        self.renderer.gpu_specs()
    }

    pub(crate) fn presents_with_transaction(&self) -> bool {
        self.layer.presentsWithTransaction()
    }

    pub(crate) fn set_presents_with_transaction(&mut self, presents_with_transaction: bool) {
        self.layer
            .setPresentsWithTransaction(presents_with_transaction);
    }

    pub(crate) fn update_drawable_size(&mut self, size: Size<DevicePixels>) {
        self.renderer.update_drawable_size(size);
    }

    pub(crate) fn update_transparency(&mut self, transparent: bool) {
        self.renderer.update_transparency(transparent);
    }

    pub(crate) fn destroy(&mut self) {
        self.renderer.destroy();
    }

    pub(crate) fn draw(&mut self, scene: &Scene) {
        if self.renderer.device_lost() {
            // SAFETY: As in `new_renderer`.
            let recovered = unsafe {
                self.renderer
                    .recover_for_metal_layer(layer_pointer(&self.layer))
            };
            match recovered {
                Ok(()) => self.apply_settings(),
                Err(error) => log::warn!("GPU recovery failed, retrying: {error:#}"),
            }
            // The scene refers to tiles of the lost atlas.
            self.needs_full_redraw = true;
            return;
        }
        // An occluded window has no drawable; its frame is drawn when it is visible again.
        let drawn = self.renderer.draw(scene);
        self.needs_full_redraw |= !drawn | self.renderer.needs_redraw();
    }

    /// Whether the last frame was not shown, so the next one must be rebuilt and presented even if
    /// nothing changed. Clears the flag.
    pub(crate) fn take_needs_full_redraw(&mut self) -> bool {
        std::mem::take(&mut self.needs_full_redraw)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn render_to_image(&mut self, _scene: &Scene) -> Result<gpui::BgraImage> {
        anyhow::bail!("window capture requires the `metal` renderer")
    }
}
