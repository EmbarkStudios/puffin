//! Remote puffin viewer, connecting to a [`puffin_http::Server`].

#![forbid(unsafe_code)]
// crate-specific exceptions:
#![allow(clippy::exit)]
#![cfg_attr(target_arch = "wasm32", allow(clippy::unused_unit))]

use eframe::egui;
use puffin::FrameView;
use puffin_egui::MaybeMutRef;

pub enum Source {
    None,
    Http(puffin_http::Client),
    FilePath(std::path::PathBuf, FrameView),
    FileName(String, FrameView),
}

impl Source {
    #[cfg(not(target_arch = "wasm32"))]
    fn frame_view(&self) -> FrameView {
        match self {
            Self::None => Default::default(),
            Self::Http(http_client) => http_client.frame_view().clone(),
            Self::FilePath(_, frame_view) | Self::FileName(_, frame_view) => frame_view.clone(),
        }
    }

    fn ui(&self, ui: &mut egui::Ui) {
        match self {
            Self::None => {
                ui.label("No file or stream open");
            }
            Self::Http(http_client) => {
                if http_client.connected() {
                    ui.label(format!("Connected to {}", http_client.addr()));
                } else {
                    ui.label(format!("Connecting to {}…", http_client.addr()));
                }
            }
            Self::FilePath(path, _) => {
                ui.label(format!("Viewing {}", path.display()));
            }
            Self::FileName(name, _) => {
                ui.label(format!("Viewing {name}"));
            }
        }
    }
}

pub struct PuffinViewer {
    profiler_ui: puffin_egui::ProfilerUi,
    source: Source,
    error: Option<String>,
    profile_self: bool,
    /// if [`Self::profile_self`] is checked, use this to introspect.
    global_profiler_ui: puffin_egui::GlobalProfilerUi,

    /// Sends the name and contents of a dropped file.
    #[cfg(target_arch = "wasm32")]
    dropped_file_tx: std::sync::mpsc::Sender<(String, Result<Vec<u8>, String>)>,

    /// Receives the name and contents of a dropped file.
    #[cfg(target_arch = "wasm32")]
    dropped_file_rx: std::sync::mpsc::Receiver<(String, Result<Vec<u8>, String>)>,
}

impl PuffinViewer {
    pub fn new(source: Source, storage: Option<&dyn eframe::Storage>) -> Self {
        let profiler_ui = storage
            .and_then(|storage| eframe::get_value(storage, eframe::APP_KEY))
            .unwrap_or_default();

        #[cfg(target_arch = "wasm32")]
        let (dropped_file_tx, dropped_file_rx) = std::sync::mpsc::channel();

        Self {
            profiler_ui,
            source,
            error: None,
            profile_self: false,
            global_profiler_ui: Default::default(),
            #[cfg(target_arch = "wasm32")]
            dropped_file_tx,
            #[cfg(target_arch = "wasm32")]
            dropped_file_rx,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("puffin", &["puffin"])
            .save_file()
        {
            let mut file = match std::fs::File::create(path) {
                Ok(file) => file,
                Err(error) => {
                    self.error = Some(format!("Failed to create file: {error:#}"));
                    return;
                }
            };

            if let Err(error) = self.source.frame_view().write(&mut file) {
                self.error = Some(format!("Failed to export: {error:#}"));
            } else {
                self.error = None;
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("puffin", &["puffin"])
            .pick_file()
        {
            self.open_puffin_path(path);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_puffin_path(&mut self, path: std::path::PathBuf) {
        puffin::profile_function!();

        let mut file = match std::fs::File::open(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.error = Some(format!("Failed to open {}: {err:#}", path.display()));
                return;
            }
        };

        match FrameView::read(&mut file) {
            Ok(frame_view) => {
                self.profiler_ui.reset();
                self.source = Source::FilePath(path, frame_view);
                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!("Failed to load {}: {err:#}", path.display()));
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn open_puffin_bytes(&mut self, name: String, bytes: &[u8]) {
        puffin::profile_function!();
        let mut reader = std::io::Cursor::new(bytes);
        match FrameView::read(&mut reader) {
            Ok(frame_view) => {
                self.profiler_ui.reset();
                self.source = Source::FileName(name, frame_view);
                self.error = None;
            }
            Err(err) => {
                self.error = Some(format!("Failed to load file {name:?}: {err}"));
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn ui_menu_bar(&mut self, ui: &mut egui::Ui) {
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
            self.open_dialog();
        }

        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save_dialog();
        }

        egui::Panel::top("menu_bar").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                egui::widgets::global_theme_preference_buttons(ui);

                ui.menu_button("File", |ui| {
                    if ui.button("Open…").clicked() {
                        self.open_dialog();
                    }

                    if ui.button("Save as…").clicked() {
                        self.save_dialog();
                    }

                    if ui.button("Quit").clicked() {
                        ui.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.profile_self, "Profile self")
                        .on_hover_text("Show the flamegraph for puffin_viewer");
                });
            });
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn ui_kbd_shortcuts_quit(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_os = "macos"))]
        if ctx.input(|i| i.modifiers.command && (i.key_pressed(egui::Key::Q))) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if ctx.input(|i| i.modifiers.command && (i.key_pressed(egui::Key::W))) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui_file_drag_and_drop(&mut self, ui: &egui::Ui) {
        use egui::*;

        // Preview hovering files:
        if !ui.input(|i| i.raw.hovered_files.is_empty()) {
            let painter = ui.layer_painter(LayerId::new(
                Order::Foreground,
                Id::unique("file_drop_target"),
            ));

            let content_rect = ui.input(|i| i.content_rect());
            painter.rect_filled(content_rect, 0.0, Color32::from_black_alpha(192));
            painter.text(
                content_rect.center(),
                Align2::CENTER_CENTER,
                "Drop to open .puffin file",
                TextStyle::Heading.resolve(ui.style()),
                Color32::WHITE,
            );
        }

        // Collect dropped files:
        if let Some(file) = ui.input(|i| i.raw.dropped_files.first().cloned()) {
            self.open_dropped_file(ui.ctx(), &file);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_dropped_file(&mut self, _ctx: &egui::Context, file: &egui::DroppedFileHandle) {
        self.open_puffin_path(file.path().to_owned());
    }

    /// Reads the file in the background, sending the contents to [`Self::poll_dropped_files`].
    #[cfg(target_arch = "wasm32")]
    fn open_dropped_file(&mut self, ctx: &egui::Context, file: &egui::DroppedFileHandle) {
        let name = file.path().display().to_string();
        let file = file.clone();
        let tx = self.dropped_file_tx.clone();
        let ctx = ctx.clone();

        wasm_bindgen_futures::spawn_local(async move {
            let bytes = file.bytes_async().await;
            tx.send((name, bytes)).ok();
            ctx.request_repaint();
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn poll_dropped_files(&mut self) {
        while let Ok((name, bytes)) = self.dropped_file_rx.try_recv() {
            match bytes {
                Ok(bytes) => self.open_puffin_bytes(name, &bytes),
                Err(err) => {
                    self.error = Some(format!("Failed to read {name:?}: {err}"));
                }
            }
        }
    }
}

impl eframe::App for PuffinViewer {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.profiler_ui);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        puffin::GlobalProfiler::lock().new_frame();

        #[cfg(not(target_arch = "wasm32"))]
        {
            self.ui_menu_bar(ui);
            self.ui_kbd_shortcuts_quit(ui);
        }

        #[cfg(target_arch = "wasm32")]
        {
            self.poll_dropped_files();

            egui::Panel::top("menu_bar").show(ui, |ui| {
                ui.heading("Puffin Viewer, on the web");
                ui.horizontal_wrapped(|ui| {
                    ui.label("It is recommended that you instead use the native version: ");
                    ui.code("cargo install puffin_viewer --locked");
                });
                ui.hyperlink("https://github.com/EmbarkStudios/puffin");
            });
        }

        egui::Panel::bottom("info_bar").show(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(egui::Color32::RED, error);
                ui.add_space(4.0);
            }

            if self.profile_self {
                ui.label("Profiling puffin_viewer");
            } else {
                self.source.ui(ui);
            }
        });

        egui::CentralPanel::default().show(ui, |ui| {
            if self.profile_self {
                self.global_profiler_ui.ui(ui);
            } else {
                match &mut self.source {
                    Source::None => {
                        ui.heading("Drag-and-drop a .puffin file here");
                    }
                    Source::Http(http_client) => {
                        self.profiler_ui
                            .ui(ui, &mut MaybeMutRef::MutRef(&mut http_client.frame_view()));
                    }
                    Source::FilePath(_, frame_view) | Source::FileName(_, frame_view) => {
                        self.profiler_ui.ui(ui, &mut MaybeMutRef::Ref(frame_view));
                    }
                }
            }
        });

        self.ui_file_drag_and_drop(ui);
    }
}

// ----------------------------------------------------------------------------
// When compiling for web:

#[cfg(target_arch = "wasm32")]
mod web;
