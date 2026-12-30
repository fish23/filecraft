//! ServerCraft: an empty window; drop a folder, ZIP or index.html on it and it is served locally.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod unpack;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use filecraft_serve::store::{self as settings, Settings};
use filecraft_serve::{self as server, Options, Server};
use unpack::Unpacked;

/// Work done off the UI thread.
enum Done {
    Measured(PathBuf, Result<u64, String>),
    Unpacked(PathBuf, Result<Unpacked, String>),
}

struct Running {
    // Declared first: the server stops before its files are removed.
    server: Server,
    _files: Option<Unpacked>,
    source: String,
    root: PathBuf,
}

struct App {
    settings: Settings,
    live: Arc<AtomicBool>,
    running: Option<Running>,
    busy: Option<Receiver<Done>>,
    confirm: Option<(PathBuf, u64)>,
    error: String,
    typed: String,
    share: bool,
    /// The port field; empty for 8000, else 8080.
    port: String,
}

/// Where port and key are remembered.
fn settings_path() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("servercraft/settings")
}

impl App {
    fn new() -> App {
        let settings = settings::load(&settings_path());
        let port = if settings.port == 0 { String::new() } else { settings.port.to_string() };
        App {
            port,
            settings,
            live: Arc::default(),
            running: None,
            busy: None,
            confirm: None,
            error: String::new(),
            typed: String::new(),
            share: false,
        }
    }

    /// Starts a server on the usual port (8000, 8080) and remembers the key.
    fn start(&mut self, root: &Path) -> Result<Server, String> {
        let options = Options { share: self.share, port: self.settings.port, key: self.settings.key.clone(), live: self.live.clone() };
        let server = Server::start(root, &options)?;
        self.save();
        Ok(server)
    }

    fn set_port(&mut self) {
        let port = if self.port.is_empty() { Ok(0) } else { self.port.parse::<u16>() };
        match port {
            Ok(port) => {
                self.error.clear();
                self.settings.port = port;
                self.save();
                self.restart();
            }
            Err(_) => self.error = "Port je číslo nejvýš 65535.".to_owned(),
        }
    }

    fn save(&mut self) {
        #[allow(unused_mut)] // Windows has no mode to set.
        let mut private = std::fs::OpenOptions::new();
        // The key is a secret.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut private, 0o600);
        if let Err(e) = settings::save(&settings_path(), &self.settings, private) {
            self.error = format!("Nastavení nejde uložit: {e}");
        }
    }

    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.busy.is_some() {
            return;
        }
        self.error.clear();
        self.confirm = None;
        if path.is_file() && server::extension(&path) == "zip" {
            self.work(ctx, move || {
                let size = unpack::size(&path);
                Done::Measured(path, size)
            });
        } else {
            self.serve(&path.clone(), &path, None);
        }
    }

    fn work(&mut self, ctx: &egui::Context, job: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
        self.busy = Some(rx);
    }

    fn extract(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.work(ctx, move || {
            let files = unpack::unpack(&path, &unpack::cache_dir());
            Done::Unpacked(path, files)
        });
    }

    /// Restarts the running server after the sharing checkbox changed.
    fn restart(&mut self) {
        let Some(Running { server, _files, source, root }) = self.running.take() else { return };
        drop(server);
        match self.start(&root) {
            Ok(server) => self.running = Some(Running { server, _files, source, root }),
            Err(e) => {
                self.error = e;
                self.share = false;
            }
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(done) = self.busy.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.busy = None;
        match done {
            Done::Measured(path, Ok(size)) if size > unpack::ASK_ABOVE => self.confirm = Some((path, size)),
            Done::Measured(path, Ok(_)) => self.extract(ctx, path),
            Done::Unpacked(path, Ok(files)) => self.serve(&files.root.clone(), &path, Some(files)),
            Done::Measured(_, Err(e)) | Done::Unpacked(_, Err(e)) => self.error = e,
        }
    }

    fn serve(&mut self, root: &Path, source: &Path, files: Option<Unpacked>) {
        // Frees the port for the new server.
        self.running = None;
        match self.start(root) {
            Ok(server) => {
                println!("{} -> {}", source.display(), server.url);
                open_browser(&server.url);
                self.running = Some(Running { server, _files: files, source: source.display().to_string(), root: root.to_path_buf() });
            }
            Err(e) => self.error = e,
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            self.open(&ctx, path);
        }
        // The default theme draws text fields without a border: they cannot be told from the background.
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::GRAY);
        // Roomier than the default theme.
        let spacing = ui.spacing_mut();
        spacing.item_spacing = egui::vec2(10.0, 10.0);
        spacing.button_padding = egui::vec2(14.0, 6.0);
        spacing.interact_size.y = 30.0;
        spacing.icon_width = 18.0;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Frame::new().inner_margin(20).show(ui, |ui| {
                card(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(12.0);
                        ui.heading("Přetáhni sem složku, ZIP nebo index.html");
                        ui.add_space(8.0);
                        let field = egui::TextEdit::singleline(&mut self.typed)
                            .hint_text("…nebo vlož cestu a stiskni Enter")
                            .margin(egui::Margin::symmetric(10, 7))
                            .desired_width(f32::INFINITY);
                        let enter = ui.add(field).lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if enter && !self.typed.trim().is_empty() {
                            self.open(&ctx, PathBuf::from(self.typed.trim()));
                        }
                        ui.add_space(12.0);
                    });
                });
                if !self.error.is_empty() {
                    card(ui, |ui| {
                        ui.colored_label(ui.visuals().error_fg_color, &self.error);
                    });
                }
                if self.busy.is_some() {
                    card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Zpracovávám ZIP…");
                        });
                    });
                }
                if let Some((path, size)) = self.confirm.clone() {
                    card(ui, |ui| {
                        ui.label(format!("ZIP má {} MB (limit bez dotazu je 300 MB). Rozbalit na disk?", size.div_ceil(1024 * 1024)));
                        ui.label(format!("Cíl: {}", unpack::cache_dir().display()));
                        ui.horizontal(|ui| {
                            if ui.button("Rozbalit").clicked() {
                                self.confirm = None;
                                self.extract(&ctx, path);
                            }
                            if ui.button("Zrušit").clicked() {
                                self.confirm = None;
                            }
                        });
                    });
                }
                card(ui, |ui| {
                    if ui.checkbox(&mut self.share, "Sdílet v místní síti").changed() {
                        self.error.clear();
                        self.restart();
                    }
                    if self.share {
                        ui.colored_label(ui.visuals().warn_fg_color, "Kdo má odkaz a je na stejné síti, soubory uvidí. Přenos není šifrovaný.");
                    }
                    let mut live = self.live.load(Ordering::SeqCst);
                    if ui.checkbox(&mut live, "Live reload (po změně souboru obnovit stránku)").changed() {
                        self.live.store(live, Ordering::SeqCst);
                        if live {
                            ui.label("Otevřenou stránku jednou obnov.");
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Port:");
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut self.port)
                                .hint_text("8000, 8080")
                                .margin(egui::Margin::symmetric(8, 6))
                                .desired_width(90.0),
                        );
                        self.port.retain(|c| c.is_ascii_digit());
                        self.port.truncate(5);
                        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Nastavit").clicked() || entered {
                            self.set_port();
                        }
                    });
                    if let Some(running) = &self.running
                        && self.settings.port != 0
                        && running.server.port != self.settings.port
                    {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!("Port {} je obsazený, server běží na {}.", self.settings.port, running.server.port),
                        );
                    }
                });
                let mut new_key = false;
                let mut stop = false;
                if let Some(running) = &self.running {
                    card(ui, |ui| {
                        ui.strong(&running.source);
                        address_rows(ui, &running.server.url);
                        ui.horizontal(|ui| {
                            if ui.button("Otevřít v prohlížeči").clicked() {
                                open_browser(&running.server.url);
                            }
                            stop = ui.button("Zastavit server").clicked();
                        });
                    });
                    if let Some(url) = &running.server.lan_url {
                        card(ui, |ui| {
                            ui.strong("Pro ostatní zařízení:");
                            address_rows(ui, url);
                            ui.vertical_centered(|ui| qr(ui, url));
                            new_key = ui.button("Nový klíč (zneplatní staré odkazy)").clicked();
                        });
                    }
                }
                if new_key {
                    self.settings.key = settings::new_key();
                    self.save();
                    self.restart();
                }
                if stop {
                    self.running = None;
                }
            });
        });
    }
}

/// A bordered, padded box over the whole width: one per group of controls.
fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    egui::Frame::new().stroke(border).corner_radius(10).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui);
    });
    ui.add_space(4.0);
}

/// Black on white with the quiet zone scanners need, whatever the window theme.
fn qr(ui: &mut egui::Ui, text: &str) {
    let Ok(code) = qrcode::QrCode::new(text) else { return };
    let width = code.width();
    let cell = (200.0 / (width + 8) as f32).floor().max(2.0);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(cell * (width + 8) as f32), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
    for (i, color) in code.to_colors().into_iter().enumerate() {
        if color == qrcode::Color::Dark {
            let at = rect.min + egui::vec2((i % width + 4) as f32, (i / width + 4) as f32) * cell;
            ui.painter().rect_filled(egui::Rect::from_min_size(at, egui::Vec2::splat(cell)), 0.0, egui::Color32::BLACK);
        }
    }
}

/// The link, and its address and port apart: each can be marked with the mouse or copied.
fn address_rows(ui: &mut egui::Ui, url: &str) {
    let (address, port) = filecraft_serve::host_port(url);
    for (name, value) in [("Odkaz", url), ("Adresa", address), ("Port", port)] {
        ui.horizontal(|ui| {
            ui.add_sized([52.0, 30.0], egui::Label::new(name));
            // From the right, so the field takes whatever width the button leaves.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Kopírovat").clicked() {
                    ui.ctx().copy_text(value.to_owned());
                }
                // A `&str` buffer: it can be marked, not changed.
                let mut text = value;
                ui.add(egui::TextEdit::singleline(&mut text).margin(egui::Margin::symmetric(8, 6)).desired_width(f32::INFINITY));
            });
        });
    }
}

fn open_browser(url: &str) {
    let mut command = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    if let Ok(mut child) = command.arg(url).spawn() {
        std::thread::spawn(move || drop(child.wait()));
    }
}

fn main() -> eframe::Result {
    unpack::clean(&unpack::cache_dir());
    let first = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("ServerCraft").with_inner_size([560.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ServerCraft",
        options,
        Box::new(|cc| {
            let mut app = App::new();
            if let Some(path) = first {
                app.open(&cc.egui_ctx, path);
            }
            Ok(Box::new(app))
        }),
    )
}
