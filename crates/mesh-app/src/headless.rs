use crate::driver::{Driver, InputFrame, Step, status};
use crate::gpu::adapter_name;
use crate::{Adapter, ClientId, GpuError, Incoming, headless_state, image_out};
use egui::{Context, FullOutput, Pos2, RawInput, Rect, Vec2, ViewportId};
use egui_wgpu::wgpu;
use egui_wgpu::{RenderState, ScreenDescriptor};
use image::RgbaImage;
use mesh_control::{ControlError, Method, ResizeParams, Response};
use mesh_ui::{AppRequest, Shell};
use serde_json::{Value, json};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Frames after which the interface counts as at rest even if it keeps asking for more.
const SETTLE_LIMIT: usize = 12;

/// The program without a window. Time passes only when frames are run, so a sequence of requests
/// always gives the same result.
pub struct Headless {
    ctx: Context,
    gpu: RenderState,
    shell: Shell,
    driver: Driver,
    size: Vec2,
    scale: f32,
    time: f64,
    last: FullOutput,
    done: bool,
}

impl Headless {
    pub fn new(size: [f32; 2], scale: f32, adapter: Adapter) -> Result<Self, GpuError> {
        let gpu = headless_state(adapter)?;
        let ctx = Context::default();
        ctx.set_embed_viewports(true);
        let mut h = Headless {
            driver: Driver::new("headless", adapter_name(&gpu)),
            ctx,
            gpu,
            shell: Shell::default(),
            size: size.into(),
            scale,
            time: 0.0,
            last: FullOutput::default(),
            done: false,
        };
        h.settle();
        Ok(h)
    }

    pub fn shell(&self) -> &Shell {
        &self.shell
    }
    pub fn shell_mut(&mut self) -> &mut Shell {
        &mut self.shell
    }

    /// Runs one frame. True when the interface wants another one right away.
    fn frame(&mut self, f: InputFrame) -> bool {
        self.time += f.seconds;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            max_texture_side: Some(self.gpu.device.limits().max_texture_dimension_2d as usize),
            time: Some(self.time),
            events: f.events,
            focused: true,
            ..RawInput::default()
        };
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.native_pixels_per_point = Some(self.scale);
        }
        let mut out = self.ctx.run_ui(input, |ui| self.shell.ui(ui, &self.gpu));
        let mut renderer = self.gpu.renderer.write();
        for (id, images) in out.textures_delta.set.drain() {
            for image in images {
                renderer.update_texture(&self.gpu.device, &self.gpu.queue, id, &image);
            }
        }
        for id in out.textures_delta.free.drain() {
            renderer.free_texture(&id);
        }
        drop(renderer);
        self.done |= self.shell.take_requests().contains(&AppRequest::Quit);
        let again = out.viewport_output.get(&ViewportId::ROOT).is_some_and(|v| v.repaint_delay == Duration::ZERO);
        self.last = out;
        again
    }

    fn settle(&mut self) {
        // Two at least: widgets are placed with the sizes measured in the frame before.
        for i in 0..SETTLE_LIMIT {
            let again = self.frame(InputFrame { events: Vec::new(), seconds: 1.0 / 60.0 });
            if i > 0 && !again {
                break;
            }
        }
    }

    /// Answers one request of a client in the same process.
    pub fn call(&mut self, method: Method) -> Result<Value, ControlError> {
        self.call_from(0, method)
    }

    fn call_from(&mut self, client: ClientId, method: Method) -> Result<Value, ControlError> {
        match self.driver.start(&mut self.shell, &self.ctx, client, method) {
            Step::Answer(a) => a,
            Step::Frames { frames, answer } => {
                for f in frames {
                    self.frame(f);
                }
                self.settle();
                answer.unwrap_or_else(|| status(&self.shell, &self.ctx))
            }
            Step::Resize(ResizeParams { width, height, pixels_per_point }) => {
                let scale = pixels_per_point.unwrap_or(self.scale);
                let max = self.gpu.device.limits().max_texture_dimension_2d as f32;
                if ![width, height].iter().all(|v| (64.0..=max / scale).contains(v)) || !(0.5..=4.0).contains(&scale) {
                    return Err(ControlError::new("bad_params", "the size or scale is out of range"));
                }
                self.size = Vec2::new(width, height);
                self.scale = scale;
                self.settle();
                Ok(json!({}))
            }
            Step::Screenshot(p) => {
                let image = self.image()?;
                image_out::deliver(&self.ctx, image, &p)
            }
            Step::Shutdown => {
                self.done = true;
                Ok(json!({}))
            }
        }
    }

    /// The window as a user would see it, in physical pixels.
    pub fn image(&self) -> Result<RgbaImage, ControlError> {
        let internal = |e: String| ControlError::new("internal", e);
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        let ppp = self.ctx.pixels_per_point();
        let size = [self.size.x * ppp, self.size.y * ppp].map(|v| v.round().max(1.0) as u32);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.gpu.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let screen = ScreenDescriptor { size_in_pixels: size, pixels_per_point: ppp };
        let jobs = self.ctx.tessellate(self.last.shapes.clone(), ppp);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut renderer = self.gpu.renderer.write();
        let mut buffers = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("window"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, &jobs, &screen);
        }
        drop(renderer);
        buffers.push(encoder.finish());
        queue.submit(buffers);
        let data = mesh_view::read_rgba(device, queue, &target).map_err(|e| internal(e.to_string()))?;
        RgbaImage::from_raw(size[0], size[1], data).ok_or_else(|| internal("wrong image size".into()))
    }

    /// Answers requests until `shutdown`, File > Quit, or the end of the input.
    pub fn serve(&mut self, requests: &Receiver<Incoming>) {
        while !self.done {
            match requests.recv() {
                Ok(Incoming::Request { client, request, reply }) => {
                    let result = self.call_from(client, request.method);
                    // A client that has gone away does not need the answer.
                    let _ = reply.send(Response::new(request.id, result));
                }
                Ok(Incoming::Left(client)) => {
                    self.driver.left(&mut self.shell, client);
                    self.settle();
                }
                Err(_) => break,
            }
        }
    }
}
