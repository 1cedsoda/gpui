//! Drawing with GPUI's own wgpu device: embedders get the device and queue of a window's
//! renderer and hand GPUI textures they rendered on it, which GPUI composites without a copy.

use gpui::{DevicePixels, ExternalTexture, Size, Window};

/// The wgpu device of a window's renderer, for embedders that draw with their own pipelines.
///
/// Textures shown with [`external_texture`] must come from this device. After a device loss
/// GPUI recovers on a new device, so fetch the embedding for every frame with
/// [`WgpuEmbedding::of`] and recreate resources when [`WgpuEmbedding::device`] changes.
#[derive(Clone, Debug)]
pub struct WgpuEmbedding {
    /// The device GPUI renders with.
    pub device: wgpu::Device,
    /// The queue GPUI submits its frames on. Work submitted here before GPUI draws a frame is
    /// finished before that frame samples its textures.
    pub queue: wgpu::Queue,
    /// The adapter the device was created on.
    pub adapter_info: wgpu::AdapterInfo,
    /// The format GPUI draws its frame with. It holds sRGB-encoded colors without an sRGB
    /// conversion, so an external texture should hold sRGB-encoded colors too, for example in
    /// `Rgba8Unorm`; values are copied unchanged.
    pub target_format: wgpu::TextureFormat,
}

impl WgpuEmbedding {
    /// The embedding of `window`'s renderer; `None` when the window does not render with wgpu
    /// or its device is lost.
    pub fn of(window: &Window) -> Option<Self> {
        window
            .renderer_device()?
            .downcast::<Self>()
            .ok()
            .map(|embedding| *embedding)
    }
}

/// Wraps a texture view for [`Window::paint_external_texture`] or the `surface` element.
///
/// The view must be a 2D view of a texture created on the window's [`WgpuEmbedding::device`]
/// with `TextureUsages::TEXTURE_BINDING` and a filterable float format; GPUI samples it with
/// linear filtering stretched over the painted bounds, so a texture of the bounds' size in
/// device pixels is shown pixel for pixel.
pub fn external_texture(view: wgpu::TextureView, size: Size<DevicePixels>) -> ExternalTexture {
    ExternalTexture::new(view, size)
}
