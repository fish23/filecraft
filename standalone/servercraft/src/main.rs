//! ServerCraft: an empty window; drop a folder, ZIP or index.html on it and it is served locally.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod server;
mod unpack;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use server::Server;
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

#[derive(Default)]
struct App {
    running: Option<Running>,
    busy: Option<Receiver<Done>>,
    confirm: Option<(PathBuf, u64)>,
    error: String,
    typed: String,
    share: bool,
}

impl App {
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
        let Some(mut running) = self.running.take() else { return };
        match Server::start(&running.root, self.share) {
            Ok(server) => running.server = server,
            Err(e) => {
                self.error = e;
                self.share = false;
            }
        }
        self.running = Some(running);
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
        match Server::start(root, self.share) {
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
        ui.vertical_centered(|ui| {
            ui.add_space(50.0);
            ui.heading("Přetáhni sem složku, ZIP nebo index.html");
            ui.add_space(12.0);
            let enter = ui.add(egui::TextEdit::singleline(&mut self.typed).hint_text("…nebo vlož cestu a stiskni Enter")).lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter && !self.typed.trim().is_empty() {
                self.open(&ctx, PathBuf::from(self.typed.trim()));
            }
            ui.add_space(8.0);
            if ui.checkbox(&mut self.share, "Sdílet v místní síti").changed() {
                self.error.clear();
                self.restart();
            }
            if self.share {
                ui.colored_label(egui::Color32::YELLOW, "Kdo má odkaz a je na stejné síti, soubory uvidí. Přenos není šifrovaný.");
            }
            ui.add_space(12.0);
            if self.busy.is_some() {
                ui.spinner();
                ui.label("Zpracovávám ZIP…");
            }
            if let Some((path, size)) = self.confirm.clone() {
                ui.label(format!("ZIP má {} MB (limit bez dotazu je 300 MB). Rozbalit na disk?", size.div_ceil(1024 * 1024)));
                ui.label(format!("Cíl: {}", unpack::cache_dir().display()));
                if ui.button("Rozbalit").clicked() {
                    self.confirm = None;
                    self.extract(&ctx, path);
                }
                if ui.button("Zrušit").clicked() {
                    self.confirm = None;
                }
            }
            let mut stop = false;
            if let Some(running) = &self.running {
                ui.label(&running.source);
                ui.monospace(&running.server.url);
                if ui.button("Otevřít v prohlížeči").clicked() {
                    open_browser(&running.server.url);
                }
                if ui.button("Kopírovat adresu").clicked() {
                    ui.ctx().copy_text(running.server.url.clone());
                }
                if let Some(url) = &running.server.lan_url {
                    ui.add_space(8.0);
                    ui.label("Pro ostatní zařízení:");
                    ui.monospace(url);
                    if ui.button("Kopírovat odkaz pro síť").clicked() {
                        ui.ctx().copy_text(url.clone());
                    }
                    ui.add_space(8.0);
                }
                stop = ui.button("Zastavit server").clicked();
            }
            if stop {
                self.running = None;
            }
            if !self.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
            }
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
        viewport: egui::ViewportBuilder::default().with_title("ServerCraft").with_inner_size([560.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ServerCraft",
        options,
        Box::new(|cc| {
            let mut app = App::default();
            if let Some(path) = first {
                app.open(&cc.egui_ctx, path);
            }
            Ok(Box::new(app))
        }),
    )
}
