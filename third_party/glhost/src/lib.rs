//! OpenGL window and context for `egui_glow`, from egui's `pure_glow` example (see ORIGIN.md).
//! The only `unsafe` the FileCraft GL renderer needs lives here (SPEC §1.4.1).

#![allow(unsafe_code)]

use std::ffi::CString;
use std::num::NonZeroU32;
use std::sync::Arc;

use glutin::context::{ContextApi, ContextAttributesBuilder, NotCurrentGlContext as _, PossiblyCurrentContext};
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::surface::{GlSurface as _, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use winit::raw_window_handle::HasWindowHandle as _;

pub use glow;

/// A winit window with a current OpenGL (or GLES) context.
pub struct GlWindow {
    window: winit::window::Window,
    context: PossiblyCurrentContext,
    surface: Surface<WindowSurface>,
}

impl GlWindow {
    /// Creates the window, a GL context (core, falling back to GLES) and the `glow` loader.
    pub fn new(event_loop: &winit::event_loop::ActiveEventLoop, attrs: winit::window::WindowAttributes) -> Result<(GlWindow, Arc<glow::Context>), String> {
        let template = glutin::config::ConfigTemplateBuilder::new().prefer_hardware_accelerated(None).with_depth_size(0).with_stencil_size(0).with_transparency(false);
        let (window, config) = glutin_winit::DisplayBuilder::new()
            .with_preference(glutin_winit::ApiPreference::FallbackEgl)
            .with_window_attributes(Some(attrs.clone()))
            .build(event_loop, template, |mut configs| configs.next().expect("glutin yields at least one config"))
            .map_err(|e| format!("no usable GL configuration: {e}"))?;
        let display = config.display();
        let raw = window.as_ref().and_then(|w| w.window_handle().ok()).map(|h| h.as_raw());
        let attributes = ContextAttributesBuilder::new().build(raw);
        let gles = ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(None)).build(raw);
        // SAFETY: `raw` belongs to a window that outlives the context (both are owned by `GlWindow`).
        let not_current = unsafe { display.create_context(&config, &attributes).or_else(|_| display.create_context(&config, &gles)) }
            .map_err(|e| format!("cannot create a GL context: {e}"))?;
        let window = match window {
            Some(w) => w,
            None => glutin_winit::finalize_window(event_loop, attrs, &config).map_err(|e| format!("cannot create the window: {e}"))?,
        };
        let (w, h): (u32, u32) = window.inner_size().into();
        let handle = window.window_handle().map_err(|e| format!("no window handle: {e}"))?.as_raw();
        let surface_attrs =
            SurfaceAttributesBuilder::<WindowSurface>::new().build(handle, NonZeroU32::new(w).unwrap_or(NonZeroU32::MIN), NonZeroU32::new(h).unwrap_or(NonZeroU32::MIN));
        // SAFETY: the surface is dropped together with the window it was created for.
        let surface = unsafe { display.create_window_surface(&config, &surface_attrs) }.map_err(|e| format!("cannot create a GL surface: {e}"))?;
        let context = not_current.make_current(&surface).map_err(|e| format!("cannot make the GL context current: {e}"))?;
        // Vsync is a preference; some drivers refuse it.
        let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN));
        // SAFETY: the context is current on this thread and stays alive as long as `GlWindow`.
        let gl = unsafe {
            glow::Context::from_loader_function(|s| match CString::new(s) {
                Ok(s) => display.get_proc_address(&s),
                Err(_) => std::ptr::null(),
            })
        };
        Ok((GlWindow { window, context, surface }, Arc::new(gl)))
    }

    pub fn window(&self) -> &winit::window::Window {
        &self.window
    }

    pub fn resize(&self, size: winit::dpi::PhysicalSize<u32>) {
        if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            self.surface.resize(&self.context, w, h);
        }
    }

    pub fn swap_buffers(&self) -> Result<(), String> {
        self.surface.swap_buffers(&self.context).map_err(|e| format!("swap failed: {e}"))
    }
}
