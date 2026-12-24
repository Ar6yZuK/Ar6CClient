use std::{
    fs::File,
    io::Write,
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use base64::Engine;
use bytes::Bytes;
use eframe::egui::{self, CentralPanel, ColorImage, Panel, TextureHandle};
use egui_file_dialog::FileDialog;
use reqwest::header::CONTENT_DISPOSITION;
use serde_json::json;
use tokio::{sync::oneshot, task::AbortHandle};
use uuid::Uuid;

use super::client::{Client, types::OperationType};

const DEFAULT_SERVER_URL: &str = "http://192.168.1.13:5000";
const SERVER_URL_KEY: &str = "server_url";
const SCREENSHOT_BUTTON_SIZE: [f32; 2] = [72.0, 36.0];

pub struct MyApp {
    client: Client,
    settings_open: bool,
    server_address_input: String,
    server_address_error: Option<&'static str>,
    file_dialog: FileDialog,
    rt: tokio::runtime::Runtime,
    file_name_to_save: Arc<Mutex<Option<String>>>,
    picking_file: Arc<Mutex<bool>>,
    path_to_saved_file: Arc<Mutex<Option<std::path::PathBuf>>>,
    file_data: Arc<Mutex<Option<Bytes>>>,
    screenshoter: ScreenshoterView,
    file_sender: FileSenderView,
    current_page: PageType,
}

struct FileSenderView {
    file_dialog: FileDialog,
    errors: Arc<Mutex<Vec<String>>>,
    infos: Arc<Mutex<Vec<String>>>,
}
#[derive(PartialEq)]
enum PageType {
    Main,
    Screenshot,
}
#[derive(Default)]
struct ScreenshoterView {
    texture: Option<TextureHandle>,
    source_size: [u32; 2],
    target: Option<[u32; 2]>,
    pending: Option<PendingRequest<Screenshot>>,
    pending_click: Option<PendingRequest<()>>,
    error: Option<String>,
    click_error: Option<String>,
}

impl ScreenshoterView {
    fn set_source_size(&mut self, source_size: [u32; 2]) {
        if self.source_size != source_size {
            self.target = None;
            self.source_size = source_size;
        }
    }
}

struct Screenshot {
    image: ColorImage,
    source_size: [u32; 2],
}

struct PendingRequest<T> {
    result: oneshot::Receiver<anyhow::Result<T>>,
    task: AbortHandle,
}

impl<T> PendingRequest<T> {
    fn take_result(request: &mut Option<Self>) -> Option<anyhow::Result<T>> {
        let result = match request.as_mut()?.result.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(oneshot::error::TryRecvError::Closed) => Err(anyhow::anyhow!("Request stopped.")),
        };
        *request = None;
        Some(result)
    }
}

impl eframe::App for MyApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(SERVER_URL_KEY, self.client.baseurl.clone());
    }

    fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
        let panel_frame = eframe::egui::Frame::default().inner_margin(eframe::egui::Margin {
            left: 10,
            right: 10,
            top: 25,
            bottom: 25,
        }); // margin for better working on android

        if self.current_page == PageType::Screenshot {
            self.show_screenshot_page(ui, panel_frame);
            self.show_settings(ui.ctx(), frame);
            return;
        }

        CentralPanel::default().frame(panel_frame).show(ui, |ui| {
            if ui.button("Settings").clicked() {
                self.open_settings();
            }

            if let Ok(errors) = self.file_sender.errors.lock() {
                ui.colored_label(egui::Color32::RED, errors.join("|"));
            }
            if let Ok(infos) = self.file_sender.infos.lock() {
                ui.label(infos.join("|"));
            }

            self.file_sender.file_dialog.update(ui);
            if ui.button("Send file").clicked() {
                self.file_sender.errors.process_atomic(|errors| errors.clear());
                self.file_sender.infos.process_atomic(|infos| infos.clear());
                self.file_sender.file_dialog.pick_multiple();
            }
            if let Some(files_to_send) = self.file_sender.file_dialog.take_picked_multiple() {
                let errors = Arc::clone(&self.file_sender.errors);
                let infos = Arc::clone(&self.file_sender.infos);
                let client = self.client.clone();
                let ctx = ui.ctx().clone();

                self.rt.spawn(async move {
                    for path in files_to_send {
                        let file_name = path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or_else(|| path.to_str().unwrap_or_default());
                        match std::fs::read(&path) {
                            Ok(read) => {
                                let value = json!({
                                    "Type": "System.Byte[], System.Private.CoreLib, Version=10.0.0.0, Culture=neutral, PublicKeyToken=7cec85d7bea7798e",
                                    "Value": base64::engine::general_purpose::STANDARD.encode(&read)
                                });
                                let result = client
                                    .invoke_operation_v2(
                                        "LoadFileIntoServerOperation",
                                        Some(&crate::client::types::OperationValue(
                                            value.as_object().unwrap().clone(),
                                        )),
                                    )
                                    .await;
                                match result {
                                    Ok(_) => {
                                        println!("Success file sent: {} {} bytes", file_name, read.len());
                                        infos.process_atomic(|infos| infos.push(format!("Successfully sent: {file_name}")));
                                    }
                                    Err(err) => {
                                        println!("File not sent with error: {err}");
                                        if let Ok(mut errors) = errors.lock() {
                                            errors.push(format!("Failed to send: {err}"));
                                        }
                                    }
                                }
                            }
                            Err(err) => {
                                if let Ok(mut errors) = errors.lock() {
                                    errors.push(err.to_string());
                                }
                                println!("Error when read file {file_name}: {err}");
                            }
                        }
                    }
                    println!("End files send");
                    ctx.request_repaint();
                });
            }

            self.receive_file_from_client_button(ui);

            if ui.button("Open screenshoter").clicked() {
                self.current_page = PageType::Screenshot;
                self.request_screenshot(ui.ctx());
                ui.request_repaint();
            }
        });
        self.show_settings(ui.ctx(), frame);
    }
}

impl MyApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let server_url = cc
            .storage
            .and_then(|storage| storage.get_string(SERVER_URL_KEY))
            .and_then(|address| parse_server_address(&address).ok())
            .unwrap_or_else(|| DEFAULT_SERVER_URL.to_owned());

        Self {
            client: Client::new(&server_url),
            settings_open: false,
            server_address_input: server_url,
            server_address_error: None,
            file_dialog: FileDialog::new().with_default_path(),
            rt: tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap(),
            file_name_to_save: None.as_new_arc_mutex(),
            picking_file: false.as_new_arc_mutex(),
            path_to_saved_file: None.as_new_arc_mutex(),
            file_data: None.as_new_arc_mutex(),
            screenshoter: ScreenshoterView::default(),
            current_page: PageType::Main,
            file_sender: FileSenderView {
                file_dialog: FileDialog::new().with_default_path(),
                errors: Vec::new().as_new_arc_mutex(),
                infos: Vec::new().as_new_arc_mutex(),
            },
        }
    }

    fn open_settings(&mut self) {
        if !self.settings_open {
            self.server_address_input = self.client.baseurl.clone();
            self.server_address_error = None;
            self.settings_open = true;
        }
    }

    fn show_settings(&mut self, ctx: &eframe::egui::Context, frame: &mut eframe::Frame) {
        if !self.settings_open {
            return;
        }

        let mut applied = false;
        let mut address_changed = false;
        eframe::egui::Window::new("Settings")
            .open(&mut self.settings_open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label("Server IP address");
                if ui
                    .text_edit_singleline(&mut self.server_address_input)
                    .changed()
                {
                    self.server_address_error = None;
                }
                ui.label("An IP by itself uses port 5000.");
                if ui.button("Apply").clicked() {
                    match parse_server_address(&self.server_address_input) {
                        Ok(address) => {
                            address_changed = self.client.baseurl != address;
                            self.client.baseurl = address;
                            applied = true;
                        }
                        Err(error) => self.server_address_error = Some(error),
                    }
                }
                if let Some(error) = self.server_address_error {
                    ui.colored_label(eframe::egui::Color32::RED, error);
                }
            });
        if applied {
            if let Some(storage) = frame.storage_mut() {
                eframe::App::save(self, storage);
                storage.flush();
            }
            self.settings_open = false;
            if address_changed && self.current_page == PageType::Screenshot {
                self.reset_screenshot_view();
                self.request_screenshot(ctx);
            }
        }
    }

    fn update_file_dialog(
        file_dialog: &mut FileDialog,
        path_to_saved_file: &Arc<Mutex<Option<PathBuf>>>,
        ui: &mut eframe::egui::Ui,
    ) -> Option<PathBuf> {
        file_dialog.update(ui.ctx());

        if let Some(path_to_saved_file_from_arc) = file_dialog.take_picked() {
            println!("Take picked: {:?}", path_to_saved_file_from_arc);

            if let Ok(mut path_to_saved_file_mutex) = path_to_saved_file.lock() {
                let to_return = path_to_saved_file_from_arc.clone();
                *path_to_saved_file_mutex = Some(path_to_saved_file_from_arc);
                return Some(to_return);
            };
        }

        return None;
    }

    fn receive_file_from_client_button(&mut self, ui: &mut eframe::egui::Ui) {
        if let Ok(mut file_name_to_save_mutex) = self.file_name_to_save.lock()
            && let Some(file_name_to_save) = &*file_name_to_save_mutex
        {
            self.file_dialog.config_mut().default_file_name = file_name_to_save.clone();
            *file_name_to_save_mutex = None; // clear file_name_to_save. Its already set to file_dialog above
        }

        if ui.button("Receive file from server").clicked() {
            let client = self.client.clone();
            let file_name_to_save = Arc::clone(&self.file_name_to_save);
            let picking_file = Arc::clone(&self.picking_file);
            let file_data = Arc::clone(&self.file_data);

            let f = async move || -> anyhow::Result<bool> {
                const RECEIVE_FILE_TO_CLIENT_OPERATION: &OperationType = &OperationType(6); // See Ar6C\Ar6CLibrary\V1\OperationType.cs enum
                let request_file_response = client
                    .invoke_operation(RECEIVE_FILE_TO_CLIENT_OPERATION, None)
                    .await?;

                let response_text = request_file_response.text().await?;
                let Some(uuid) = parse_file_offer(&response_text)? else {
                    return Ok(false);
                };

                let get_file_response = client.get_server_file(&uuid).await?;

                let file_description = get_file_response.headers().get(CONTENT_DISPOSITION);
                if let Some(file_description) = file_description
                    && let Ok(file_description) = file_description.to_str()
                {
                    let file_description =
                        content_disposition::parse_content_disposition(file_description);
                    if let Some(filename) = file_description.filename_full() {
                        if let Ok(mut file_name_to_save) = file_name_to_save.lock() {
                            println!("File name from headers: {}", filename);
                            *file_name_to_save = Some(filename);
                        }
                    };
                }

                let response_file_data = get_file_response.bytes().await;
                if let Ok(response_file_data) = response_file_data {
                    if let Ok(mut file_data) = file_data.lock() {
                        *file_data = Some(response_file_data);
                    }
                }

                if let Ok(mut picking_file) = picking_file.lock() {
                    *picking_file = true;
                    // ui.request_repaint(); // TODO: repaint when picked file. for update file_dialog
                }

                Ok(true)
            };

            self.rt.spawn(async move {
                match f().await {
                    Ok(false) => println!("File selection cancelled on server"),
                    result => show_result(result.map(|_| ()), "File Received"),
                }
            });
        };

        // TODO: catch lock error
        if let Ok(mut picking_file) = self.picking_file.lock()
            && *picking_file
        {
            println!("Picking file");
            *picking_file = false;
            self.file_dialog.save_file();
        }

        if let Some(_path_to_saving_file) =
            MyApp::update_file_dialog(&mut self.file_dialog, &self.path_to_saved_file, ui)
        {
            let path_to_saved_file = Arc::clone(&self.path_to_saved_file);
            let file_data = Arc::clone(&self.file_data);
            self.rt.spawn(async move {
                if let Ok(path_to_saved_file) = path_to_saved_file.lock()
                    && let Some(path_to_saved_file) = &*path_to_saved_file
                {
                    match File::create_new(path_to_saved_file) {
                        Ok(mut file) => {
                            if let Ok(mut file_data_mutex) = file_data.lock()
                                && let Some(file_data) = &*file_data_mutex
                            {
                                match file.write(file_data) {
                                    Ok(_written) => println!("File written"),
                                    Err(err) => println!("Error when write to file: {}", err),
                                };
                                *file_data_mutex = None;
                            } else {
                                println!("Have no filedata to write or lock error");
                            }
                        }
                        Err(err) => println!("Error with create file: {}", err),
                    }
                }
            });
        }
    }
    fn show_screenshot_page(&mut self, ui: &mut egui::Ui, frame: egui::Frame) {
        let mut go_back = !self.settings_open && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let mut click = false;
        let mut refresh = false;
        Panel::right("screenshot_controls")
            .exact_size(SCREENSHOT_BUTTON_SIZE[0] + frame.total_margin().sum().x)
            .resizable(false)
            .frame(frame)
            .show(ui, |ui| {
                go_back |= screenshot_button(ui, "Back", true).clicked();
                if screenshot_button(ui, "Settings", true).clicked() {
                    self.open_settings();
                }
                let ready = !self.settings_open
                    && self.screenshoter.pending.is_none()
                    && self.screenshoter.pending_click.is_none();
                refresh = screenshot_button(ui, "Refresh", ready).clicked();
                click = screenshot_button(
                    ui,
                    "Click",
                    ready
                        && self.screenshoter.target.is_some()
                        && self.screenshoter.error.is_none(),
                )
                .clicked();
            });

        if go_back {
            self.reset_screenshot_view();
            self.current_page = PageType::Main;
            ui.request_repaint();
            return;
        }

        if refresh {
            self.request_screenshot(ui.ctx());
        } else if click {
            self.request_click(ui.ctx());
        }

        if let Some(result) = PendingRequest::take_result(&mut self.screenshoter.pending) {
            match result {
                Ok(Screenshot { image, source_size }) => {
                    let options = egui::TextureOptions::LINEAR;
                    if let Some(texture) = &mut self.screenshoter.texture {
                        texture.set(image, options);
                    } else {
                        self.screenshoter.texture =
                            Some(ui.ctx().load_texture("screenshot", image, options));
                    }
                    self.screenshoter.set_source_size(source_size);
                }
                Err(error) => self.screenshoter.error = Some(error.to_string()),
            }
        }
        if let Some(result) = PendingRequest::take_result(&mut self.screenshoter.pending_click) {
            match result {
                Ok(()) => self.request_screenshot(ui.ctx()),
                Err(error) => {
                    self.screenshoter.click_error = Some(format!("Click not confirmed: {error}"));
                }
            }
        }

        CentralPanel::default().frame(frame).show(ui, |ui| {
            if let Some(error) = &self.screenshoter.error {
                ui.colored_label(egui::Color32::RED, error);
                if ui.button("Retry").clicked() {
                    self.request_screenshot(ui.ctx());
                }
            }
            if let Some(error) = &self.screenshoter.click_error {
                ui.colored_label(egui::Color32::RED, error);
            }

            if let Some(texture) = &self.screenshoter.texture {
                let can_select = !self.settings_open
                    && self.screenshoter.pending.is_none()
                    && self.screenshoter.pending_click.is_none()
                    && self.screenshoter.error.is_none();
                let available = ui.available_size();
                let size = egui::Image::from_texture(texture)
                    .max_size(available)
                    .calc_size(available, Some(texture.size_vec2()));
                let sense = if can_select {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                // The response can cover more space than the painted image.
                let (image_rect, response) = ui.allocate_exact_size(size, sense);
                ui.painter().image(
                    texture.id(),
                    image_rect,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                let source_size = self.screenshoter.source_size;
                if can_select
                    && response.clicked_by(egui::PointerButton::Primary)
                    && let Some(pos) = response.interact_pointer_pos()
                    && let Some(point) = screenshot_pixel(image_rect, pos, source_size)
                {
                    self.screenshoter.target = Some(point);
                    self.screenshoter.click_error = None;
                }
                if let Some([x, y]) = self.screenshoter.target {
                    let [width, height] = source_size;
                    let center = image_rect.min
                        + egui::vec2(
                            image_rect.width() * (x as f32 + 0.5) / width as f32,
                            image_rect.height() * (y as f32 + 0.5) / height as f32,
                        );
                    let painter = ui.painter().with_clip_rect(image_rect);
                    painter.circle_filled(center, 5.0, egui::Color32::RED);
                    painter.circle_stroke(
                        center,
                        5.0,
                        egui::Stroke::new(1.0, egui::Color32::WHITE),
                    );
                }
                if self.screenshoter.pending.is_some() || self.screenshoter.pending_click.is_some()
                {
                    let size = egui::vec2(18.0, 18.0);
                    let rect = egui::Rect::from_min_size(
                        image_rect.right_top() - egui::vec2(size.x, 0.0),
                        size,
                    );
                    egui::Spinner::new().paint_at(ui, rect);
                }
            } else if self.screenshoter.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading screenshot…");
                });
            }
        });
    }

    fn reset_screenshot_view(&mut self) {
        let view = std::mem::take(&mut self.screenshoter);
        if let Some(request) = view.pending {
            request.task.abort();
        }
        if let Some(request) = view.pending_click {
            request.task.abort();
        }
    }

    fn request_click(&mut self, ctx: &egui::Context) {
        let Some([x, y]) = self.screenshoter.target else {
            return;
        };
        self.screenshoter.click_error = None;
        let client = self.client.clone();
        let ctx = ctx.clone();
        let (sender, result) = oneshot::channel();
        let task = self.rt.spawn(async move {
            let result = client.click_at_position(x, y).await.map_err(Into::into);
            let _ = sender.send(result);
            ctx.request_repaint();
        });
        self.screenshoter.pending_click = Some(PendingRequest {
            result,
            task: task.abort_handle(),
        });
    }

    fn request_screenshot(&mut self, ctx: &egui::Context) {
        if self.screenshoter.pending.is_some() {
            return;
        }
        self.screenshoter.error = None;
        self.screenshoter.click_error = None;

        let client = self.client.clone();
        let ctx = ctx.clone();
        let max_side = ctx.input(|input| input.max_texture_side) as u32;
        let (sender, result) = oneshot::channel();
        let task = self.rt.spawn(async move {
            let screenshot = async {
                let response = client.invoke_operation(&OperationType(4), None).await?;
                let bytes = response.bytes().await?;
                tokio::task::spawn_blocking(move || decode_screenshot(&bytes, max_side)).await?
            }
            .await;
            let _ = sender.send(screenshot);
            ctx.request_repaint();
        });
        self.screenshoter.pending = Some(PendingRequest {
            result,
            task: task.abort_handle(),
        });
    }
}

fn screenshot_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        ui.add_sized(
            SCREENSHOT_BUTTON_SIZE,
            egui::Button::new(label).wrap_mode(egui::TextWrapMode::Truncate),
        )
    })
    .inner
}

fn parse_file_offer(response: &str) -> anyhow::Result<Option<Uuid>> {
    let mut data = Vec::new();
    for line in response.lines() {
        if line.is_empty() && !data.is_empty() {
            if data == [""] {
                // ASP.NET Core formats a null SSE item as an empty data field.
                return Ok(None);
            }
            return Ok(serde_json::from_str(&data.join("\n"))?);
        }
        if let Some(value) = line.strip_prefix("data:") {
            data.push(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    anyhow::bail!("No complete file offer event")
}

fn screenshot_pixel(
    rect: egui::Rect,
    pos: egui::Pos2,
    [width, height]: [u32; 2],
) -> Option<[u32; 2]> {
    if width == 0 || height == 0 || !rect.is_positive() || !rect.contains(pos) {
        return None;
    }
    let offset = pos - rect.min;
    Some([
        ((f64::from(offset.x) / f64::from(rect.width()) * f64::from(width)) as u32).min(width - 1),
        ((f64::from(offset.y) / f64::from(rect.height()) * f64::from(height)) as u32)
            .min(height - 1),
    ])
}

fn decode_screenshot(bytes: &[u8], max_side: u32) -> anyhow::Result<Screenshot> {
    let image = image::load_from_memory(bytes)?;
    let source_size = [image.width(), image.height()];
    let image = if image.width().max(image.height()) > max_side {
        image.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(Screenshot {
        image: ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
        source_size,
    })
}

fn parse_server_address(address: &str) -> Result<String, &'static str> {
    const INVALID_ADDRESS: &str = "Enter a valid server IP address or HTTP(S) URL.";
    let address = address.trim();
    let url = match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => format!("http://{ip}:5000"),
        Ok(IpAddr::V6(ip)) => format!("http://[{ip}]:5000"),
        Err(_) if address.contains("://") => address.to_owned(),
        Err(_) if address.parse::<std::net::SocketAddr>().is_ok() => format!("http://{address}"),
        Err(_) => return Err(INVALID_ADDRESS),
    };
    let url = reqwest::Url::parse(&url).map_err(|_| INVALID_ADDRESS)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(INVALID_ADDRESS);
    }

    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        SCREENSHOT_BUTTON_SIZE, ScreenshoterView, decode_screenshot, egui, parse_file_offer,
        parse_server_address, screenshot_button, screenshot_pixel,
    };

    #[test]
    fn screenshot_controls_have_the_same_fixed_size() {
        egui::__run_test_ui(|ui| {
            for (label, enabled) in [
                ("Back", true),
                ("Settings", true),
                ("Refresh", true),
                ("Click", false),
            ] {
                let button = screenshot_button(ui, label, enabled);
                assert_eq!(button.rect.size(), egui::Vec2::from(SCREENSHOT_BUTTON_SIZE));
                assert_eq!(button.enabled(), enabled);
            }
        });
    }

    #[test]
    fn refresh_retains_target_unless_the_source_size_changes() {
        let mut view = ScreenshoterView::default();
        view.set_source_size([1920, 1080]);
        view.target = Some([100, 200]);
        view.set_source_size([1920, 1080]);
        assert_eq!(view.target, Some([100, 200]));
        view.set_source_size([1280, 720]);
        assert_eq!(view.target, None);
    }

    #[test]
    fn reads_file_offer_after_sse_keepalive() {
        let response = concat!(
            ": keepalive\r\n\r\n",
            "data: \"dc5aba61-36ff-4545-978f-fe8c4f4922db\"\r\n\r\n"
        );
        assert_eq!(
            parse_file_offer(response).unwrap().unwrap().to_string(),
            "dc5aba61-36ff-4545-978f-fe8c4f4922db"
        );
    }

    #[test]
    fn empty_or_null_file_offer_is_cancellation() {
        for response in ["data: \n\n", "data: null\n\n"] {
            assert_eq!(parse_file_offer(response).unwrap(), None);
        }
    }

    #[test]
    fn rejects_invalid_or_incomplete_file_offer() {
        assert!(parse_file_offer("data: \"not a uuid\"\n\n").is_err());
        assert!(parse_file_offer("data: null\n").is_err());
    }

    #[test]
    fn screenshot_respects_texture_limit_and_keeps_aspect_ratio() {
        let image = image::DynamicImage::new_rgba8(8, 4);
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert_eq!(
            decode_screenshot(png.get_ref(), 8).unwrap().image.size,
            [8, 4]
        );
        let resized = decode_screenshot(png.get_ref(), 4).unwrap();
        assert_eq!(resized.image.size, [4, 2]);
        assert_eq!(resized.source_size, [8, 4]);
        assert!(decode_screenshot(b"not an image", 4).is_err());
    }

    #[test]
    fn click_maps_display_rect_to_original_pixels_and_stays_in_bounds() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(400.0, 200.0));
        let source_size = [1920, 960];
        assert_eq!(screenshot_pixel(rect, rect.min, source_size), Some([0, 0]));
        assert_eq!(
            screenshot_pixel(rect, rect.center(), source_size),
            Some([960, 480])
        );
        assert_eq!(
            screenshot_pixel(rect, rect.max, source_size),
            Some([1919, 959])
        );
        assert_eq!(
            screenshot_pixel(rect, egui::pos2(9.0, 20.0), source_size),
            None
        );
        assert_eq!(screenshot_pixel(rect, rect.min, [0, 960]), None);
        assert_eq!(
            screenshot_pixel(
                egui::Rect::from_min_max(rect.min, rect.min),
                rect.min,
                source_size
            ),
            None
        );
    }

    #[test]
    fn accepts_ip_addresses_and_http_urls() {
        for (input, expected) in [
            (" 192.168.1.13 ", "http://192.168.1.13:5000"),
            ("192.168.1.13:8080", "http://192.168.1.13:8080"),
            ("::1", "http://[::1]:5000"),
            ("[::1]:8080", "http://[::1]:8080"),
            ("https://server.example/api/", "https://server.example/api"),
        ] {
            assert_eq!(
                parse_server_address(input).as_deref(),
                Ok(expected),
                "{input}"
            );
        }
    }

    #[test]
    fn rejects_invalid_server_addresses() {
        for input in ["", "192.168.1.999", "127.0.0.1:65536", "ftp://127.0.0.1"] {
            assert!(parse_server_address(input).is_err(), "{input}");
        }
    }

    #[test]
    fn rejects_server_urls_with_user_info_query_or_fragment() {
        for input in [
            "https://user@server.example",
            "https://server.example/api?mode=test",
            "https://server.example/api#section",
        ] {
            assert!(parse_server_address(input).is_err(), "{input}");
        }
    }
}

fn show_result(r: Result<(), anyhow::Error>, ok_perfix: impl AsRef<str>) {
    println!(
        "{:?}",
        match r {
            Ok(ok) => format!("{}{:?}", ok_perfix.as_ref(), ok),
            Err(err) => err
                .downcast_ref::<String>()
                .cloned()
                .or(Some(String::from("Cant downcast error")))
                .unwrap(),
        }
    );
}

trait FileDialogMyExt {
    fn on_android<T>(self, execute: T) -> Self
    where
        T: Fn(FileDialog) -> FileDialog;
    fn with_default_path(self) -> Self;
}
impl FileDialogMyExt for FileDialog {
    #[inline]
    fn on_android<T>(self, #[allow(unused_variables)] execute: T) -> Self
    where
        T: Fn(FileDialog) -> FileDialog,
    {
        #[cfg(target_os = "android")]
        return execute(self);
        #[cfg(not(target_os = "android"))]
        return self;
    }
    #[inline]
    fn with_default_path(self) -> Self {
        self.on_android(|x| x.initial_directory("/sdcard/Download".into()))
    }
}

trait MyInto<T> {
    fn as_new_arc_mutex(self) -> Arc<Mutex<T>>;
}
impl<T> MyInto<T> for T {
    fn as_new_arc_mutex(self) -> Arc<Mutex<T>> {
        Arc::new(Mutex::new(self))
    }
}
trait ProcessAtomic<T> {
    fn process_atomic(&self, process: impl FnOnce(&mut T));
}
impl<T> ProcessAtomic<T> for Arc<Mutex<T>> {
    #[track_caller]
    fn process_atomic(&self, process: impl FnOnce(&mut T)) {
        process(&mut *self.lock().unwrap());
        // TODO: Log lock error
    }
}
