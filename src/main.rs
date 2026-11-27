use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, RichText, Vec2};
use reqwest::blocking::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};

mod icons;

const API: &str = "https://api.github.com";
const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const STATUS_PANEL_MIN_HEIGHT: f32 = 104.0;
const STATUS_PANEL_FRAME_INSET: f32 = 18.0;
const POLLING_STORAGE_KEY: &str = "pages_watch_polling_enabled";

#[derive(Default, Deserialize, Serialize)]
struct User {
    login: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Repo {
    full_name: String,
    name: String,
    private: bool,
    html_url: String,
    description: Option<String>,
    #[serde(default)]
    has_pages: bool,
}

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: Option<u64>,
    expires_in: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct PagesSite {
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct PagesBuild {
    status: String,
    commit: Option<String>,
    updated_at: Option<String>,
    error: Option<BuildError>,
}

#[derive(Deserialize)]
struct CommitResponse {
    commit: CommitDetails,
}

#[derive(Deserialize)]
struct CommitDetails {
    message: String,
}

#[derive(Deserialize)]
struct BuildError {
    message: Option<String>,
}

struct PagesStatus {
    status: String,
    commit: Option<String>,
    commit_title: Option<String>,
    updated_at: Option<String>,
    url: Option<String>,
    error: Option<String>,
}

enum Message {
    LoginStarted {
        code: String,
        url: String,
        expires: u64,
    },
    LoginFinished(Result<(String, String), String>),
    ReposLoaded(Result<Vec<Repo>, String>),
    StatusLoaded(Result<PagesStatus, String>),
}

struct PagesWatch {
    client_id: String,
    polling_enabled: bool,
    token: Option<String>,
    login: Option<String>,
    user_code: Option<String>,
    verify_url: String,
    repos: Vec<Repo>,
    selected: Option<String>,
    status: Option<PagesStatus>,
    note: String,
    error: Option<String>,
    status_error: Option<String>,
    busy: bool,
    status_refreshing: bool,
    last_refresh: Option<Instant>,
    rx: Receiver<Message>,
    tx: Sender<Message>,
}

impl PagesWatch {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let client_id = cc
            .storage
            .and_then(|s| eframe::get_value::<String>(s, eframe::APP_KEY))
            .unwrap_or_default();
        let polling_enabled = cc
            .storage
            .and_then(|s| eframe::get_value::<bool>(s, POLLING_STORAGE_KEY))
            .unwrap_or(true);
        let (tx, rx) = mpsc::channel();
        Self {
            client_id,
            polling_enabled,
            token: None,
            login: None,
            user_code: None,
            verify_url: "https://github.com/login/device".into(),
            repos: Vec::new(),
            selected: None,
            status: None,
            note: "Connect your GitHub account".into(),
            error: None,
            status_error: None,
            busy: false,
            status_refreshing: false,
            last_refresh: None,
            rx,
            tx,
        }
    }

    fn start_login(&mut self) {
        let client_id = self.client_id.trim().to_owned();
        let tx = self.tx.clone();
        self.error = None;
        self.note = "Starting GitHub sign-in…".into();
        self.busy = true;
        thread::spawn(move || {
            let result = request_device_code(&client_id);
            match result {
                Ok(device) => {
                    let interval = device.interval.unwrap_or(5).max(1);
                    let _ = tx.send(Message::LoginStarted {
                        code: device.user_code,
                        url: device.verification_uri.clone(),
                        expires: device.expires_in,
                    });
                    let deadline = Instant::now() + Duration::from_secs(device.expires_in);
                    let mut delay = interval;
                    loop {
                        if Instant::now() >= deadline {
                            let _ = tx.send(Message::LoginFinished(Err(
                                "Sign-in code expired. Try again.".into(),
                            )));
                            break;
                        }
                        thread::sleep(Duration::from_secs(delay));
                        match poll_device_token(&client_id, &device.device_code) {
                            Ok(Some(token)) => {
                                match fetch_user(&token) {
                                    Ok(user) => {
                                        let _ = tx
                                            .send(Message::LoginFinished(Ok((token, user.login))));
                                    }
                                    Err(error) => {
                                        let _ = tx.send(Message::LoginFinished(Err(error)));
                                    }
                                }
                                break;
                            }
                            Ok(None) => {}
                            Err(error) if error == "slow_down" => delay += 5,
                            Err(error) => {
                                let message = match error.as_str() {
                                    "access_denied" => "GitHub sign-in was denied.".to_owned(),
                                    "expired_token" => {
                                        "Sign-in code expired. Try again.".to_owned()
                                    }
                                    _ => error,
                                };
                                let _ = tx.send(Message::LoginFinished(Err(message)));
                                break;
                            }
                        }
                    }
                }
                Err(error) => {
                    let _ = tx.send(Message::LoginFinished(Err(error)));
                }
            }
        });
    }

    fn load_repos(&mut self) {
        let Some(token) = self.token.clone() else {
            return;
        };
        let tx = self.tx.clone();
        self.busy = true;
        self.status_refreshing = false;
        self.error = None;
        self.note = "Loading repositories…".into();
        thread::spawn(move || {
            let _ = tx.send(Message::ReposLoaded(fetch_repos(&token)));
        });
    }

    fn load_status(&mut self) {
        let (Some(token), Some(full_name)) = (self.token.clone(), self.selected.clone()) else {
            return;
        };
        let cached_commit = self
            .status
            .as_ref()
            .and_then(|status| status.commit.clone());
        let cached_title = self
            .status
            .as_ref()
            .and_then(|status| status.commit_title.clone());
        let tx = self.tx.clone();
        self.busy = true;
        self.status_refreshing = true;
        self.status_error = None;
        self.error = None;
        self.note = "Checking Pages…".into();
        thread::spawn(move || {
            let _ = tx.send(Message::StatusLoaded(fetch_pages_status(
                &token,
                &full_name,
                cached_commit,
                cached_title,
            )));
        });
    }

    fn handle_messages(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::LoginStarted { code, url, expires } => {
                    self.user_code = Some(code);
                    self.verify_url = url;
                    self.note = format!("Code expires in {} min", (expires + 59) / 60);
                }
                Message::LoginFinished(Ok((token, login))) => {
                    self.token = Some(token);
                    self.login = Some(login);
                    self.user_code = None;
                    self.error = None;
                    self.load_repos();
                }
                Message::LoginFinished(Err(error)) => {
                    self.busy = false;
                    self.user_code = None;
                    self.error = Some(error);
                    self.note = "Sign-in didn’t complete".into();
                }
                Message::ReposLoaded(Ok(repos)) => {
                    self.busy = false;
                    self.status_refreshing = false;
                    self.repos = repos;
                    if self.repos.is_empty() {
                        self.note = "No repositories found".into();
                    } else {
                        let preferred = self
                            .repos
                            .iter()
                            .find(|r| r.has_pages)
                            .or(self.repos.first());
                        self.selected = preferred.map(|r| r.full_name.clone());
                        self.note = "Choose a repository".into();
                        self.load_status();
                    }
                }
                Message::ReposLoaded(Err(error)) => {
                    self.busy = false;
                    self.status_refreshing = false;
                    self.error = Some(error);
                }
                Message::StatusLoaded(Ok(status)) => {
                    self.busy = false;
                    self.status_refreshing = false;
                    self.status = Some(status);
                    self.last_refresh = Some(Instant::now());
                    self.error = None;
                    self.status_error = None;
                }
                Message::StatusLoaded(Err(error)) => {
                    self.busy = false;
                    self.status_refreshing = false;
                    self.status_error = Some(error);
                    self.last_refresh = Some(Instant::now());
                }
            }
        }
    }
}

impl eframe::App for PagesWatch {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.client_id);
        eframe::set_value(storage, POLLING_STORAGE_KEY, &self.polling_enabled);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_messages();
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(19, 20, 23);
        visuals.window_fill = Color32::from_rgb(25, 27, 30);
        visuals.extreme_bg_color = Color32::from_rgb(15, 16, 18);
        visuals.faint_bg_color = Color32::from_rgb(31, 33, 37);
        visuals.selection.bg_fill = Color32::from_rgb(0, 117, 255);
        visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(235, 236, 239);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(35, 37, 41);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(35, 37, 41);
        visuals.widgets.inactive.bg_stroke =
            egui::Stroke::new(1.0_f32, Color32::from_rgb(83, 86, 92));
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(0, 92, 202);
        visuals.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.0_f32, Color32::from_rgb(67, 145, 255));
        visuals.widgets.active.bg_fill = Color32::from_rgb(0, 117, 255);
        visuals.widgets.active.bg_stroke =
            egui::Stroke::new(1.0_f32, Color32::from_rgb(0, 117, 255));
        visuals.widgets.open.bg_fill = Color32::from_rgb(35, 37, 41);
        visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, Color32::from_rgb(83, 86, 92));
        ctx.set_visuals(visuals);
        if self.polling_enabled
            && self.token.is_some()
            && !self.busy
            && self.selected.is_some()
            && self
                .last_refresh
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(5))
        {
            self.load_status();
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(19, 20, 23))
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(25, 27, 30))
                    .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(83, 86, 92)))
                    .corner_radius(2.0)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| self.card(ui));
            });
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

impl PagesWatch {
    fn card(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("GITHUB PAGES")
                        .size(9.0)
                        .strong()
                        .color(Color32::from_rgb(167, 171, 178)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (label, color) = if self.token.is_some() {
                        ("CONNECTED", Color32::from_rgb(100, 195, 129))
                    } else {
                        ("OFFLINE", Color32::from_rgb(167, 171, 178))
                    };
                    icons::show(
                        ui,
                        if self.token.is_some() {
                            icons::Icon::CheckCircle
                        } else {
                            icons::Icon::CircleOff
                        },
                        11.0,
                        color,
                    );
                    ui.label(RichText::new(label).size(9.0).color(color));
                });
            });
            ui.add_space(8.0);
            if let Some(login) = self.login.clone() {
                let mut sign_out = false;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("@{}", abbreviate(&login, 18)))
                            .size(16.0)
                            .strong()
                            .color(Color32::from_rgb(240, 241, 244)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        sign_out = icons::text_button(
                            ui,
                            icons::Icon::LogOut,
                            "Sign out",
                            "Sign out of GitHub",
                            true,
                        )
                        .clicked();
                    });
                });
                if sign_out {
                    self.sign_out();
                }
            } else if self.token.is_none() {
                ui.label(
                    RichText::new("Your site, at a glance.")
                        .size(15.0)
                        .strong()
                        .color(Color32::from_rgb(240, 241, 244)),
                );
            }

            if let Some(code) = self.user_code.clone() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Enter this code on GitHub")
                        .size(11.0)
                        .color(Color32::GRAY),
                );
                ui.label(
                    RichText::new(code)
                        .size(25.0)
                        .strong()
                        .color(Color32::from_rgb(240, 241, 244)),
                );
                if ui.link("Open github.com/login/device ↗").clicked() {
                    let _ = open::that(&self.verify_url);
                }
                ui.label(
                    RichText::new("This window will connect when approved.")
                        .size(10.0)
                        .color(Color32::GRAY),
                );
            } else if self.token.is_none() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("One-time GitHub sign-in. Your token stays in memory.")
                        .size(11.0)
                        .color(Color32::from_rgb(167, 171, 178)),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Client ID").size(10.0).color(Color32::GRAY));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.client_id)
                            .hint_text("OAuth App client ID")
                            .desired_width(ui.available_width() - 60.0),
                    );
                });
                ui.add_space(8.0);
                let can_login = !self.client_id.trim().is_empty() && !self.busy;
                if ui
                    .add_enabled(
                        can_login,
                        egui::Button::new("Connect with GitHub")
                            .min_size(Vec2::new(ui.available_width(), 32.0)),
                    )
                    .clicked()
                {
                    self.start_login();
                }
                if self.client_id.trim().is_empty() {
                    ui.label(
                        RichText::new("Set up a GitHub OAuth App with Device Flow enabled.")
                            .size(9.0)
                            .color(Color32::GRAY),
                    );
                }
            } else {
                ui.add_space(2.0);
                let selected = self
                    .selected
                    .clone()
                    .unwrap_or_else(|| "Choose repository".into());
                egui::ComboBox::from_id_salt("repository_picker")
                    .selected_text(selected)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        let mut picked = None;
                        for repo in &self.repos {
                            let text = if repo.private {
                                format!("{} · private", repo.full_name)
                            } else {
                                repo.full_name.clone()
                            };
                            if ui
                                .selectable_label(
                                    self.selected.as_deref() == Some(&repo.full_name),
                                    text,
                                )
                                .clicked()
                            {
                                picked = Some(repo.full_name.clone());
                            }
                        }
                        if let Some(repo) = picked {
                            self.selected = Some(repo);
                            self.status = None;
                            self.status_error = None;
                            self.load_status();
                        }
                    });
                ui.add_space(6.0);
                self.status_panel(ui);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if icons::text_button(
                        ui,
                        icons::Icon::BookOpen,
                        "Repos",
                        "Reload the repository list from GitHub",
                        !self.busy,
                    )
                    .clicked()
                    {
                        self.load_repos();
                    }
                    ui.checkbox(&mut self.polling_enabled, "5s poll")
                        .on_hover_text("Automatically check deployment status every 5 seconds");
                });
            }
            if let Some(error) = &self.error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(error)
                        .size(10.0)
                        .color(Color32::from_rgb(176, 71, 62)),
                );
            }
        });
    }

    fn status_panel(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width().max(STATUS_PANEL_FRAME_INSET + 1.0);
        let content_width = (width - STATUS_PANEL_FRAME_INSET).max(1.0);
        let content_min_height = STATUS_PANEL_MIN_HEIGHT - STATUS_PANEL_FRAME_INSET;
        let mut refresh = false;
        let status = self.status.as_ref();
        let status_error = self.status_error.as_deref();
        let refreshing = self.status_refreshing;
        egui::Frame::new()
            .fill(Color32::from_rgb(31, 33, 37))
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(65, 68, 74)))
            .corner_radius(2.0)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |panel| {
                panel.set_min_width(content_width);
                panel.set_max_width(content_width);
                panel.set_min_height(content_min_height);
                let (status_icon, status_title, status_color) = if refreshing {
                    (
                        icons::Icon::Clock,
                        "Checking Pages…",
                        Color32::from_rgb(116, 177, 255),
                    )
                } else if status_error.is_some() {
                    (
                        icons::Icon::AlertTriangle,
                        "Refresh failed",
                        Color32::from_rgb(244, 115, 104),
                    )
                } else if let Some(status) = status {
                    match status.status.to_lowercase().as_str() {
                        "built" | "succeed" => (
                            icons::Icon::CheckCircle,
                            "Deployed",
                            Color32::from_rgb(100, 195, 129),
                        ),
                        "queued" => (
                            icons::Icon::Clock,
                            "Build queued",
                            Color32::from_rgb(226, 186, 91),
                        ),
                        "building" => (
                            icons::Icon::Clock,
                            "Building site",
                            Color32::from_rgb(226, 186, 91),
                        ),
                        "errored" | "failure" => (
                            icons::Icon::CircleX,
                            "Build failed",
                            Color32::from_rgb(244, 115, 104),
                        ),
                        "not_enabled" => (
                            icons::Icon::CircleOff,
                            "Pages is off",
                            Color32::from_rgb(167, 171, 178),
                        ),
                        _ => (
                            icons::Icon::CircleHelp,
                            "Status unavailable",
                            Color32::from_rgb(167, 171, 178),
                        ),
                    }
                } else {
                    (
                        icons::Icon::CircleHelp,
                        "No Pages build yet",
                        Color32::from_rgb(167, 171, 178),
                    )
                };
                panel.horizontal(|ui| {
                    if refreshing {
                        ui.add(egui::Spinner::new().size(14.0).color(status_color));
                    } else {
                        icons::show(ui, status_icon, 14.0, status_color);
                    }
                    ui.label(
                        RichText::new(status_title)
                            .size(14.0)
                            .strong()
                            .color(status_color),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        refresh = icons::button(
                            ui,
                            icons::Icon::RefreshCw,
                            "Refresh Pages status",
                            "Refresh Pages status",
                            !self.busy,
                        )
                        .clicked();
                    });
                });
                if let Some(error) = status_error {
                    panel.label(
                        RichText::new(abbreviate(error, 48))
                            .size(10.0)
                            .color(Color32::from_rgb(244, 150, 140)),
                    );
                } else if let Some(status) = status {
                    let detail = status
                        .error
                        .as_deref()
                        .or_else(|| {
                            status
                                .commit
                                .as_deref()
                                .map(|sha| if sha.len() > 7 { &sha[..7] } else { sha })
                        })
                        .unwrap_or("Latest Pages build");
                    panel.label(
                        RichText::new(detail)
                            .size(10.0)
                            .color(Color32::from_rgb(167, 171, 178)),
                    );
                    if let Some(title) = &status.commit_title {
                        panel.add(
                            egui::Label::new(
                                RichText::new(format!("Commit: {title}"))
                                    .size(10.0)
                                    .color(Color32::from_rgb(235, 236, 239)),
                            )
                            .wrap(),
                        );
                    }
                    if let Some(updated) = &status.updated_at {
                        panel.label(
                            RichText::new(format!("Updated {}", updated))
                                .size(9.0)
                                .color(Color32::from_rgb(145, 149, 156)),
                        );
                    }
                    if let Some(url) = &status.url {
                        panel.horizontal(|ui| {
                            let opened = ui.link("Open site").clicked();
                            icons::show(
                                ui,
                                icons::Icon::ExternalLink,
                                12.0,
                                Color32::from_rgb(79, 163, 255),
                            );
                            if opened {
                                let _ = open::that(url);
                            }
                        });
                    }
                } else {
                    panel.label(
                        RichText::new("The latest deployment state will appear here.")
                            .size(10.0)
                            .color(Color32::from_rgb(167, 171, 178)),
                    );
                }
            });
        if refresh {
            self.load_status();
        }
    }

    fn sign_out(&mut self) {
        self.token = None;
        self.login = None;
        self.repos.clear();
        self.selected = None;
        self.status = None;
        self.status_error = None;
        self.status_refreshing = false;
        self.note = "Signed out".into();
    }
}

fn http() -> Result<Client, String> {
    Client::builder()
        .user_agent("pages-watch/0.1.0")
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("Could not create GitHub connection: {e}"))
}

fn request_device_code(client_id: &str) -> Result<DeviceCode, String> {
    http()?
        .post(DEVICE_CODE_URL)
        .header("Accept", "application/json")
        .form(&[("client_id", client_id), ("scope", "repo read:user")])
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not start GitHub sign-in: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned an unreadable sign-in response: {e}"))
}

fn poll_device_token(client_id: &str, device_code: &str) -> Result<Option<String>, String> {
    let response: TokenResponse = http()?
        .post(TOKEN_URL)
        .header("Accept", "application/json")
        .form(&[
            ("client_id", client_id),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not check GitHub sign-in: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned an unreadable sign-in response: {e}"))?;
    if let Some(token) = response.access_token {
        return Ok(Some(token));
    }
    match response.error.as_deref() {
        Some("authorization_pending") => Ok(None),
        Some("slow_down") => Err("slow_down".into()),
        Some(code) => Err(response.error_description.unwrap_or_else(|| code.into())),
        None => Err("GitHub did not return an access token.".into()),
    }
}

fn github_get(token: &str, url: &str) -> Result<RequestBuilder, String> {
    Ok(http()?
        .get(url)
        .bearer_auth(token)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28"))
}

fn fetch_user(token: &str) -> Result<User, String> {
    github_get(token, &format!("{API}/user"))?
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not read your GitHub profile: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned an unreadable profile: {e}"))
}

fn fetch_repos(token: &str) -> Result<Vec<Repo>, String> {
    github_get(token, &format!("{API}/user/repos"))?
        .query(&[
            ("per_page", "100"),
            ("sort", "updated"),
            ("affiliation", "owner,collaborator,organization_member"),
        ])
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not load repositories: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned an unreadable repository list: {e}"))
}

fn fetch_pages_status(
    token: &str,
    full_name: &str,
    cached_commit: Option<String>,
    cached_title: Option<String>,
) -> Result<PagesStatus, String> {
    let (owner, repo) = full_name
        .split_once('/')
        .ok_or_else(|| "Invalid repository name.".to_owned())?;
    let base = format!("{API}/repos/{owner}/{repo}/pages");
    let site_response = github_get(token, &base)?
        .send()
        .map_err(|e| format!("Could not reach GitHub Pages: {e}"))?;
    if site_response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(PagesStatus {
            status: "not_enabled".into(),
            commit: None,
            commit_title: None,
            updated_at: None,
            url: None,
            error: None,
        });
    }
    let site: PagesSite = site_response
        .error_for_status()
        .map_err(|e| format!("Could not read Pages settings: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned an unreadable Pages response: {e}"))?;
    let build_response = github_get(token, &format!("{base}/builds/latest"))?
        .send()
        .map_err(|e| format!("Could not load the latest Pages build: {e}"))?;
    if build_response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(PagesStatus {
            status: "unknown".into(),
            commit: None,
            commit_title: None,
            updated_at: None,
            url: site.html_url,
            error: None,
        });
    }
    let build: PagesBuild = build_response
        .error_for_status()
        .map_err(|e| format!("Could not read the latest Pages build: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned an unreadable build response: {e}"))?;
    let commit_title = build.commit.as_deref().and_then(|sha| {
        if cached_commit.as_deref() == Some(sha) {
            cached_title
                .clone()
                .or_else(|| fetch_commit_title(token, owner, repo, sha).ok().flatten())
        } else {
            fetch_commit_title(token, owner, repo, sha).ok().flatten()
        }
    });
    Ok(PagesStatus {
        status: build.status,
        commit: build.commit,
        commit_title,
        updated_at: build.updated_at,
        url: site.html_url,
        error: build.error.and_then(|e| e.message),
    })
}

fn fetch_commit_title(
    token: &str,
    owner: &str,
    repo: &str,
    sha: &str,
) -> Result<Option<String>, String> {
    let url = format!("{API}/repos/{owner}/{repo}/commits/{sha}");
    let response: CommitResponse = github_get(token, &url)?
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not load deployed commit details: {e}"))?
        .json()
        .map_err(|e| format!("GitHub returned unreadable commit details: {e}"))?;
    let first_line = response
        .commit
        .message
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    if first_line.is_empty() {
        return Ok(None);
    }
    Ok(Some(first_line.to_owned()))
}

fn abbreviate(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > max_chars {
        format!(
            "{}…",
            chars[..max_chars.saturating_sub(1)]
                .iter()
                .collect::<String>()
        )
    } else {
        text.to_owned()
    }
}

fn main() -> eframe::Result {
    let icon = image::load_from_memory(include_bytes!("../assets/pages-watch-icon.png"))
        .expect("embedded Pages Watch icon is a valid PNG")
        .into_rgba8();
    let (icon_width, icon_height) = icon.dimensions();
    let options = eframe::NativeOptions {
        // Save the user's resized window and restore it on the next launch.
        persist_window: true,
        viewport: egui::ViewportBuilder::default()
            // Egui sizes are logical points; this is the default content size.
            .with_inner_size([200.0, 272.0])
            .with_resizable(true)
            .with_icon(egui::IconData {
                rgba: icon.into_raw(),
                width: icon_width,
                height: icon_height,
            }),
        ..Default::default()
    };
    eframe::run_native(
        "Pages Watch",
        options,
        Box::new(|cc| Ok(Box::new(PagesWatch::new(cc)))),
    )
}
