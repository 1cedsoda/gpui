use std::sync::Arc;

#[cfg(feature = "wgpu")]
use anyhow::Context as _;
use anyhow::Result;
use gpui::{DevicePixels, GpuSpecs, PlatformAtlas, Scene, Size, WindowBackgroundAppearance};
use windows::Win32::Foundation::HWND;
#[cfg(feature = "wgpu")]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;

pub(crate) const WINDOWING_REQUIRES_RENDERER: &str =
    "Windows windowing requires the `d3d11` or the `wgpu` feature";

#[cfg(feature = "d3d11")]
pub(crate) use gpui_renderer_d3d11::D3D11Session as GraphicsSession;

#[cfg(not(feature = "d3d11"))]
#[derive(Clone)]
pub(crate) enum GraphicsSession {}

#[cfg(not(feature = "d3d11"))]
#[cfg_attr(feature = "wgpu", allow(dead_code, reason = "wgpu needs no session"))]
impl GraphicsSession {
    pub(crate) fn new(_disable_direct_composition: bool) -> Result<Self> {
        anyhow::bail!(WINDOWING_REQUIRES_RENDERER)
    }

    pub(crate) fn device_monitor(
        &self,
        _on_recovered: impl Fn(&Self) + Send + 'static,
    ) -> fn() -> Result<()> {
        match *self {}
    }

    fn uses_direct_composition(&self) -> bool {
        match *self {}
    }
}

/// Hidden Win32 tests use the real window procedure without creating a swap chain.
#[derive(Clone)]
pub(crate) enum WindowGraphics {
    #[cfg_attr(
        feature = "wgpu",
        allow(dead_code, reason = "wgpu draws when both are on")
    )]
    D3D11(GraphicsSession),
    /// The context is empty until the first window selects a GPU.
    #[cfg(feature = "wgpu")]
    Wgpu(gpui_renderer_wgpu::GpuContext),
    #[cfg(test)]
    Unrendered,
}

impl WindowGraphics {
    pub(crate) fn uses_direct_composition(&self) -> bool {
        match *self {
            Self::D3D11(ref session) => session.uses_direct_composition(),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(_) => false,
            #[cfg(test)]
            Self::Unrendered => false,
        }
    }

    pub(crate) fn create_renderer(&self, _hwnd: HWND) -> Result<GraphicsRenderer> {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref session) => {
                let params = crate::direct_write::system_font_rendering_params();
                Ok(GraphicsRenderer::D3D11(
                    session.create_renderer(_hwnd, params.into())?,
                ))
            }
            #[cfg(not(feature = "d3d11"))]
            Self::D3D11(ref session) => match *session {},
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref context) => Ok(GraphicsRenderer::Wgpu(WgpuWindowRenderer::new(
                context.clone(),
                _hwnd,
            )?)),
            #[cfg(test)]
            Self::Unrendered => Ok(GraphicsRenderer::Unrendered),
        }
    }
}

pub(crate) enum GraphicsRenderer {
    #[cfg(feature = "d3d11")]
    D3D11(gpui_renderer_d3d11::D3D11Renderer),
    #[cfg(feature = "wgpu")]
    Wgpu(WgpuWindowRenderer),
    #[cfg(test)]
    Unrendered,
}

/// The wgpu renderer of one window, recovering by itself from a lost device.
#[cfg(feature = "wgpu")]
pub(crate) struct WgpuWindowRenderer {
    renderer: gpui_renderer_wgpu::WgpuRenderer,
    window: RawWindow,
    needs_full_redraw: bool,
}

#[cfg(feature = "wgpu")]
#[derive(Clone, Copy, Debug)]
struct RawWindow(std::num::NonZeroIsize);

#[cfg(feature = "wgpu")]
impl raw_window_handle::HasWindowHandle for RawWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let mut handle = raw_window_handle::Win32WindowHandle::new(self.0);
        // Vulkan surfaces need the module too.
        // SAFETY: Querying the running executable's own handle has no preconditions.
        handle.hinstance = unsafe { GetModuleHandleW(None) }
            .ok()
            .and_then(|module| std::num::NonZeroIsize::new(module.0 as isize));
        // SAFETY: The window owns the renderer, which holds this handle, and drops it first.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle.into()) })
    }
}

#[cfg(feature = "wgpu")]
impl raw_window_handle::HasDisplayHandle for RawWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}

#[cfg(feature = "wgpu")]
impl WgpuWindowRenderer {
    fn new(context: gpui_renderer_wgpu::GpuContext, hwnd: HWND) -> Result<Self> {
        let window = RawWindow(
            std::num::NonZeroIsize::new(hwnd.0 as isize).context("the window has no handle")?,
        );
        let config = gpui_renderer_wgpu::WgpuSurfaceConfig {
            // The window resizes the renderer once it is placed.
            size: gpui::size(DevicePixels(1), DevicePixels(1)),
            transparent: false,
            preferred_present_mode: None,
        };
        let mut this = Self {
            renderer: gpui_renderer_wgpu::WgpuRenderer::new(context, &window, config, None)
                .context("Creating wgpu renderer")?,
            window,
            needs_full_redraw: false,
        };
        this.apply_font_params();
        Ok(this)
    }

    fn apply_font_params(&mut self) {
        let params = crate::direct_write::system_font_rendering_params();
        self.renderer.set_rendering_parameters(params.into());
        self.renderer.set_subpixel_layout(params.is_bgr);
    }

    fn draw(&mut self, scene: &Scene, background: WindowBackgroundAppearance) -> Result<()> {
        if self.renderer.device_lost() {
            // The scene refers to tiles of the lost atlas.
            self.needs_full_redraw = true;
            self.renderer
                .recover(&self.window)
                .context("Recovering the GPU device, retrying on the next frame")?;
            self.apply_font_params();
            return Ok(());
        }
        self.renderer
            .update_transparency(background != WindowBackgroundAppearance::Opaque);
        let drawn = self.renderer.draw(scene);
        self.needs_full_redraw |= !drawn | self.renderer.needs_redraw();
        Ok(())
    }
}

impl GraphicsRenderer {
    #[cfg(feature = "d3d11")]
    pub(crate) fn recover(&mut self, session: &GraphicsSession) -> Option<Result<()>> {
        match self {
            Self::D3D11(renderer) => Some(session.recover_renderer(renderer)),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(_) => None,
            #[cfg(test)]
            Self::Unrendered => None,
        }
    }

    pub(crate) fn mark_drawable(&mut self) {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref mut renderer) => renderer.mark_drawable(),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(_) => {}
            #[cfg(test)]
            Self::Unrendered => {}
        }
    }

    pub(crate) fn resize(&mut self, _size: Size<DevicePixels>) {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref mut renderer) => renderer.resize(_size),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref mut window) => window.renderer.update_drawable_size(_size),
            #[cfg(test)]
            Self::Unrendered => {}
        }
    }

    pub(crate) fn draw(
        &mut self,
        _scene: &Scene,
        _background: WindowBackgroundAppearance,
    ) -> Result<()> {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref mut renderer) => renderer.draw(_scene, _background),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref mut window) => window.draw(_scene, _background),
            #[cfg(test)]
            Self::Unrendered => Ok(()),
        }
    }

    /// Whether the last frame was not shown, so the next one must be rebuilt and presented even if
    /// nothing changed. Clears the flag.
    pub(crate) fn take_needs_full_redraw(&mut self) -> bool {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(_) => false,
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref mut window) => std::mem::take(&mut window.needs_full_redraw),
            #[cfg(test)]
            Self::Unrendered => false,
        }
    }

    pub(crate) fn supports_subpixel_rendering(&self) -> bool {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(_) => true,
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref window) => window.renderer.supports_dual_source_blending(),
            #[cfg(test)]
            Self::Unrendered => true,
        }
    }

    /// The device for embedders, `gpui_renderer_wgpu::WgpuEmbedding` with the wgpu renderer.
    pub(crate) fn device(&self) -> Option<Box<dyn std::any::Any>> {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(_) => None,
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref window) => Some(Box::new(window.renderer.embedding()?)),
            #[cfg(test)]
            Self::Unrendered => None,
        }
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn render_to_image(
        &mut self,
        _scene: &Scene,
        _background: WindowBackgroundAppearance,
    ) -> Result<gpui::BgraImage> {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref mut renderer) => renderer.render_to_image(_scene, _background),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(_) => anyhow::bail!("window capture requires the `d3d11` renderer"),
            #[cfg(test)]
            Self::Unrendered => anyhow::bail!("Cannot capture an unrendered test window"),
        }
    }

    pub(crate) fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref renderer) => renderer.sprite_atlas(),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref window) => window.renderer.sprite_atlas().clone(),
            #[cfg(test)]
            Self::Unrendered => Arc::new(gpui::HeadlessAtlas::default()),
        }
    }

    pub(crate) fn gpu_specs(&self) -> Option<GpuSpecs> {
        match *self {
            #[cfg(feature = "d3d11")]
            Self::D3D11(ref renderer) => gpui_util::ResultExt::log_err(renderer.gpu_specs()),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(ref window) => window.renderer.gpu_specs(),
            #[cfg(test)]
            Self::Unrendered => None,
        }
    }
}
