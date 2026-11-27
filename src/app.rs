use crate::api::{Agent, AuditEvent, Client, Credentials, KeyKind, Policy, SecretMeta, Vault};
use crate::config::Settings;
use crate::theme::{self, Role, chip, dialog, field_label, segmented};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    Access,
    Rules,
    Activity,
    Details,
}

pub enum Msg {
    Connected(Result<(Client, Vec<Vault>, Vec<Agent>), String>),
    Agents(Vec<Agent>),
    Data { policies: Vec<(String, Policy)>, secrets: HashMap<String, Vec<SecretMeta>> },
    Feed { agent: String, events: Vec<AuditEvent> },
    Key { name: String, key: String },
    Info(String),
    Error(String),
    Reload,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

#[derive(Clone)]
pub enum Confirm {
    Kill(String),
    Rotate(String),
    Delete(String),
}

pub struct NewAgent {
    pub name: String,
    pub description: String,
    pub vaults: HashSet<String>,
    pub pattern: String,
    pub read: bool,
    pub write: bool,
    pub expiry: Expiry,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Expiry {
    Never,
    Hour,
    Day,
    Week,
}

impl Expiry {
    pub fn at(self) -> Option<String> {
        let d = match self {
            Expiry::Never => return None,
            Expiry::Hour => chrono::Duration::hours(1),
            Expiry::Day => chrono::Duration::days(1),
            Expiry::Week => chrono::Duration::days(7),
        };
        Some((chrono::Utc::now() + d).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    }
}

pub struct RuleForm {
    pub vault: String,
    pub pattern: String,
    pub perms: [bool; 4], // read write delete list
    pub deny: bool,
    pub priority: i64,
    pub expiry: Expiry,
}

pub const PERMS: [&str; 4] = ["read", "write", "delete", "list"];

pub struct Account {
    pub open: bool,
    pub key: String,
    pub error: Option<String>,
    pub busy: bool,
}

pub struct App {
    pub settings: Settings,
    pub client: Option<Arc<Mutex<Client>>>,
    pub account: Account,
    pub tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub ctx: egui::Context,
    pub busy: usize,

    pub vaults: Vec<Vault>,
    pub agents: Vec<Agent>,
    pub policies: Vec<(String, Policy)>,
    pub secrets: HashMap<String, Vec<SecretMeta>>,
    pub feed: HashMap<String, Vec<AuditEvent>>,
    pub seen: HashMap<String, Instant>,
    last_poll: Option<Instant>,

    pub selected: Option<String>,
    pub filter: String,
    pub tab: Tab,
    pub test_path: String,
    pub new_agent: Option<NewAgent>,
    pub rule: Option<RuleForm>,
    pub confirm: Option<Confirm>,
    pub shown_key: Option<(String, String, bool)>,
    pub toast: Option<Toast>,
    sized: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let settings = Settings::load();
        theme::apply(&cc.egui_ctx, settings.seed, settings.dark);
        let (tx, rx) = channel();
        let mut app = Self {
            settings,
            client: None,
            account: Account { open: false, key: String::new(), error: None, busy: false },
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            busy: 0,
            vaults: vec![],
            agents: vec![],
            policies: vec![],
            secrets: HashMap::new(),
            feed: HashMap::new(),
            seen: HashMap::new(),
            last_poll: None,
            selected: None,
            filter: String::new(),
            tab: Tab::Access,
            test_path: String::new(),
            new_agent: None,
            rule: None,
            confirm: None,
            shown_key: None,
            toast: None,
            sized: false,
        };
        let env_key = std::env::var("ONECLAW_API_KEY").ok().filter(|k| !k.trim().is_empty());
        match env_key.or_else(|| (app.settings.remember && !app.settings.api_key.is_empty()).then(|| app.settings.api_key.clone())) {
            Some(k) => app.connect(k, false),
            None => app.account.open = true,
        }
        app
    }

    pub fn info(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: false, at: Instant::now() });
    }

    pub fn error(&mut self, t: impl Into<String>) {
        self.toast = Some(Toast { text: t.into(), error: true, at: Instant::now() });
    }

    pub fn vault_name(&self, id: &str) -> String {
        self.vaults.iter().find(|v| v.id == id).map(|v| v.name.clone()).unwrap_or_else(|| id.chars().take(8).collect())
    }

    pub fn agent(&self, id: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    /// policies that apply to this agent, with their vault id
    pub fn agent_policies(&self, id: &str) -> Vec<&(String, Policy)> {
        self.policies.iter().filter(|(_, p)| p.principal_type == "agent" && p.principal_id == id).collect()
    }

    /// vaults the agent can reach: its bound vaults, or every vault it has a policy in
    pub fn agent_vaults(&self, a: &Agent) -> Vec<String> {
        let mut v: Vec<String> = a.vault_ids.clone();
        for (vid, _) in self.agent_policies(&a.id) {
            if !v.contains(vid) {
                v.push(vid.clone());
            }
        }
        v
    }

    // --- api plumbing ---

    pub fn connect(&mut self, key: String, from_form: bool) {
        if from_form {
            self.settings.api_key = if self.settings.remember { key.trim().to_string() } else { String::new() };
            self.settings.save();
        }
        self.account.busy = true;
        self.account.error = None;
        let creds = Credentials {
            base_url: std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| self.settings.base_url.trim().to_string()),
            kind: if key.trim().starts_with("ocv_") { KeyKind::Agent } else { self.settings.kind },
            api_key: key.trim().to_string(),
            agent_id: None,
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let mut c = Client::new(creds);
            let r = c.login().and_then(|_| {
                let v = c.vaults()?;
                let a = c.agents()?;
                Ok((v, a))
            });
            let _ = tx.send(Msg::Connected(r.map(|(v, a)| (c, v, a))));
            ctx.request_repaint();
        });
    }

    pub fn bg(&mut self, f: impl FnOnce(&mut Client) -> Vec<Msg> + Send + 'static) {
        let Some(c) = self.client.clone() else { return };
        self.busy += 1;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let msgs = f(&mut c.lock().unwrap());
            for m in msgs {
                let _ = tx.send(m);
            }
            let _ = tx.send(Msg::Info(String::new())); // marks the job done
            ctx.request_repaint();
        });
    }

    pub fn reload(&mut self) {
        let vaults: Vec<String> = self.vaults.iter().map(|v| v.id.clone()).collect();
        self.bg(move |c| {
            let mut policies = vec![];
            let mut secrets = HashMap::new();
            for v in vaults {
                match c.policies(&v) {
                    Ok(ps) => policies.extend(ps.into_iter().map(|p| (v.clone(), p))),
                    Err(e) => return vec![Msg::Error(e)],
                }
                if let Ok(s) = c.secrets(&v) {
                    secrets.insert(v, s);
                }
            }
            let mut out = vec![Msg::Data { policies, secrets }];
            if let Ok(a) = c.agents() {
                out.push(Msg::Agents(a));
            }
            out
        });
    }

    pub fn poll_feed(&mut self, id: String) {
        self.last_poll = Some(Instant::now());
        self.bg(move |c| match c.audit_by_actor(&id, 60) {
            Ok(mut events) => {
                events.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                vec![Msg::Feed { agent: id, events }]
            }
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn create_agent(&mut self, n: &NewAgent) {
        let name = n.name.trim().to_string();
        let body = json!({ "name": name, "description": n.description.trim(), "auth_method": "api_key", "skip_default_policy": true });
        let vaults: Vec<String> = n.vaults.iter().cloned().collect();
        let mut perms = vec![];
        if n.read {
            perms.push("read");
        }
        if n.write {
            perms.push("write");
        }
        let pattern = if n.pattern.trim().is_empty() { "**".to_string() } else { n.pattern.trim().to_string() };
        let expires = n.expiry.at();
        self.bg(move |c| {
            let (agent, key) = match c.create_agent(&body) {
                Ok(r) => r,
                Err(e) => return vec![Msg::Error(format!("couldn't create agent: {e}"))],
            };
            let mut out = vec![];
            if !vaults.is_empty() {
                if let Err(e) = c.update_agent(&agent.id, &json!({ "vault_ids": vaults })) {
                    out.push(Msg::Error(format!("agent created, but binding vaults failed: {e}")));
                }
                if !perms.is_empty() {
                    for v in &vaults {
                        let mut p = json!({
                            "secret_path_pattern": pattern, "principal_type": "agent", "principal_id": agent.id,
                            "permissions": perms, "effect": "allow"
                        });
                        if let Some(e) = &expires {
                            p["expires_at"] = Value::String(e.clone());
                        }
                        if let Err(e) = c.create_policy(v, &p) {
                            out.push(Msg::Error(format!("policy in one vault failed: {e}")));
                        }
                    }
                }
            }
            out.push(Msg::Key { name: agent.name.clone(), key: key.unwrap_or_default() });
            out.push(Msg::Reload);
            out
        });
    }

    pub fn add_rule(&mut self, agent: String, f: &RuleForm) {
        let perms: Vec<&str> = PERMS.iter().zip(f.perms).filter(|(_, on)| *on).map(|(p, _)| *p).collect();
        let mut body = json!({
            "secret_path_pattern": f.pattern.trim(), "principal_type": "agent", "principal_id": agent,
            "permissions": perms, "effect": if f.deny { "deny" } else { "allow" }, "priority": f.priority
        });
        if let Some(e) = f.expiry.at() {
            body["expires_at"] = Value::String(e);
        }
        let vault = f.vault.clone();
        self.bg(move |c| match c.create_policy(&vault, &body) {
            Ok(_) => vec![Msg::Info("Rule added".into()), Msg::Reload],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn delete_rule(&mut self, vault: String, id: String) {
        self.bg(move |c| match c.delete_policy(&vault, &id) {
            Ok(_) => vec![Msg::Info("Rule removed".into()), Msg::Reload],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn set_active(&mut self, id: String, on: bool) {
        self.bg(move |c| match c.update_agent(&id, &json!({ "is_active": on })) {
            Ok(Some(_)) => vec![Msg::Info(if on { "Agent re-enabled".into() } else { "Agent disabled".into() }), Msg::Reload],
            Ok(None) => vec![Msg::Info("Change queued for approval".into())],
            Err(e) => vec![Msg::Error(e)],
        });
    }

    pub fn run_confirm(&mut self, c: Confirm) {
        match c {
            Confirm::Kill(id) => self.bg(move |c| {
                // disable first so nothing new gets in, then burn the key
                if let Err(e) = c.update_agent(&id, &json!({ "is_active": false })) {
                    return vec![Msg::Error(e)];
                }
                match c.rotate_agent_key(&id) {
                    Ok(_) => vec![Msg::Info("Kill switch: agent disabled and its key destroyed".into()), Msg::Reload],
                    Err(e) => vec![Msg::Error(format!("disabled, but key rotation failed: {e}")), Msg::Reload],
                }
            }),
            Confirm::Rotate(id) => {
                let name = self.agent(&id).map(|a| a.name.clone()).unwrap_or_default();
                self.bg(move |c| match c.rotate_agent_key(&id) {
                    Ok(key) => vec![Msg::Key { name, key }, Msg::Reload],
                    Err(e) => vec![Msg::Error(e)],
                })
            }
            Confirm::Delete(id) => {
                self.selected = None;
                self.bg(move |c| match c.delete_agent(&id) {
                    Ok(_) => vec![Msg::Info("Agent deleted".into()), Msg::Reload],
                    Err(e) => vec![Msg::Error(e)],
                })
            }
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Connected(Ok((client, vaults, agents))) => {
                self.client = Some(Arc::new(Mutex::new(client)));
                self.vaults = vaults;
                self.agents = agents;
                self.account.busy = false;
                self.account.open = false;
                self.account.key.clear();
                if self.selected.is_none() {
                    self.selected = self.agents.first().map(|a| a.id.clone());
                }
                self.info(format!("Connected · {} agents · {} vaults", self.agents.len(), self.vaults.len()));
                self.reload();
            }
            Msg::Connected(Err(e)) => {
                self.account.busy = false;
                self.account.error = Some(e);
                self.account.open = true;
            }
            Msg::Agents(mut a) => {
                a.sort_by_key(|x| x.name.to_lowercase());
                self.agents = a;
                if self.selected.as_ref().is_none_or(|s| !self.agents.iter().any(|a| &a.id == s)) {
                    self.selected = self.agents.first().map(|a| a.id.clone());
                }
            }
            Msg::Data { policies, secrets } => {
                self.policies = policies;
                self.secrets = secrets;
            }
            Msg::Feed { agent, events } => {
                let first = !self.feed.contains_key(&agent);
                for e in &events {
                    if !self.seen.contains_key(&e.id) {
                        // things already there on first load don't flash
                        let at = if first { Instant::now() - Duration::from_secs(60) } else { Instant::now() };
                        self.seen.insert(e.id.clone(), at);
                    }
                }
                self.feed.insert(agent, events);
            }
            Msg::Key { name, key } => self.shown_key = Some((name, key, false)),
            Msg::Info(s) if s.is_empty() => self.busy = self.busy.saturating_sub(1),
            Msg::Info(s) => self.info(s),
            Msg::Error(e) => self.error(e),
            Msg::Reload => self.reload(),
        }
    }

    // --- chrome ---

    fn top_bar(&mut self, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        egui::TopBottomPanel::top("top")
            .show_separator_line(false)
            .exact_height(60.0)
            .frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(16, 0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    theme::icon_tile(ui, &sc, "🛡", 36.0);
                    ui.label(RichText::new("Agent Leash").size(19.0).color(sc.on_surface));
                    ui.label(RichText::new("for 1Claw").color(sc.on_surface_variant));
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(RichText::new("🎨").size(16.0).color(sc.on_surface_variant), |ui| self.palette_menu(ui, ctx));
                        if self.client.is_some() {
                            let b = egui::Button::new(RichText::new("✔  1Claw connected").color(sc.on_success_container))
                                .fill(sc.success_container)
                                .corner_radius(CornerRadius::same(18))
                                .min_size(egui::vec2(0.0, 34.0));
                            if ui.add(b).clicked() {
                                self.account.open = true;
                            }
                            if ui.add(sc.text_button("⟳", sc.on_surface_variant)).on_hover_text("Refresh (F5)").clicked() {
                                self.reload();
                            }
                        } else if ui.add(sc.filled("🔑  Connect 1Claw").min_size(egui::vec2(0.0, 36.0))).clicked() {
                            self.account.open = true;
                        }
                        if self.busy > 0 || self.account.busy {
                            ui.add(egui::Spinner::new().color(sc.primary));
                        }
                    });
                });
            });
    }

    fn palette_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let sc = theme::scheme(ctx);
        ui.label(RichText::new("Color").small().color(sc.on_surface_variant));
        ui.horizontal(|ui| {
            for (seed, name) in theme::SEEDS {
                let c = Color32::from_rgb(seed[0], seed[1], seed[2]);
                if theme::swatch(ui, c, *seed == self.settings.seed, sc.on_surface).on_hover_text(*name).clicked() {
                    self.settings.seed = *seed;
                    theme::apply(ctx, self.settings.seed, self.settings.dark);
                    self.settings.save();
                }
            }
        });
        ui.horizontal(|ui| {
            for (dark, lab) in [(false, "☀ Light"), (true, "🌙 Dark")] {
                if ui.selectable_label(self.settings.dark == dark, lab).clicked() {
                    self.settings.dark = dark;
                    theme::apply(ctx, self.settings.seed, dark);
                    self.settings.save();
                }
            }
        });
    }

    fn account_dialog(&mut self, ctx: &egui::Context) {
        if !self.account.open {
            return;
        }
        let sc = theme::scheme(ctx);
        let mut close = self.client.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut go = None;
        let mut disconnect = false;
        dialog(ctx, "1Claw account", |ui| {
            ui.set_width(430.0);
            if self.client.is_some() {
                ui.horizontal(|ui| {
                    chip(ui, &sc, "connected", Role::Success);
                    ui.label(RichText::new(format!("{} agents · {} vaults", self.agents.len(), self.vaults.len())).color(sc.on_surface_variant));
                });
                ui.add_space(14.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(sc.filled("Done")).clicked() {
                        close = true;
                    }
                    if ui.add(sc.text_button("Disconnect", sc.error)).clicked() {
                        disconnect = true;
                    }
                });
                return;
            }
            ui.label(RichText::new("Managing agents needs a personal key (1ck_) with admin rights on your org.").color(sc.on_surface_variant));
            ui.add_space(10.0);
            field_label(ui, &sc, "API key");
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.account.key)
                    .password(true)
                    .hint_text("1ck_...")
                    .margin(Margin::symmetric(14, 10))
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(&mut self.settings.remember, "Remember me")
                .on_hover_text("Keeps the key in the settings file (plain text, readable only by you).");
            egui::CollapsingHeader::new(RichText::new("Advanced").color(sc.on_surface_variant)).show(ui, |ui| {
                field_label(ui, &sc, "API base URL");
                ui.add(egui::TextEdit::singleline(&mut self.settings.base_url).margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    field_label(ui, &sc, "Live feed refresh");
                    ui.add(egui::DragValue::new(&mut self.settings.poll_secs).range(2..=120).suffix(" s"));
                });
            });
            if let Some(e) = &self.account.error {
                ui.add_space(6.0);
                egui::Frame::new().fill(sc.error_container).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("⚠ {e}")).color(sc.on_error_container));
                });
            }
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = !self.account.key.trim().is_empty() && !self.account.busy;
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.add_enabled(ok, sc.filled(if self.account.busy { "Connecting..." } else { "Connect" })).clicked() || enter) && ok {
                    go = Some(self.account.key.clone());
                }
            });
        });
        if let Some(k) = go {
            self.connect(k, true);
        }
        if disconnect {
            self.client = None;
            self.agents.clear();
            self.policies.clear();
            self.feed.clear();
            self.settings.api_key.clear();
            self.settings.save();
        }
        if close {
            self.account.open = false;
            self.settings.save();
        }
    }

    fn snackbar(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.toast else { return };
        if t.at.elapsed() >= Duration::from_secs(if t.error { 8 } else { 4 }) {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let sc = theme::scheme(ctx);
        let (bg, fg) = if t.error { (sc.error_container, sc.on_error_container) } else { (sc.on_surface, sc.surface) };
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("snackbar"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 12)).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&t.text).color(fg));
                        ui.add_space(12.0);
                        if ui.add(sc.text_button("Dismiss", if t.error { sc.error } else { sc.primary_container })).clicked() {
                            dismiss = true;
                        }
                    });
                });
            });
        if dismiss {
            self.toast = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            self.handle(m);
        }
        if !self.sized {
            self.sized = true;
            let r = ctx.screen_rect();
            if r.width() < 800.0 || r.height() < 500.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1240.0, 780.0)));
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.reload();
        }
        // live feed polling while the activity tab is open
        if let (Tab::Activity, Some(id), true) = (self.tab, self.selected.clone(), self.client.is_some()) {
            let due = self.last_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(self.settings.poll_secs.max(2)));
            if due {
                self.poll_feed(id);
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        self.top_bar(ctx);
        crate::ui::show(self, ctx);
        self.account_dialog(ctx);
        self.snackbar(ctx);
    }
}

pub fn segmented_expiry(ui: &mut egui::Ui, sc: &theme::Scheme, e: &mut Expiry) {
    segmented(ui, sc, e, &[(Expiry::Never, "never"), (Expiry::Hour, "1 hour"), (Expiry::Day, "24 h"), (Expiry::Week, "7 days")]);
}
