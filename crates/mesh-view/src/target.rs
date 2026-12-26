use crate::wgpu;
use thiserror::Error;

/// Colour and depth of one pane. The resolved colour is `Rgba8Unorm` holding sRGB-encoded values,
/// which is what `egui_wgpu::Renderer::register_native_texture` expects.
#[derive(Debug)]
pub struct ViewTarget {
    size: [u32; 2],
    color: wgpu::Texture,
    pub(crate) color_view: wgpu::TextureView,
    pub(crate) msaa_view: wgpu::TextureView,
    pub(crate) depth_view: wgpu::TextureView,
}

impl ViewTarget {
    pub const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
    pub const SAMPLES: u32 = 4;

    /// `size` in physical pixels, clamped to what the device allows.
    pub fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let max = device.limits().max_texture_dimension_2d;
        let size = size.map(|s| s.clamp(1, max));
        let make = |label, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let draw = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let read = draw | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let color = make("pane color", Self::COLOR, 1, read);
        let msaa = make("pane msaa", Self::COLOR, Self::SAMPLES, draw);
        let depth = make("pane depth", Self::DEPTH, Self::SAMPLES, draw);
        ViewTarget { size, color_view: view(&color), msaa_view: view(&msaa), depth_view: view(&depth), color }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    pub fn texture(&self) -> &wgpu::Texture {
        &self.color
    }
    pub fn view(&self) -> &wgpu::TextureView {
        &self.color_view
    }
}

#[derive(Debug, Error)]
pub enum ReadbackError {
    #[error("the GPU did not finish: {0}")]
    Poll(String),
    #[error("the buffer could not be mapped: {0}")]
    Map(String),
    #[error("cannot read back {0:?}")]
    Format(wgpu::TextureFormat),
}

/// Blocking copy of a 4-byte-per-pixel texture as tightly packed RGBA rows. For screenshots and
/// tests, never for interaction.
pub fn read_rgba(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Result<Vec<u8>, ReadbackError> {
    let swap = match texture.format() {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => false,
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => true,
        other => return Err(ReadbackError::Format(other)),
    };
    let row = texture.width() * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(padded) * u64::from(texture.height()),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
        },
        texture.size(),
    );
    let submission = queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| drop(tx.send(r)));
    let wait = wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(20)) };
    device.poll(wait).map_err(|e| ReadbackError::Poll(e.to_string()))?;
    match rx.try_recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(ReadbackError::Map(e.to_string())),
        Err(e) => return Err(ReadbackError::Map(e.to_string())),
    }
    let data = buffer.slice(..).get_mapped_range().map_err(|e| ReadbackError::Map(e.to_string()))?;
    let mut out = Vec::with_capacity(row as usize * texture.height() as usize);
    for line in data.chunks_exact(padded as usize) {
        out.extend_from_slice(&line[..row as usize]);
    }
    if swap {
        for p in out.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
    }
    Ok(out)
}
