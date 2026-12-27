use crate::driver::{Driver, InputFrame, PATIENCE, Reply, Step};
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
use std::time::{Duration, Instant};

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
    asked: Vec<AppRequest>,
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
            asked: Vec::new(),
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

    /// What the interface has asked of its host so far. Without a desktop there is no browser to open.
    pub fn asked(&self) -> &[AppRequest] {
        &self.asked
    }

    /// Runs one frame. True when the interface wants another one right away.
    fn frame(&mut self, f: InputFrame) -> bool {
        self.time += f.seconds;
        let mut input = RawInput {
            // In points of the interface, which has a scale of its own.
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size / self.ctx.zoom_factor())),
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
        // Its thread runs by the clock on the wall.
        self.shell.finish_recovery_copy();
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
        // A window is held back by the screen. Without one, frames can be made faster than a slow device
        // draws them, and their buffers pile up until there is no memory left. A failure shows at the
        // next use of the device.
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let requests = self.shell.take_requests();
        self.done |= requests.iter().any(|r| matches!(r, AppRequest::Quit | AppRequest::Restart));
        self.asked.extend(requests);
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

    /// Waits until the reply is known, and with `all` until nothing is being computed.
    fn finish_work(&mut self, reply: &Reply, all: bool) {
        let end = Instant::now() + PATIENCE;
        // The interface may want something else when it has seen the result.
        while (reply.is_open(&self.shell) || all && self.shell.is_working()) && Instant::now() < end {
            self.shell.finish_work(end.saturating_duration_since(Instant::now()));
            self.settle();
        }
    }

    /// Answers one request of a client in the same process.
    pub fn call(&mut self, method: Method) -> Result<Value, ControlError> {
        self.call_from(0, method)
    }

    fn call_from(&mut self, client: ClientId, method: Method) -> Result<Value, ControlError> {
        // Without a request there are no frames in which something that nobody waited for could end.
        if self.shell.poll_work(&self.ctx) {
            self.settle();
        }
        match self.driver.start(&mut self.shell, &self.ctx, client, method) {
            Step::Answer(a) => a,
            Step::Frames { frames, reply, wait } => {
                for f in frames {
                    self.frame(f);
                }
                self.settle();
                self.finish_work(&reply, wait);
                reply.give(&mut self.shell, &self.ctx)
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
        let size = [self.size.x * self.scale, self.size.y * self.scale].map(|v| v.round().max(1.0) as u32);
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

    /// Answers requests until `shutdown`, File > Quit, or the end of the input. `after` runs before each
    /// answer goes out.
    pub fn serve(&mut self, requests: &Receiver<Incoming>, mut after: impl FnMut(&mut Shell)) {
        while !self.done {
            match requests.recv() {
                Ok(Incoming::Request { client, request, reply }) => {
                    let result = self.call_from(client, request.method);
                    after(&mut self.shell);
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

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton};
    use mesh_control::Request;

    fn call(app: &mut Headless, method: &str, params: Value) -> Value {
        let line = json!({"id": 1, "method": method, "params": params}).to_string();
        app.call(Request::parse(&line).unwrap().method).unwrap()
    }

    /// Quick clicks with a hand that is not quite still. Over the protocol there is a pause before
    /// every click.
    fn clicks(app: &mut Headless, places: &[Pos2]) -> usize {
        app.frame(InputFrame { events: vec![Event::PointerMoved(places[0])], seconds: 1.0 });
        for pos in places {
            for pressed in [true, false] {
                let press =
                    Event::PointerButton { pos: *pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
                // The hand moves a little while the button is down.
                let events = vec![Event::PointerMoved(*pos), press, Event::PointerMoved(*pos + Vec2::new(1.5, 1.0))];
                app.frame(InputFrame { events, seconds: 0.03 });
            }
        }
        app.settle();
        call(app, "selection.get", json!({}))["components"].as_array().unwrap().len()
    }

    #[test]
    fn quick_clicks_of_an_unsteady_hand() {
        for tool in ["tool.select", "tool.move", "tool.rotate", "tool.scale"] {
            let mut app = Headless::new([1400.0, 880.0], 1.0, Adapter::Auto).unwrap();
            let run = |app: &mut Headless, c: &str, p: Value| call(app, "command.run", json!({"command": c, "params": p}));
            run(&mut app, "create.plane", json!({"width": "60 mm", "depth": "60 mm", "sub_width": 6, "sub_depth": 6}));
            run(&mut app, "view.frame_all", json!({"all_panes": true}));
            run(&mut app, "select.mode", json!({"mode": "edge"}));
            run(&mut app, tool, json!({}));
            let before = call(&mut app, "mesh.get", json!({"node": "Plane1"}));
            // An edge inside the plane that runs along x: both ends in the middle column of vertices.
            let near = |p: &Value, x: f64, z: f64| {
                let at = |i: usize| p["position"][i].as_f64().unwrap();
                (at(0) - x).abs() < 1e-9 && (at(2) - z).abs() < 1e-9
            };
            let find = |x: f64| before["vertices"].as_array().unwrap().iter().find(|p| near(p, x, 0.01)).unwrap()["id"].clone();
            let (a, b) = (find(0.0), find(0.01));
            let of = |e: &&Value| e["vertices"].as_array().unwrap().iter().all(|v| *v == a || *v == b);
            let edge = before["edges"].as_array().unwrap().iter().find(of).unwrap()["id"].clone();
            let at = call(&mut app, "ui.locate", json!({"at": {"pane": "top", "node": "Plane1", "edge": edge}}));
            let at = Pos2::new(at["x"].as_f64().unwrap() as f32, at["y"].as_f64().unwrap() as f32);
            let beside = at + Vec2::new(2.0, 1.0);
            assert_eq!(clicks(&mut app, &[at]), 1, "{tool}");
            assert_eq!(clicks(&mut app, &[at, beside]), 6, "{tool}: on the selected edge, under its handles");
            assert_eq!(clicks(&mut app, &[at, beside, at]), 6, "{tool}: one click too many changes nothing");
            // Two quick clicks on two edges are two clicks.
            let next = at + Vec2::new(0.0, (at.y - call_y(&mut app, &before)).abs());
            assert_eq!(clicks(&mut app, &[at, next]), 1, "{tool}: elsewhere");
            assert_eq!(call(&mut app, "mesh.get", json!({"node": "Plane1"})), before, "{tool}: nothing moved");
        }
    }

    /// The height of the line of the plane next to the one that is clicked.
    fn call_y(app: &mut Headless, mesh: &Value) -> f32 {
        let on = |p: &&Value| p["position"][0].as_f64().unwrap().abs() < 1e-9 && p["position"][2].as_f64().unwrap().abs() < 1e-9;
        let v = mesh["vertices"].as_array().unwrap().iter().find(on).unwrap()["id"].clone();
        call(app, "ui.locate", json!({"at": {"pane": "top", "node": "Plane1", "vertex": v}}))["y"].as_f64().unwrap() as f32
    }
}
