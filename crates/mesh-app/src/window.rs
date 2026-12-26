use crate::driver::{Driver, InputFrame, Step, status};
use crate::gpu::adapter_name;
use crate::{Args, Incoming, Settings, image_out, window_setup};
use egui::{ColorImage, Context, Event, RawInput, Ui, ViewportBuilder, ViewportCommand};
use egui_wgpu::RenderState;
use mesh_control::{ControlError, Response, ScreenshotParams};
use mesh_scene::CommandCall;
use mesh_ui::{AppRequest, Shell};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

type Answer = Result<Value, ControlError>;

/// A request that takes several frames.
struct Job {
    id: Value,
    reply: Sender<Response>,
    work: Work,
}

enum Work {
    Frames { frames: VecDeque<InputFrame>, answer: Option<Answer>, settle: u32 },
    Screenshot { params: ScreenshotParams, image: Receiver<Arc<ColorImage>>, since: Instant },
}

/// The eframe application. One control request is worked on at a time.
pub struct WindowApp {
    shell: Shell,
    gpu: RenderState,
    driver: Driver,
    requests: Option<Receiver<Incoming>>,
    job: Option<Job>,
    last_input: Instant,
    settings: Settings,
    title: String,
    /// Unsaved changes have been dealt with. The window closes as soon as no request waits for an answer.
    leaving: bool,
}

impl WindowApp {
    /// `None` without a wgpu renderer.
    pub fn new(cc: &eframe::CreationContext<'_>, shell: Shell, requests: Option<Receiver<Incoming>>) -> Option<Self> {
        let gpu = cc.wgpu_render_state.clone()?;
        Some(WindowApp {
            shell,
            driver: Driver::new("windowed", adapter_name(&gpu)),
            gpu,
            requests,
            job: None,
            last_input: Instant::now(),
            settings: Settings::default(),
            title: String::new(),
            leaving: false,
        })
    }

    pub fn shell(&self) -> &Shell {
        &self.shell
    }

    fn accept(&mut self, ctx: &Context) {
        while self.job.is_none() && !self.leaving {
            let (client, request, reply) = match self.requests.as_ref().map(Receiver::try_recv) {
                Some(Ok(Incoming::Request { client, request, reply })) => (client, request, reply),
                Some(Ok(Incoming::Left(client))) => {
                    self.driver.left(&mut self.shell, client);
                    ctx.request_repaint();
                    continue;
                }
                Some(Err(_)) | None => return,
            };
            let now = |a: Answer| drop(reply.send(Response::new(request.id.clone(), a)));
            let work = match self.driver.start(&mut self.shell, ctx, client, request.method) {
                Step::Answer(a) => {
                    now(a);
                    continue;
                }
                Step::Resize(_) => {
                    now(Err(ControlError::new("unsupported", "the window is sized by its user; use --headless")));
                    continue;
                }
                Step::Shutdown => {
                    now(Ok(json!({})));
                    self.leaving = true;
                    ctx.request_repaint();
                    return;
                }
                Step::Frames { frames, answer } => Work::Frames { frames: frames.into(), answer, settle: 3 },
                Step::Screenshot(params) => {
                    let (tx, image) = channel();
                    let again = ctx.clone();
                    ctx.request_screenshot(move |i| {
                        let _ = tx.send(i);
                        again.request_repaint();
                    });
                    Work::Screenshot { params, image, since: Instant::now() }
                }
            };
            self.job = Some(Job { id: request.id, reply, work });
            ctx.request_repaint();
        }
    }

    /// Answers the current job when it is complete.
    fn advance(&mut self, ctx: &Context) {
        let Some(job) = &mut self.job else { return };
        let answer = match &mut job.work {
            Work::Frames { frames, answer, settle } => {
                ctx.request_repaint();
                if !frames.is_empty() {
                    return;
                }
                if *settle > 0 {
                    *settle -= 1;
                    return;
                }
                answer.take().unwrap_or_else(|| status(&self.shell, ctx))
            }
            Work::Screenshot { params, image, since } => match image.try_recv() {
                Ok(i) => {
                    let pixels = i.pixels().iter().flat_map(|p| p.to_array()).collect();
                    let [w, h] = i.resolution().map(|v| v as u32);
                    image::RgbaImage::from_raw(w, h, pixels)
                        .ok_or_else(|| ControlError::new("internal", "wrong image size"))
                        .and_then(|i| image_out::deliver(ctx, i, params))
                }
                // A hidden window is never painted.
                Err(_) if since.elapsed() > Duration::from_secs(10) => {
                    Err(ControlError::new("not_visible", "the window was not painted"))
                }
                Err(_) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
            },
        };
        if let Some(job) = self.job.take() {
            let _ = job.reply.send(Response::new(job.id, answer));
            ctx.request_repaint();
        }
    }
}

impl eframe::App for WindowApp {
    /// Scripted input arrives like real input. The real pointer and keyboard are ignored for as
    /// long as a scripted gesture runs.
    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut RawInput) {
        // The window may well be in the background while a script drives it. The interface drops held
        // keys when it loses the focus, so it keeps it for the whole gesture.
        raw.focused |= self.driver.holds_keys();
        let Some(Job { work: Work::Frames { frames, .. }, .. }) = &mut self.job else { return };
        raw.focused = true;
        let Some(next) = frames.front() else { return };
        raw.events.retain(|e| matches!(e, Event::WindowFocused(_)));
        let wait = Duration::from_secs_f64(next.seconds);
        let passed = self.last_input.elapsed();
        if passed < wait {
            ctx.request_repaint_after(wait - passed);
        } else if let Some(f) = frames.pop_front() {
            raw.events.extend(f.events);
            self.last_input = Instant::now();
        }
    }

    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.leaving {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.shell.dispatch(&CommandCall::new("file.quit")).ok();
        }
        self.settings.observe(ctx);
        // One frame after the last answer, so that it still reaches the client.
        if self.leaving && self.job.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.advance(ctx);
        self.accept(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.shell.ui(ui, &self.gpu);
        let ctx = ui.ctx();
        for r in self.shell.take_requests() {
            match r {
                AppRequest::Quit => {
                    self.leaving = true;
                    ctx.request_repaint();
                }
            }
        }
        let title = self.shell.title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn on_exit(&mut self) {
        if let Err(e) = self.settings.save(&self.shell) {
            eprintln!("i7mesh: settings were not saved: {e}");
        }
    }
}

/// Opens the window and runs until it closes. A size on the command line comes before the one in the
/// settings.
pub fn run_window(args: &Args, shell: Shell, settings: Settings) -> Result<(), String> {
    let place = settings.window.filter(|_| args.size.is_none());
    let size = args.size.or(place.map(|p| p.size)).unwrap_or(Args::DEFAULT_SIZE);
    let mut options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("i7mesh")
            .with_app_id("i7mesh")
            .with_inner_size(size)
            .with_min_inner_size([640.0, 400.0])
            .with_maximized(place.is_some_and(|p| p.maximized)),
        renderer: eframe::Renderer::Wgpu,
        ..eframe::NativeOptions::default()
    };
    window_setup(&mut options.wgpu_options, args.adapter);
    let control = args.control.clone();
    let start = move |cc: &eframe::CreationContext<'_>| {
        let ctx = cc.egui_ctx.clone();
        let requests = control.map(|a| crate::serve(&a, move || ctx.request_repaint())).transpose()?;
        let app = WindowApp::new(cc, shell, requests).ok_or("the wgpu renderer is not available")?;
        Ok(Box::new(WindowApp { settings, ..app }) as Box<dyn eframe::App>)
    };
    eframe::run_native("i7mesh", options, Box::new(start)).map_err(|e| e.to_string())
}
