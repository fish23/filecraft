//! Desktop host: winit event loop, egui-winit input, and two renderers (D-13, FC-UX-06):
//! glow (OpenGL / GLES) and a CPU rasterizer into a softbuffer surface. `Auto` tries GL and
//! falls back to the CPU; safe mode never touches GL.

use std::sync::Arc;
use std::time::Instant;

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId};

use crate::app::App;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Renderer {
    /// GL, falling back to CPU when GL cannot start.
    Auto,
    /// GL only; an error when it cannot start.
    Hw,
    /// CPU only (also what `--safe-mode` uses).
    Soft,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostOptions {
    pub renderer: Renderer,
    pub safe_mode: bool,
    /// Close after this many painted frames (smoke tests, benchmarks).
    pub exit_after_frames: Option<u64>,
    pub title: String,
}

impl Default for HostOptions {
    fn default() -> Self {
        HostOptions { renderer: Renderer::Auto, safe_mode: false, exit_after_frames: None, title: "FileCraft".into() }
    }
}

/// What actually ran; returned for logs and smoke tests.
#[derive(Clone, Debug, Default)]
pub struct HostReport {
    pub renderer: Option<&'static str>,
    pub fallback_reason: Option<String>,
    pub frames: u64,
}

enum Backend {
    Gl { win: fc_glhost::GlWindow, painter: egui_glow::Painter },
    Soft { window: Arc<Window>, surface: softbuffer::Surface<Arc<Window>, Arc<Window>>, render: EguiSoftwareRender },
}

impl Backend {
    fn window(&self) -> &Window {
        match self {
            Backend::Gl { win, .. } => win.window(),
            Backend::Soft { window, .. } => window,
        }
    }
}

#[derive(Debug)]
enum Wake {
    Engine,
    Repaint,
}

struct Host {
    app: App,
    opts: HostOptions,
    proxy: EventLoopProxy<Wake>,
    egui: egui::Context,
    state: Option<egui_winit::State>,
    backend: Option<Backend>,
    report: HostReport,
    error: Option<String>,
    /// Texture changes not yet applied by a renderer (kept across skipped frames).
    textures: egui::TexturesDelta,
}

fn attributes(title: &str) -> WindowAttributes {
    WindowAttributes::default().with_title(title).with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0))
}

impl Host {
    fn create_backend(&mut self, el: &ActiveEventLoop) -> Result<Backend, String> {
        let want_gl = !self.opts.safe_mode && self.opts.renderer != Renderer::Soft;
        if want_gl {
            match fc_glhost::GlWindow::new(el, attributes(&self.opts.title))
                .and_then(|(win, gl)| egui_glow::Painter::new(gl, "", None, true).map(|p| (win, p)).map_err(|e| format!("GL painter: {e}")))
            {
                Ok((win, painter)) => {
                    self.report.renderer = Some("gl");
                    return Ok(Backend::Gl { win, painter });
                }
                Err(e) if self.opts.renderer == Renderer::Hw => return Err(e),
                Err(e) => self.report.fallback_reason = Some(e),
            }
        }
        let window = Arc::new(el.create_window(attributes(&self.opts.title)).map_err(|e| format!("cannot create the window: {e}"))?);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| format!("softbuffer: {e}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| format!("softbuffer surface: {e}"))?;
        self.report.renderer = Some("soft");
        // softbuffer pixels are 0x00RRGGBB u32 = [B, G, R, 0] in memory on little endian.
        let render = EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(true);
        Ok(Backend::Soft { window, surface, render })
    }

    fn redraw(&mut self, el: &ActiveEventLoop) {
        let (Some(backend), Some(state)) = (self.backend.as_mut(), self.state.as_mut()) else { return };
        self.app.pump();
        let raw = state.take_egui_input(backend.window());
        let app = &mut self.app;
        let out = self.egui.run_ui(raw, |ui| app.ui(ui));
        state.handle_platform_output(backend.window(), out.platform_output);
        // In the terminal Ctrl+C, Ctrl+X and Ctrl+V are the program's keys.
        state.set_clipboard_shortcuts(!self.app.terminal_focused());
        if self.app.take_bell_alert() {
            backend.window().request_user_attention(Some(winit::window::UserAttentionType::Informational));
        }
        if self.app.take_paste_request() {
            state.request_paste(backend.window());
            backend.window().request_redraw();
        }
        if self.app.terminal_more() {
            backend.window().request_redraw();
        }
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        self.textures.append(out.textures_delta);
        let tex = &mut self.textures;
        let size = backend.window().inner_size();
        match backend {
            Backend::Gl { win, painter } => {
                let bg = self.egui.global_style().visuals.panel_fill.to_normalized_gamma_f32();
                painter.clear([size.width, size.height], bg);
                painter.paint_and_update_textures([size.width, size.height], ppp, &prims, tex);
                tex.clear();
                if let Err(e) = win.swap_buffers() {
                    self.error = Some(e);
                    el.exit();
                    return;
                }
            }
            Backend::Soft { surface, render, .. } => {
                let (Some(w), Some(h)) = (std::num::NonZeroU32::new(size.width), std::num::NonZeroU32::new(size.height)) else { return };
                if surface.resize(w, h).is_err() {
                    return;
                }
                let Ok(mut buf) = surface.buffer_mut() else { return };
                let bg = self.egui.global_style().visuals.panel_fill;
                let fill = u32::from(bg.r()) << 16 | u32::from(bg.g()) << 8 | u32::from(bg.b());
                buf.fill(fill);
                let (wu, hu) = (w.get() as usize, h.get() as usize);
                let pixels: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buf[..]);
                let mut target = BufferMutRef::new(pixels, wu, hu);
                render.render(&mut target, &prims, tex, ppp);
                tex.clear();
                if buf.present().is_err() {
                    return;
                }
            }
        }
        self.report.frames += 1;
        if self.app.quit_requested || self.opts.exit_after_frames.is_some_and(|n| self.report.frames >= n) {
            el.exit();
            return;
        }
        // ECO: sleep until input, an engine wake-up or egui's own repaint deadline.
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(std::time::Duration::MAX);
        if self.opts.exit_after_frames.is_some() || delay.is_zero() {
            backend.window().request_redraw();
        } else if let Some(at) = Instant::now().checked_add(delay) {
            el.set_control_flow(ControlFlow::WaitUntil(at));
        } else {
            el.set_control_flow(ControlFlow::Wait);
        }
    }
}

impl ApplicationHandler<Wake> for Host {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.backend.is_some() {
            return;
        }
        match self.create_backend(el) {
            Ok(b) => {
                use filecraft_platform::log::Level;
                let (name, level) = match (&b, &self.report.fallback_reason) {
                    (Backend::Gl { .. }, _) => ("the graphics card (OpenGL)", Level::Info),
                    (Backend::Soft { .. }, None) => ("the processor (software)", Level::Info),
                    (Backend::Soft { .. }, Some(_)) => ("the processor (OpenGL is not available)", Level::Warn),
                };
                self.app.renderer = Some(name);
                self.app.engine().log(level, format_args!("window drawn by {name}"));
                let max_tex = match &b {
                    Backend::Gl { painter, .. } => Some(painter.max_texture_side()),
                    Backend::Soft { .. } => None,
                };
                self.state = Some(egui_winit::State::new(
                    self.egui.clone(),
                    egui::ViewportId::ROOT,
                    el,
                    Some(b.window().scale_factor() as f32),
                    None,
                    max_tex,
                ));
                b.window().request_redraw();
                self.backend = Some(b);
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => {
                // A program running in the terminal is asked about first (D-48).
                if self.app.close_requested() {
                    el.exit();
                } else if let Some(b) = &self.backend {
                    b.window().request_redraw();
                }
                return;
            }
            WindowEvent::RedrawRequested => {
                self.redraw(el);
                return;
            }
            WindowEvent::Resized(size) => {
                if let Some(Backend::Gl { win, .. }) = &self.backend {
                    win.resize(*size);
                }
            }
            _ => {}
        }
        if let (Some(state), Some(b)) = (self.state.as_mut(), self.backend.as_ref())
            && state.on_window_event(b.window(), &event).repaint
        {
            b.window().request_redraw();
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _event: Wake) {
        if let Some(b) = &self.backend {
            b.window().request_redraw();
        }
    }

    fn new_events(&mut self, _el: &ActiveEventLoop, cause: StartCause) {
        if let (StartCause::ResumeTimeReached { .. }, Some(b)) = (cause, &self.backend) {
            b.window().request_redraw();
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(Backend::Gl { painter, .. }) = self.backend.as_mut() {
            painter.destroy();
        }
    }
}

/// Runs the desktop GUI until the window closes.
pub fn run(app: App, opts: HostOptions) -> Result<HostReport, String> {
    let event_loop = EventLoop::<Wake>::with_user_event().build().map_err(|e| format!("no display: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let egui = egui::Context::default();
    let repaint_proxy = proxy.clone();
    egui.set_request_repaint_callback(move |_| {
        let _ = repaint_proxy.send_event(Wake::Repaint);
    });
    let mut host = Host {
        app,
        opts,
        proxy,
        egui,
        state: None,
        backend: None,
        report: HostReport::default(),
        error: None,
        textures: egui::TexturesDelta::default(),
    };
    let engine_proxy = host.proxy.clone();
    host.app.engine_mut().set_waker(Arc::new(move || {
        let _ = engine_proxy.send_event(Wake::Engine);
    }));
    event_loop.run_app(&mut host).map_err(|e| format!("event loop: {e}"))?;
    host.app.before_exit();
    match host.error {
        Some(e) => Err(e),
        None => Ok(host.report),
    }
}
