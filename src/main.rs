use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, RichText, Vec2};
use reqwest::blocking::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};

const API: &str = "https://api.github.com";
const DEVICE_CODE_URL: &str = "https://github.com/login/device/code";
const TOKEN_URL: &str = "https://github.com/login/oauth/access_token";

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
struct BuildError {
    message: Option<String>,
}

struct PagesStatus {
    status: String,
    commit: Option<String>,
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
    token: Option<String>,
    login: Option<String>,
    user_code: Option<String>,
    verify_url: String,
    repos: Vec<Repo>,
    selected: Option<String>,
    status: Option<PagesStatus>,
    note: String,
    error: Option<String>,
    busy: bool,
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
        let (tx, rx) = mpsc::channel();
        Self {
            client_id,
            token: None,
            login: None,
            user_code: None,
            verify_url: "https://github.com/login/device".into(),
            repos: Vec::new(),
            selected: None,
            status: None,
            note: "Connect your GitHub account".into(),
            error: None,
            busy: false,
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
        self.note = "Loading repositories…".into();
        thread::spawn(move || {
            let _ = tx.send(Message::ReposLoaded(fetch_repos(&token)));
        });
    }

    fn load_status(&mut self) {
        let (Some(token), Some(full_name)) = (self.token.clone(), self.selected.clone()) else {
            return;
        };
        let tx = self.tx.clone();
        self.busy = true;
        self.status = None;
        self.note = "Checking Pages…".into();
        thread::spawn(move || {
            let _ = tx.send(Message::StatusLoaded(fetch_pages_status(
                &token, &full_name,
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
                    self.error = Some(error);
                }
                Message::StatusLoaded(Ok(status)) => {
                    self.busy = false;
                    self.status = Some(status);
                    self.last_refresh = Some(Instant::now());
                    self.error = None;
                }
                Message::StatusLoaded(Err(error)) => {
                    self.busy = false;
                    self.error = Some(error);
                    self.last_refresh = Some(Instant::now());
                }
            }
        }
    }
}

impl eframe::App for PagesWatch {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.client_id);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_messages();
        if self.token.is_some()
            && !self.busy
            && self.selected.is_some()
            && self
                .last_refresh
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.load_status();
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(247, 247, 242))
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("↗  PAGES WATCH")
                            .size(11.0)
                            .strong()
                            .color(Color32::from_rgb(91, 98, 87)),
                    );
                    ui.add_space(9.0);
                    egui::Frame::new()
                        .fill(Color32::WHITE)
                        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(231, 231, 224)))
                        .corner_radius(14.0)
                        .inner_margin(egui::Margin::same(15))
                        .show(ui, |ui| self.card(ui));
                });
            });
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

impl PagesWatch {
    fn card(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(242.0);
        ui.set_max_width(242.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("GITHUB PAGES")
                        .size(9.0)
                        .strong()
                        .color(Color32::from_rgb(126, 130, 121)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (label, color) = if self.token.is_some() {
                        ("CONNECTED", Color32::from_rgb(45, 148, 85))
                    } else {
                        ("OFFLINE", Color32::from_rgb(151, 154, 146))
                    };
                    ui.label(RichText::new(format!("● {label}")).size(9.0).color(color));
                });
            });
            ui.add_space(8.0);
            if let Some(login) = &self.login {
                ui.label(
                    RichText::new(format!("@{login}"))
                        .size(19.0)
                        .strong()
                        .color(Color32::from_rgb(34, 37, 32)),
                );
            } else if self.token.is_none() {
                ui.label(
                    RichText::new("Your site, at a glance.")
                        .size(18.0)
                        .strong()
                        .color(Color32::from_rgb(34, 37, 32)),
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
                        .monospace()
                        .strong()
                        .color(Color32::from_rgb(34, 37, 32)),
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
                        .color(Color32::from_rgb(117, 121, 112)),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Client ID").size(10.0).color(Color32::GRAY));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.client_id)
                            .hint_text("OAuth App client ID")
                            .desired_width(151.0),
                    );
                });
                ui.add_space(8.0);
                let can_login = !self.client_id.trim().is_empty() && !self.busy;
                if ui
                    .add_enabled(
                        can_login,
                        egui::Button::new("Connect with GitHub").min_size(Vec2::new(242.0, 32.0)),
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
                    .width(242.0)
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
                            self.load_status();
                        }
                    });
                ui.add_space(6.0);
                self.status_panel(ui);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("↻ Refresh"))
                        .clicked()
                    {
                        self.load_status();
                    }
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Repos"))
                        .clicked()
                    {
                        self.load_repos();
                    }
                    if ui.button("Sign out").clicked() {
                        self.token = None;
                        self.login = None;
                        self.repos.clear();
                        self.selected = None;
                        self.status = None;
                        self.note = "Signed out".into();
                    }
                });
            }
            if let Some(error) = &self.error {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(error)
                        .size(10.0)
                        .color(Color32::from_rgb(176, 71, 62)),
                );
            } else if self.busy {
                ui.add_space(3.0);
                ui.label(RichText::new(&self.note).size(10.0).color(Color32::GRAY));
            }
        });
    }

    fn status_panel(&self, ui: &mut egui::Ui) {
        let Some(status) = &self.status else {
            ui.group(|ui| {
                ui.set_min_width(240.0);
                ui.label(
                    RichText::new(if self.busy {
                        &self.note
                    } else {
                        "No Pages build yet"
                    })
                    .size(13.0)
                    .strong(),
                );
                ui.label(
                    RichText::new("The latest deployment state will appear here.")
                        .size(10.0)
                        .color(Color32::GRAY),
                );
            });
            return;
        };
        let status_lower = status.status.to_lowercase();
        let (title, color) = match status_lower.as_str() {
            "built" | "succeed" => ("Deployed", Color32::from_rgb(41, 139, 77)),
            "queued" => ("Build queued", Color32::from_rgb(176, 128, 42)),
            "building" => ("Building site", Color32::from_rgb(176, 128, 42)),
            "errored" | "failure" => ("Build failed", Color32::from_rgb(183, 70, 59)),
            "not_enabled" => ("Pages is off", Color32::from_rgb(116, 120, 111)),
            _ => ("Status unavailable", Color32::from_rgb(116, 120, 111)),
        };
        ui.group(|ui| {
            ui.set_min_width(240.0);
            ui.label(
                RichText::new(format!("● {title}"))
                    .size(14.0)
                    .strong()
                    .color(color),
            );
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
            ui.label(
                RichText::new(detail)
                    .size(10.0)
                    .color(Color32::from_rgb(116, 120, 111)),
            );
            if let Some(updated) = &status.updated_at {
                ui.label(
                    RichText::new(format!("Updated {}", updated))
                        .size(9.0)
                        .color(Color32::GRAY),
                );
            }
            if let Some(url) = &status.url {
                if ui.link("Open site ↗").clicked() {
                    let _ = open::that(url);
                }
            }
        });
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

fn fetch_pages_status(token: &str, full_name: &str) -> Result<PagesStatus, String> {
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
    Ok(PagesStatus {
        status: build.status,
        commit: build.commit,
        updated_at: build.updated_at,
        url: site.html_url,
        error: build.error.and_then(|e| e.message),
    })
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([300.0, 300.0])
            .with_min_inner_size([300.0, 300.0])
            .with_max_inner_size([300.0, 300.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "Pages Watch",
        options,
        Box::new(|cc| Ok(Box::new(PagesWatch::new(cc)))),
    )
}
