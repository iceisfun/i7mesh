use crate::driver::{Driver, InputFrame, PATIENCE, Reply, Step};
use crate::gpu::{Alarm, adapter_name};
use crate::{Args, Incoming, Settings, image_out, watch, window_setup};
use egui::{ColorImage, Context, Event, RawInput, Ui, ViewportBuilder, ViewportCommand};
use egui_wgpu::RenderState;
use mesh_control::{ControlError, Response, ScreenshotParams};
use mesh_scene::CommandCall;
use mesh_ui::{AppRequest, Shell};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

type Answer = Result<Value, ControlError>;

/// A request that takes several frames.
struct Job {
    id: Value,
    reply: Sender<Response>,
    work: Work,
}

enum Work {
    /// `until` is when to give up what is being computed.
    Frames {
        frames: VecDeque<InputFrame>,
        reply: Option<Reply>,
        wait: bool,
        until: Instant,
        settle: u32,
    },
    Screenshot {
        params: ScreenshotParams,
        image: Receiver<Arc<ColorImage>>,
        since: Instant,
    },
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
    /// When to see whether the settings changed.
    check: Option<Instant>,
    /// The window may still be larger than the screen.
    unfitted: bool,
    title: String,
    /// Unsaved changes have been dealt with. The window closes as soon as no request waits for an answer.
    leaving: bool,
    /// Start again after that.
    restart: bool,
    end: Arc<Mutex<End>>,
    alarm: Alarm,
    /// Graphics errors so far.
    errors: usize,
    /// The revision that was last described for the log.
    described: u64,
    /// See [`watch::fail_on_purpose`].
    fail: Option<(String, Instant)>,
}

/// How the window came to its end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum End {
    #[default]
    Quit,
    /// To be started again, with the file that was open.
    Restart { file: Option<PathBuf> },
}

impl WindowApp {
    /// `None` without a wgpu renderer.
    pub fn new(cc: &eframe::CreationContext<'_>, shell: Shell, requests: Option<Receiver<Incoming>>) -> Option<Self> {
        let gpu = cc.wgpu_render_state.clone()?;
        let (alarm, ctx) = (Alarm::default(), cc.egui_ctx.clone());
        alarm.listen(&gpu.device, move || ctx.request_repaint());
        Some(WindowApp {
            shell,
            driver: Driver::new("windowed", adapter_name(&gpu)),
            gpu,
            requests,
            job: None,
            last_input: Instant::now(),
            settings: Settings::default(),
            check: None,
            unfitted: false,
            title: String::new(),
            leaving: false,
            restart: false,
            end: Arc::default(),
            alarm,
            errors: 0,
            described: 0,
            fail: None,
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
                Step::Frames { frames, reply, wait } => {
                    let until = Instant::now() + PATIENCE;
                    Work::Frames { frames: frames.into(), reply: Some(reply), wait, until, settle: 3 }
                }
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

    /// Makes a first window that is larger than the screen, or as large, fill it instead. Its edges would
    /// be out of reach: the size does not count the frame, nor bars that belong to the desktop.
    fn fit(&mut self, ctx: &Context) {
        let zoom = ctx.zoom_factor();
        let (screen, inner) = ctx.input(|i| (i.viewport().monitor_size, i.viewport().inner_rect.map(|r| r.size())));
        let (Some(screen), Some(inner)) = (screen, inner) else { return };
        self.unfitted = false;
        if let Some(size) = fitted((inner * zoom).into(), (screen * zoom).into()) {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(egui::Vec2::from(size) / zoom));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }

    /// Writes the settings soon after a change, so that a crash does not lose them.
    fn keep_settings(&mut self, ctx: &Context) {
        const WAIT: Duration = Duration::from_secs(1);
        if self.check.is_none() && (self.job.is_some() || ctx.input(|i| !i.events.is_empty())) {
            self.check = Some(Instant::now() + WAIT);
        }
        let Some(at) = self.check else { return };
        let left = at.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        self.check = None;
        match self.settings.save(&self.shell) {
            Ok(None) => {}
            Ok(Some(notice)) => self.shell.warn(notice),
            Err(e) => self.shell.warn(format!("The settings were not saved: {e}")),
        }
    }

    /// Reacts to what the graphics device and the system report.
    fn heed(&mut self, ctx: &Context) {
        let engine = self.shell.engine();
        if self.described != engine.revision() {
            self.described = engine.revision();
            let doc = engine.document();
            let faces: usize = doc.shapes().map(|s| s.mesh.faces().len()).sum();
            let step = engine.last_step().map_or("nothing done yet", |(label, _)| label);
            let name = adapter_name(&self.gpu);
            watch::doing(format!("last step: {step}; {} objects, {faces} faces; {name}", doc.node_count()));
        }
        if self.fail.as_ref().is_some_and(|(_, at)| Instant::now() >= *at)
            && let Some((how, _)) = self.fail.take()
        {
            self.fail_now(&how);
        } else if let Some((_, at)) = &self.fail {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
        let trouble = self.alarm.take();
        for e in trouble.errors {
            self.errors += 1;
            // A broken state can report the same thing in every frame.
            if self.errors <= 20 {
                watch::log_failure(&format!("graphics error: {e}"));
                self.shell.warn(format!("The graphics device reports an error: {}", e.lines().next().unwrap_or_default()));
            }
        }
        if let Some(why) = trouble.lost {
            watch::log_failure(&format!("the graphics device was lost: {why}"));
            self.leave_at_once(watch::DEVICE_LOST);
        }
        if trouble.alone {
            self.leave_at_once(0);
        }
    }

    /// Ends the process with nothing but the work saved: a lost device can hold up everything else.
    fn leave_at_once(&mut self, code: u8) {
        match self.shell.rescue() {
            Ok(true) => watch::log("a recovery copy was written"),
            Ok(false) => {}
            Err(e) => watch::log(&format!("no recovery copy could be written: {e}")),
        }
        if self.settings.save(&self.shell).is_err() {
            watch::log("the settings were not saved");
        }
        std::process::exit(code.into());
    }

    fn fail_now(&self, how: &str) {
        #[expect(unconditional_recursion, reason = "it is there to run out of stack")]
        fn deeper(n: u64) -> u64 {
            std::hint::black_box([n; 1000])[0] + deeper(n + 1)
        }
        match how {
            "panic" => panic!("on purpose"),
            "abort" => std::process::abort(),
            "stack" => drop(std::hint::black_box(deeper(0))),
            "memory" => {
                // More than there can be.
                std::alloc::handle_alloc_error(std::alloc::Layout::new::<[u64; 1 << 20]>());
            }
            "graphics" => self.alarm.change(|t| t.lost = Some("on purpose".into())),
            _ => {}
        }
    }

    /// Does what the interface asks of its window.
    fn obey(&mut self, ctx: &Context) {
        for r in self.shell.take_requests() {
            match r {
                AppRequest::Quit => {
                    self.leaving = true;
                    ctx.request_repaint();
                }
                AppRequest::Restart => {
                    (self.leaving, self.restart) = (true, true);
                    ctx.request_repaint();
                }
                AppRequest::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            }
        }
    }

    /// Answers the current job when it is complete.
    fn advance(&mut self, ctx: &Context) {
        let Some(job) = &mut self.job else { return };
        let answer = match &mut job.work {
            Work::Frames { frames, reply, wait, until, settle } => {
                // Escape still works, and stops what is being computed.
                let open = reply.as_ref().is_some_and(|r| r.is_open(&self.shell));
                let late = Instant::now() >= *until;
                if frames.is_empty() && late {
                    self.shell.give_up_work();
                } else if frames.is_empty() && (open || *wait && self.shell.is_working()) {
                    // What it shows has to settle as well.
                    *settle = 3;
                    ctx.request_repaint_after(Duration::from_millis(15));
                    return;
                }
                ctx.request_repaint();
                if !frames.is_empty() {
                    return;
                }
                if *settle > 0 {
                    *settle -= 1;
                    return;
                }
                reply.take().unwrap_or(Reply::Status).give(&mut self.shell, ctx)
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
        // Here as well as when drawing, as below.
        self.shell.poll_work(ctx);
        self.heed(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.leaving {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.shell.dispatch(&CommandCall::new("file.quit")).ok();
        }
        self.settings.observe(ctx);
        if self.unfitted {
            self.fit(ctx);
        }
        self.keep_settings(ctx);
        // One frame after the last answer, so that it still reaches the client.
        if self.leaving && self.job.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.advance(ctx);
        self.accept(ctx);
        // Here as well as after drawing: a window that is covered completely is not drawn.
        self.obey(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.shell.ui(ui, &self.gpu);
        let ctx = ui.ctx();
        self.obey(ctx);
        let title = self.shell.title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn on_exit(&mut self) {
        match self.settings.save(&self.shell) {
            Ok(None) => {}
            Ok(Some(notice)) => eprintln!("i7mesh: {notice}"),
            Err(e) => eprintln!("i7mesh: settings were not saved: {e}"),
        }
        self.shell.end_recovery();
        self.shell.end_updates();
        if self.restart {
            let file = self.shell.file().map(Path::to_owned);
            *self.end.lock().unwrap_or_else(PoisonError::into_inner) = End::Restart { file };
        }
    }
}

/// The size for a window that would not fit on a screen with room for a frame and a task bar.
fn fitted(size: [f32; 2], screen: [f32; 2]) -> Option<[f32; 2]> {
    let room = [screen[0] * 0.97, screen[1] * 0.9];
    let fits = size[0] <= room[0] && size[1] <= room[1];
    (!fits && screen[0] > 0.0).then(|| [size[0].min(room[0]).floor(), size[1].min(room[1]).floor()])
}

/// Opens the window and runs until it closes. A size on the command line comes before the one in the
/// settings.
pub fn run_window(args: &Args, shell: Shell, settings: Settings) -> Result<End, String> {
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
    // A size that was asked for is the person's business, and a maximized window fits.
    let unfitted = args.size.is_none() && place.is_none_or(|p| !p.maximized);
    let end = Arc::<Mutex<End>>::default();
    let told = end.clone();
    let start = move |cc: &eframe::CreationContext<'_>| {
        let ctx = cc.egui_ctx.clone();
        let requests = control.map(|a| crate::serve(&a, move || ctx.request_repaint())).transpose()?;
        let app = WindowApp::new(cc, shell, requests).ok_or("the wgpu renderer is not available")?;
        let (alarm, ctx) = (app.alarm.clone(), cc.egui_ctx.clone());
        watch::when_alone(move || {
            alarm.change(|t| t.alone = true);
            ctx.request_repaint();
        });
        let fail = watch::fail_on_purpose().map(|(how, wait)| (how, Instant::now() + wait));
        Ok(Box::new(WindowApp { settings, unfitted, fail, end: told, ..app }) as Box<dyn eframe::App>)
    };
    eframe::run_native("i7mesh", options, Box::new(start)).map_err(|e| e.to_string())?;
    let end = end.lock().unwrap_or_else(PoisonError::into_inner).clone();
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_gets_no_larger_than_the_screen() {
        assert_eq!(fitted([1600.0, 1000.0], [2560.0, 1440.0]), None);
        assert_eq!(fitted([1600.0, 1000.0], [1024.0, 768.0]), Some([993.0, 691.0]));
        assert_eq!(fitted([1024.0, 768.0], [1024.0, 768.0]), Some([993.0, 691.0]), "a frame needs room as well");
        assert_eq!(fitted([800.0, 1000.0], [1920.0, 1080.0]), Some([800.0, 972.0]));
        assert_eq!(fitted([800.0, 600.0], [0.0, 0.0]), None);
    }
}
