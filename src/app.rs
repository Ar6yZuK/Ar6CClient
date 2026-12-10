use std::{
    borrow::Cow,
    fs::File,
    io::Write,
    path::PathBuf,
    sync::{Arc, LockResult, Mutex, MutexGuard},
};

use bytes::Bytes;
use eframe::egui::{
    CentralPanel, ImageSource, Sense, Spinner,
    load::{self},
};
use eframe::egui::{
    ImageSize,
    load::{BytesPoll, LoadError},
};
use egui_file_dialog::FileDialog;
use reqwest::header::CONTENT_DISPOSITION;
use uuid::Uuid;

use super::client::{Client, types::OperationType};

pub struct MyApp {
    client: Arc<Client>,
    file_dialog: egui_file_dialog::FileDialog,
    rt: tokio::runtime::Runtime,
    file_name_to_save: Arc<Mutex<Option<String>>>,
    picking_file: Arc<Mutex<bool>>,
    path_to_saved_file: Arc<Mutex<Option<std::path::PathBuf>>>,
    file_data: Arc<Mutex<Option<Bytes>>>,
    screenshoter: ScreenshoterView,
    current_page: Arc<Mutex<PageType>>,
}
#[derive(PartialEq)]
enum PageType {
    Main,
    Screenshot,
}
pub struct ScreenshoterView {
    is_loading: Arc<Mutex<bool>>,
    current: Arc<Mutex<Option<Screenshot>>>,
    counter: u16,
}
struct Screenshot {
    id: u16,
    bytes: Arc<[u8]>,
}

impl eframe::App for MyApp {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, _frame: &mut eframe::Frame) {
        let frame = eframe::egui::Frame::default().inner_margin(eframe::egui::Margin {
            left: 10,
            right: 10,
            top: 25,
            bottom: 25,
        }); // margin for better working on android

        CentralPanel::default().frame(frame).show(ui, |ui| {
            let screenshot = Arc::clone(&self.screenshoter.current);
            if let Ok(mut screenshot_mutex) = screenshot.lock()
                && let Some(screenshot) = &*screenshot_mutex
            {
                let mut show_loading_spinner = false;

                let screenshot_uri = get_image_uri(screenshot.id);
                let bytes = if ui
                    .try_load_texture(
                        &screenshot_uri,
                        Default::default(),
                        ImageSize::default().hint(ui.available_size(), ui.pixels_per_point()),
                    )
                    .is_ok_and(|x| x.is_ready())
                    && let Ok(try_load_bytes) = ui.try_load_bytes(&screenshot_uri)
                {
                    let mut result_bytes = None;
                    match try_load_bytes {
                        BytesPoll::Ready {
                            size: _,
                            bytes,
                            mime: _,
                        } => {
                            // println!("Found cached bytes for id: {}", screenshot.id);
                            result_bytes = Some(bytes);
                        }
                        BytesPoll::Pending { size: _ } => {
                            println!("Bytes loading for id(never happened1): {}", screenshot.id);
                        }
                    }
                    result_bytes
                } else {
                    show_loading_spinner = true;
                    println!(
                        "Load cache bytes error or first load for id: {}",
                        screenshot.id
                    );
                    None
                };

                let mut screenshot_uri = screenshot_uri;
                let bytes = if let Some(bytes) = bytes {
                    Some(bytes)
                } else {
                    // if current image isnt cached show previous and cache current
                    if let Err(bytes_error) = ui.try_load_bytes(&screenshot_uri)
                        && matches!(bytes_error, LoadError::Loading { 0: _ })
                    {
                        // do not cached previous
                        println!("Caching screenshot: {}", screenshot.id);
                        ui.include_bytes(screenshot_uri.clone(), screenshot.bytes.clone());
                    }

                    let previous_screenshot_id = screenshot.id - 1;
                    if previous_screenshot_id == 0 {
                        // if first screenshot request
                        show_loading_spinner = false;
                        screenshot_uri = get_image_uri(0);
                        Some(load::Bytes::Static(include_bytes!(
                            "assets/loading_screenshot.gif"
                        )))
                    } else {
                        screenshot_uri = get_image_uri(previous_screenshot_id);
                        if let Ok(bytes) = ui.try_load_bytes(&screenshot_uri) {
                            match bytes {
                                BytesPoll::Ready {
                                    size: _,
                                    bytes,
                                    mime: _,
                                } => {
                                    println!(
                                        "Showing previous screenshot: {}",
                                        previous_screenshot_id
                                    );
                                    show_loading_spinner = true;
                                    Some(bytes)
                                }
                                BytesPoll::Pending { size: _ } => {
                                    println!(
                                        "Bytes loading for id(never happened2): {}",
                                        previous_screenshot_id
                                    );
                                    None
                                }
                            }
                        } else {
                            println!(
                                "Cant find previous cached image for: {}",
                                previous_screenshot_id
                            );
                            None
                        }
                    }
                };

                if let Some(bytes) = bytes {
                    println!("printing: {}", screenshot_uri);
                    let image_response = ui
                        .image(ImageSource::Bytes {
                            uri: Cow::Owned(screenshot_uri),
                            bytes,
                        })
                        .interact(Sense::click());
                    if show_loading_spinner {
                        let spinner = Spinner::new();
                        let slider_size = ui.style().spacing.interact_size.y;
                        let image_right_top = image_response.interact_rect.right_top();
                        let slider_left = image_right_top.x - slider_size;
                        let slider_bottom = image_right_top.y - slider_size;
                        spinner.paint_at(
                            ui,
                            eframe::egui::Rect {
                                min: eframe::egui::Pos2 {
                                    x: slider_left,
                                    y: slider_bottom,
                                },
                                max: image_right_top,
                            },
                        ); // screenshot loading indicator
                    }

                    if image_response.clicked() {
                        // ui.forget_all_images(); // Clear previous chached screenshots
                        self.request_screenshot();
                    };
                } else {
                    ui.label("Some error occured or cache expired");
                };

                let escape_pressed = ui.input(|i| i.key_pressed(eframe::egui::Key::Escape));
                if escape_pressed {
                    *screenshot_mutex = None;
                    self.screenshoter.is_loading.set_if_unpoisoned(false);
                    self.current_page.set_atomic(PageType::Main);
                    ui.forget_all_images();
                    return;
                }

                return;
            }

            self.receive_file_from_client_button(ui);

            if ui.button("Open screenshoter").clicked() {
                self.request_screenshot();
            }
        });
    }
}

#[inline]
fn get_image_uri(screenshot_id: u16) -> String {
    format!("{}{}{}", "bytes://", screenshot_id, ".jpeg")
}

impl MyApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);

        Self {
            client: Arc::new(Client::new("http://192.168.1.10:5000")), // Your server address here(Ar6CServer)
            file_dialog: egui_file_dialog::FileDialog::new()
                .on_android(|x| x.initial_directory("/sdcard/Download".into())),
            rt: tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap(),
            file_name_to_save: None.as_new_arc_mutex(),
            picking_file: false.as_new_arc_mutex(),
            path_to_saved_file: None.as_new_arc_mutex(),
            file_data: None.as_new_arc_mutex(),
            screenshoter: ScreenshoterView {
                current: None.as_new_arc_mutex(),
                counter: 0,
                is_loading: false.as_new_arc_mutex(),
            },
            current_page: PageType::Main.as_new_arc_mutex(), // Do not trust this fully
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
            let client = Arc::clone(&self.client);
            let file_name_to_save = Arc::clone(&self.file_name_to_save);
            let picking_file = Arc::clone(&self.picking_file);
            let file_data = Arc::clone(&self.file_data);

            let f = async move || -> anyhow::Result<()> {
                const RECEIVE_FILE_TO_CLIENT_OPERATION: &OperationType = &OperationType(6); // See Ar6C\Ar6CLibrary\V1\OperationType.cs enum
                let request_file_response = client
                    .invoke_operation(RECEIVE_FILE_TO_CLIENT_OPERATION, None)
                    .await?;

                let response_text = request_file_response.text().await?;
                println!("{}", response_text);
                let text = response_text
                    .trim_start_matches("data: \"")
                    .trim_end()
                    .trim_end_matches("\""); // trim `data: \"\"\n`. To get guid
                println!("trimmed: {}", text);
                let uuid = Uuid::parse_str(text)?;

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

                Ok(())
            };

            self.rt.spawn(async move {
                let r = f().await;
                show_result(r, "File Received");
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
    fn request_screenshot(&mut self) {
        println!("Requesting new screenshot");
        self.screenshoter.is_loading.set_if_unpoisoned(true);
        let screenshot_id = self.screenshoter.counter + 1;
        self.screenshoter.counter = screenshot_id;

        let screenshot = Arc::clone(&self.screenshoter.current);
        let client = Arc::clone(&self.client);
        let is_loading = Arc::clone(&self.screenshoter.is_loading);
        let current_page = Arc::clone(&self.current_page);

        let request_screenshot = async move || -> anyhow::Result<()> {
            current_page.set_atomic(PageType::Screenshot); // If any error occur in this method current_page does not change automatically! Do not trust this fully
            ensure_screenshot_page(&current_page)?;
            let response = client.invoke_operation(&OperationType(4), None).await?;
            ensure_screenshot_page(&current_page)?;
            let response_bytes = response.bytes().await?;
            ensure_screenshot_page(&current_page)?;
            let bytes: Arc<[u8]> = Arc::from(response_bytes.as_ref());
            if let Ok(mut screenshot) = screenshot.lock() {
                *screenshot = Some(Screenshot {
                    bytes,
                    id: screenshot_id,
                });
                is_loading.set_if_unpoisoned(false);
            }

            Ok(())
        };
        self.rt.spawn(async move {
            let r = request_screenshot().await;
            show_result(r, format!("Screenshot received with id: {screenshot_id}"));
        });
    }
}

fn ensure_screenshot_page(current_page: &Arc<Mutex<PageType>>) -> anyhow::Result<()> {
    if current_page.is_not_equals(&PageType::Screenshot) {
        anyhow::bail!("Cancelled by user");
    }
    Ok(())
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
}

trait MyInto<T> {
    fn as_new_arc_mutex(self) -> Arc<Mutex<T>>;
}
impl<T> MyInto<T> for T {
    fn as_new_arc_mutex(self) -> Arc<Mutex<T>> {
        Arc::new(Mutex::new(self))
    }
}
trait IsEquals<T> {
    fn is_equals(&self, equals_to: T) -> bool;
    fn is_not_equals(&self, not_equals_to: T) -> bool;
}
// impl<T> IsEquals<&T> for Arc<Mutex<T>> where T : for<'a> std::cmp::PartialEq<&'a T> {
// 	fn is_equals(&self, equals_to: &T) -> bool {
// 		self.lock().is_ok_and(|x| *x == equals_to)
// 	}

// 	fn is_not_equals(&self, not_equals_to: &T) -> bool {
// 		self.lock().is_ok_and(|x| *x != not_equals_to)
// 	}
// }
impl IsEquals<&PageType> for Arc<Mutex<PageType>> {
    fn is_equals(&self, equals_to: &PageType) -> bool {
        self.lock().is_equals(equals_to)
    }

    fn is_not_equals(&self, not_equals_to: &PageType) -> bool {
        self.lock().is_not_equals(not_equals_to)
    }
}
impl IsEquals<&PageType> for LockResult<MutexGuard<'_, PageType>> {
    fn is_equals(&self, equals_to: &PageType) -> bool {
        self.as_ref().is_ok_and(|x| **x == *equals_to)
    }
    fn is_not_equals(&self, not_equals_to: &PageType) -> bool {
        self.as_ref().is_ok_and(|x| **x != *not_equals_to)
    }
}
trait SetAtomic<T> {
    fn set_atomic(&self, to_set: T);
    fn set_if_unpoisoned(&self, to_set: T);
}

impl<T> SetAtomic<T> for Arc<Mutex<T>> {
    #[track_caller]
    fn set_atomic(&self, to_set: T) {
        *self.lock().unwrap() = to_set;
    }

    fn set_if_unpoisoned(&self, to_set: T) {
        if let Ok(mut lock) = self.lock() {
            *lock = to_set;
        }
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
