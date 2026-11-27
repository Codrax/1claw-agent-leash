use crate::api::Agent;
use crate::app::{App, Confirm, Expiry, NewAgent, PERMS, RuleForm, Tab, segmented_expiry};
use crate::policy::{evaluate, glob_match};
use crate::theme::{self, Role, Scheme, chip, dialog, field_label, search_bar, segmented};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText};
use std::time::Duration;

fn pane(sc: &Scheme, left: i8, right: i8) -> egui::Frame {
    egui::Frame::new().fill(sc.surface_container_low).inner_margin(Margin { left, right, top: 0, bottom: 12 })
}

fn sheet(ui: &mut egui::Ui, sc: &Scheme, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(sc.surface).corner_radius(CornerRadius::same(24)).inner_margin(Margin::same(18)).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        add(ui)
    });
}

fn empty(ui: &mut egui::Ui, sc: &Scheme, icon: &str, title: &str, sub: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).max(10.0));
        ui.label(RichText::new(icon).size(42.0).color(sc.outline));
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(16.0).color(sc.on_surface));
        ui.label(RichText::new(sub).color(sc.on_surface_variant));
    });
}

fn short_date(s: &str) -> String {
    s.get(..16).unwrap_or(s).replace('T', " ")
}

fn status(sc: &Scheme, a: &Agent) -> (Color32, Role, &'static str) {
    if a.auto_suspended == Some(true) {
        (sc.error, Role::Error, "auto-suspended")
    } else if a.is_active {
        (sc.success, Role::Success, "active")
    } else {
        (sc.outline, Role::Neutral, "disabled")
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let sc = theme::scheme(ctx);
    drawer(app, ctx, &sc);
    egui::CentralPanel::default().frame(pane(&sc, 0, 12)).show(ctx, |ui| {
        sheet(ui, &sc, |ui| match app.selected.clone().and_then(|id| app.agent(&id).cloned()) {
            Some(a) => detail(app, ui, &sc, &a),
            None if app.client.is_none() => empty(ui, &sc, "🔑", "Not connected", "Connect a 1Claw key to see your agents."),
            None => empty(ui, &sc, "👤", "No agents yet", "Create one on the left. It gets its own key and only the access you give it."),
        });
    });
    new_agent_dialog(app, ctx, &sc);
    key_dialog(app, ctx, &sc);
    confirm_dialog(app, ctx, &sc);
}

fn drawer(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    egui::SidePanel::left("agents")
        .resizable(true)
        .show_separator_line(false)
        .default_width(260.0)
        .frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(12, 12)))
        .show(ctx, |ui| {
            let b = sc.filled("+   New agent").min_size(egui::vec2(0.0, 48.0)).corner_radius(CornerRadius::same(16));
            if ui.add_enabled(app.client.is_some(), b).clicked() {
                app.new_agent = Some(NewAgent {
                    name: "my-agent".into(),
                    description: String::new(),
                    vaults: app.vaults.first().map(|v| v.id.clone()).into_iter().collect(),
                    pattern: "**".into(),
                    read: true,
                    write: false,
                    expiry: Expiry::Never,
                });
            }
            ui.add_space(10.0);
            search_bar(ui, &mut app.filter, "Search agents");
            ui.add_space(8.0);
            let active = app.agents.iter().filter(|a| a.is_active).count();
            ui.label(RichText::new(format!("AGENTS · {} · {active} active", app.agents.len())).small().strong().color(sc.on_surface_variant));
            let q = app.filter.to_lowercase();
            let mut clicked = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                for a in app.agents.iter().filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q)) {
                    let sel = app.selected.as_deref() == Some(&a.id);
                    let rules = app.agent_policies(&a.id).len();
                    if agent_item(ui, sc, a, rules, sel).clicked() {
                        clicked = Some(a.id.clone());
                    }
                }
            });
            if let Some(id) = clicked {
                app.selected = Some(id);
                app.rule = None;
            }
        });
}

fn agent_item(ui: &mut egui::Ui, sc: &Scheme, a: &Agent, rules: usize, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if selected {
            sc.secondary_container
        } else if resp.hovered() {
            theme::mix(sc.surface_container_low, sc.on_surface, 0.08)
        } else {
            Color32::TRANSPARENT
        };
        p.rect_filled(rect, CornerRadius::same(26), bg);
        let (dot, _, label) = status(sc, a);
        let c = egui::pos2(rect.left() + 22.0, rect.center().y);
        if a.is_active {
            p.circle_filled(c, 8.0, dot.gamma_multiply(0.25));
        }
        p.circle_filled(c, 4.5, dot);
        let fg = if selected { sc.on_secondary_container } else { sc.on_surface };
        let x = rect.left() + 40.0;
        let name = p.layout_no_wrap(a.name.clone(), egui::FontId::proportional(14.5), fg);
        let sub = p.layout_no_wrap(format!("{label} · {rules} rules"), egui::FontId::proportional(11.5), sc.on_surface_variant);
        p.with_clip_rect(rect.shrink(4.0)).galley(egui::pos2(x, rect.center().y - 18.0), name, fg);
        p.galley(egui::pos2(x, rect.center().y + 2.0), sub, sc.on_surface_variant);
    }
    resp
}

fn detail(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, a: &Agent) {
    let (_, role, label) = status(sc, a);
    ui.horizontal(|ui| {
        theme::icon_tile(ui, sc, "👤", 48.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&a.name).size(22.0).color(sc.on_surface));
                chip(ui, sc, label, role);
                chip(ui, sc, &a.auth_method.replace('_', " "), Role::Secondary);
            });
            let last = a.last_active_at.as_deref().map(short_date).unwrap_or_else(|| "never".into());
            ui.label(RichText::new(format!("last active {last}  ·  {}", a.id)).small().color(sc.on_surface_variant));
        });
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button(RichText::new("…").size(18.0), |ui| {
                if ui.button("🗐  Copy agent ID").clicked() {
                    ui.ctx().copy_text(a.id.clone());
                    ui.close_menu();
                }
                if ui.button(RichText::new("🗑  Delete agent").color(sc.error)).clicked() {
                    app.confirm = Some(Confirm::Delete(a.id.clone()));
                    ui.close_menu();
                }
            });
            if ui.add(sc.tonal("⟳  Rotate key")).clicked() {
                app.confirm = Some(Confirm::Rotate(a.id.clone()));
            }
            if a.is_active {
                if ui.add(sc.danger("⛔  Kill switch").min_size(egui::vec2(0.0, 40.0))).on_hover_text("Disable the agent and destroy its key").clicked() {
                    app.confirm = Some(Confirm::Kill(a.id.clone()));
                }
            } else if ui.add(sc.filled("▶  Re-enable")).clicked() {
                app.set_active(a.id.clone(), true);
            }
        });
    });
    ui.add_space(12.0);

    let before = app.tab;
    segmented(ui, sc, &mut app.tab, &[(Tab::Access, "Access"), (Tab::Rules, "Rules"), (Tab::Activity, "👁 Live activity"), (Tab::Details, "Details")]);
    if app.tab == Tab::Activity && before != Tab::Activity {
        app.poll_feed(a.id.clone());
    }
    ui.add_space(10.0);
    match app.tab {
        Tab::Access => access_tab(app, ui, sc, a),
        Tab::Rules => rules_tab(app, ui, sc, a),
        Tab::Activity => activity_tab(app, ui, sc, a),
        Tab::Details => details_tab(app, ui, sc, a),
    }
}

fn verdict_chip(ui: &mut egui::Ui, sc: &Scheme, allowed: bool, why: &str) {
    let (bg, fg, t) = if allowed { (sc.success_container, sc.on_success_container, "✔") } else { (sc.surface_container_highest, sc.outline, "—") };
    let r = egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(12, 3)).show(ui, |ui| {
        ui.label(RichText::new(t).strong().color(fg));
    });
    r.response.on_hover_text(why);
}

fn access_tab(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, a: &Agent) {
    let pols: Vec<(String, crate::api::Policy)> = app.agent_policies(&a.id).into_iter().cloned().collect();
    let vaults = app.agent_vaults(a);
    // summary + path tester
    let mut total = 0;
    let mut readable = 0;
    for v in &vaults {
        let vp: Vec<_> = pols.iter().filter(|(vid, _)| vid == v).map(|(_, p)| p).collect();
        for s in app.secrets.get(v).map(|x| x.as_slice()).unwrap_or(&[]) {
            total += 1;
            if evaluate(&vp, &s.path, "read").allowed {
                readable += 1;
            }
        }
    }
    ui.horizontal(|ui| {
        sc.card(1).corner_radius(CornerRadius::same(16)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.label(RichText::new("can read").small().color(sc.on_surface_variant));
            ui.label(RichText::new(format!("{readable} / {total} secrets")).size(20.0).color(if readable == 0 { sc.on_surface } else { sc.primary }));
        });
        sc.card(1).corner_radius(CornerRadius::same(16)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.label(RichText::new("vaults").small().color(sc.on_surface_variant));
            ui.label(RichText::new(vaults.len().to_string()).size(20.0).color(sc.on_surface));
        });
        sc.card(1).corner_radius(CornerRadius::same(16)).inner_margin(Margin::symmetric(16, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width() - 4.0);
            ui.label(RichText::new("test a path").small().color(sc.on_surface_variant));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut app.test_path).hint_text("vault/path, e.g. production/stripe/secret_key").font(egui::TextStyle::Monospace).desired_width(290.0));
                if let Some((vname, path)) = app.test_path.split_once('/') {
                    if let Some(vid) = app.vaults.iter().find(|v| v.name == vname).map(|v| v.id.clone()) {
                        let vp: Vec<_> = pols.iter().filter(|(x, _)| *x == vid).map(|(_, p)| p).collect();
                        for perm in ["read", "write", "delete"] {
                            let v = evaluate(&vp, path, perm);
                            ui.label(RichText::new(perm).small().color(sc.on_surface_variant));
                            verdict_chip(ui, sc, v.allowed, &v.why);
                        }
                    } else {
                        ui.label(RichText::new("unknown vault").small().color(sc.error));
                    }
                }
            });
        });
    });
    ui.add_space(10.0);
    if vaults.is_empty() {
        empty(ui, sc, "🔒", "This agent can't reach any vault", "Bind it to a vault and add a rule in the Rules tab.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for v in &vaults {
            let vp: Vec<_> = pols.iter().filter(|(vid, _)| vid == v).map(|(_, p)| p).collect();
            let list = app.secrets.get(v).cloned().unwrap_or_default();
            sc.card(1).corner_radius(CornerRadius::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("🗄  {}", app.vault_name(v))).strong().color(sc.on_surface));
                    let bound = a.vault_ids.contains(v);
                    chip(ui, sc, if bound { "bound" } else { "via policy" }, if bound { Role::Primary } else { Role::Neutral });
                    chip(ui, sc, &format!("{} rules", vp.len()), Role::Secondary);
                });
                ui.add_space(6.0);
                if list.is_empty() {
                    ui.label(RichText::new("no secrets in this vault").color(sc.on_surface_variant));
                    return;
                }
                egui::Grid::new(("matrix", v)).num_columns(4).spacing([22.0, 8.0]).striped(true).show(ui, |ui| {
                    ui.label(RichText::new("secret").small().strong().color(sc.on_surface_variant));
                    for p in ["read", "write", "delete"] {
                        ui.label(RichText::new(p).small().strong().color(sc.on_surface_variant));
                    }
                    ui.end_row();
                    for s in &list {
                        let r = evaluate(&vp, &s.path, "read");
                        ui.label(RichText::new(&s.path).monospace().color(if r.allowed { sc.on_surface } else { sc.on_surface_variant }));
                        verdict_chip(ui, sc, r.allowed, &r.why);
                        for perm in ["write", "delete"] {
                            let v = evaluate(&vp, &s.path, perm);
                            verdict_chip(ui, sc, v.allowed, &v.why);
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
        }
        ui.label(RichText::new("Worked out locally from this agent's policies: highest priority wins, deny beats allow, no rule = no access.").small().color(sc.on_surface_variant));
    });
}

fn rules_tab(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, a: &Agent) {
    let pols: Vec<(String, crate::api::Policy)> = app.agent_policies(&a.id).into_iter().cloned().collect();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Rules are 1Claw access policies whose principal is this agent.").color(sc.on_surface_variant));
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.rule.is_none() && ui.add(sc.filled("+ Add rule")).clicked() {
                let vault = a.vault_ids.first().cloned().or_else(|| app.vaults.first().map(|v| v.id.clone())).unwrap_or_default();
                app.rule = Some(RuleForm { vault, pattern: "**".into(), perms: [true, false, false, false], deny: false, priority: 0, expiry: Expiry::Never });
            }
        });
    });
    ui.add_space(8.0);

    if let Some(mut f) = app.rule.take() {
        let mut keep = true;
        sc.card(2).corner_radius(CornerRadius::same(18)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                field_label(ui, sc, "vault");
                egui::ComboBox::from_id_salt("rule-vault").selected_text(app.vault_name(&f.vault)).show_ui(ui, |ui| {
                    for v in &app.vaults {
                        ui.selectable_value(&mut f.vault, v.id.clone(), &v.name);
                    }
                });
                field_label(ui, sc, "path pattern");
                ui.add(egui::TextEdit::singleline(&mut f.pattern).font(egui::TextStyle::Monospace).desired_width(220.0));
                let n = app.secrets.get(&f.vault).map(|l| l.iter().filter(|s| glob_match(&f.pattern, &s.path)).count()).unwrap_or(0);
                ui.label(RichText::new(format!("matches {n} secrets")).small().color(sc.on_surface_variant));
            });
            ui.horizontal(|ui| {
                field_label(ui, sc, "effect");
                segmented(ui, sc, &mut f.deny, &[(false, "allow"), (true, "deny")]);
                ui.add_space(10.0);
                for (k, p) in PERMS.iter().enumerate() {
                    ui.checkbox(&mut f.perms[k], *p);
                }
                ui.add_space(10.0);
                field_label(ui, sc, "priority");
                ui.add(egui::DragValue::new(&mut f.priority).range(0..=1000));
            });
            ui.horizontal(|ui| {
                field_label(ui, sc, "expires");
                segmented_expiry(ui, sc, &mut f.expiry);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = !f.pattern.trim().is_empty() && f.perms.iter().any(|x| *x) && !f.vault.is_empty();
                    if ui.add_enabled(ok, sc.filled("Save rule")).clicked() {
                        app.add_rule(a.id.clone(), &f);
                        keep = false;
                    }
                    if ui.add(sc.text_button("Cancel", sc.primary)).clicked() {
                        keep = false;
                    }
                });
            });
        });
        if keep {
            app.rule = Some(f);
        }
        ui.add_space(8.0);
    }

    if pols.is_empty() {
        empty(ui, sc, "📜", "No rules", "Without a rule this agent can't touch anything. That's the safe default.");
        return;
    }
    let mut delete = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (vid, p) in &pols {
            sc.card(1).corner_radius(CornerRadius::same(16)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let deny = p.effect.as_deref() == Some("deny");
                    chip(ui, sc, if deny { "deny" } else { "allow" }, if deny { Role::Error } else { Role::Success });
                    ui.label(RichText::new(format!("{} / {}", app.vault_name(vid), p.secret_path_pattern)).monospace().size(15.0).color(sc.on_surface));
                    for perm in &p.permissions {
                        chip(ui, sc, perm, Role::Secondary);
                    }
                    if p.priority != 0 {
                        chip(ui, sc, &format!("priority {}", p.priority), Role::Tertiary);
                    }
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(sc.text_button("🗑", sc.error)).on_hover_text("Remove rule").clicked() {
                            delete = Some((vid.clone(), p.id.clone()));
                        }
                        let exp = p.expires_at.as_deref().map(|e| format!("expires {}", short_date(e))).unwrap_or_else(|| "never expires".into());
                        ui.label(RichText::new(exp).small().color(sc.on_surface_variant));
                    });
                });
            });
            ui.add_space(6.0);
        }
    });
    if let Some((v, id)) = delete {
        app.delete_rule(v, id);
    }
}

fn activity_tab(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, a: &Agent) {
    ui.horizontal(|ui| {
        let pulse = (ui.input(|i| i.time) * 2.0).sin() as f32 * 0.5 + 0.5;
        let (r, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 4.0 + pulse * 2.0, sc.error);
        ui.label(RichText::new(format!("Live · polling the 1Claw audit log every {}s for actor {}", app.settings.poll_secs, &a.id[..a.id.len().min(8)])).color(sc.on_surface_variant));
    });
    ui.add_space(8.0);
    let Some(list) = app.feed.get(&a.id) else {
        ui.add(egui::Spinner::new().color(sc.primary));
        return;
    };
    if list.is_empty() {
        empty(ui, sc, "👀", "Nothing yet", "Events show up here the moment this agent touches a secret.");
        return;
    }
    // secret id -> path, so rows say what was touched
    let names: std::collections::HashMap<&str, String> = app
        .secrets
        .iter()
        .flat_map(|(v, l)| l.iter().map(move |s| (s.id.as_str(), format!("{}/{}", v, s.path))))
        .collect();
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for e in list {
            let fresh = app.seen.get(&e.id).map(|t| t.elapsed()).filter(|d| *d < Duration::from_secs(4));
            let denied = e.action.contains("denied") || e.action.contains("deny") || e.action.contains("forbidden");
            let fill = match fresh {
                Some(d) => theme::mix(if denied { sc.error_container } else { sc.primary_container }, sc.surface_container, d.as_secs_f32() / 4.0),
                None => sc.surface_container,
            };
            egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(e.created_at.get(11..19).unwrap_or(&e.created_at)).monospace().color(sc.on_surface_variant));
                    let role = if denied || e.action.contains("delete") {
                        Role::Error
                    } else if e.action.contains("write") {
                        Role::Tertiary
                    } else {
                        Role::Secondary
                    };
                    chip(ui, sc, &e.action, role);
                    let what = names.get(e.resource_id.as_str()).map(|p| {
                        let (v, rest) = p.split_once('/').unwrap_or(("", p));
                        format!("{}/{}", app.vault_name(v), rest)
                    });
                    ui.label(RichText::new(what.unwrap_or_else(|| format!("{} {}", e.resource_type, e.resource_id))).monospace().color(sc.on_surface));
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(e.ip_address.as_deref().unwrap_or("-")).monospace().small().color(sc.on_surface_variant));
                    });
                });
            });
            ui.add_space(4.0);
        }
    });
    ui.ctx().request_repaint_after(Duration::from_millis(100));
}

fn details_tab(app: &mut App, ui: &mut egui::Ui, sc: &Scheme, a: &Agent) {
    sc.card(1).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("details").num_columns(2).spacing([28.0, 10.0]).show(ui, |ui| {
            let mut row = |k: &str, v: String| {
                ui.label(RichText::new(k).color(sc.on_surface_variant));
                ui.label(RichText::new(v).monospace());
                ui.end_row();
            };
            row("Agent ID", a.id.clone());
            row("Auth method", a.auth_method.clone());
            row("Description", a.description.clone().filter(|d| !d.is_empty()).unwrap_or("-".into()));
            row("Scopes", if a.scopes.is_empty() { "-".into() } else { a.scopes.join(", ") });
            row("Bound vaults", if a.vault_ids.is_empty() { "none".into() } else { a.vault_ids.iter().map(|v| app.vault_name(v)).collect::<Vec<_>>().join(", ") });
            row("Created", short_date(&a.created_at));
            row("Last active", a.last_active_at.as_deref().map(short_date).unwrap_or("never".into()));
            row("Key expires", a.api_key_expires_at.as_deref().map(short_date).unwrap_or("never".into()));
            row("Agent expires", a.expires_at.as_deref().map(short_date).unwrap_or("never".into()));
        });
    });
    ui.add_space(10.0);
    ui.label(RichText::new("The agent signs in with POST /v1/auth/agent-token using its ocv_ key, and gets a JWT scoped to its vaults.").small().color(sc.on_surface_variant));
}

fn new_agent_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    let Some(mut n) = app.new_agent.take() else { return };
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut create = false;
    dialog(ctx, "New agent", |ui| {
        ui.set_width(560.0);
        ui.label(RichText::new("It gets its own key and nothing else. You decide what it can reach.").color(sc.on_surface_variant));
        ui.add_space(8.0);
        field_label(ui, sc, "Name");
        ui.add(egui::TextEdit::singleline(&mut n.name).margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
        field_label(ui, sc, "What is it for? (optional)");
        ui.add(egui::TextEdit::singleline(&mut n.description).hint_text("support bot, nightly ETL, cursor agent…").margin(Margin::symmetric(14, 10)).desired_width(f32::INFINITY));
        ui.add_space(6.0);
        field_label(ui, sc, "Vaults it can use");
        ui.horizontal_wrapped(|ui| {
            for v in &app.vaults {
                let on = n.vaults.contains(&v.id);
                let (fill, fg) = if on { (sc.secondary_container, sc.on_secondary_container) } else { (sc.surface_container_high, sc.on_surface_variant) };
                let b = egui::Button::new(RichText::new(if on { format!("✔ {}", v.name) } else { v.name.clone() }).color(fg)).fill(fill).corner_radius(CornerRadius::same(8));
                if ui.add(b).clicked() {
                    if on {
                        n.vaults.remove(&v.id);
                    } else {
                        n.vaults.insert(v.id.clone());
                    }
                }
            }
        });
        ui.add_space(6.0);
        field_label(ui, sc, "Starting rule (in each vault)");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut n.pattern).font(egui::TextStyle::Monospace).desired_width(220.0));
            ui.checkbox(&mut n.read, "read");
            ui.checkbox(&mut n.write, "write");
        });
        let matches: usize = n.vaults.iter().map(|v| app.secrets.get(v).map(|l| l.iter().filter(|s| glob_match(&n.pattern, &s.path)).count()).unwrap_or(0)).sum();
        ui.label(RichText::new(format!("covers {matches} existing secrets")).small().color(sc.on_surface_variant));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            field_label(ui, sc, "Access expires");
            segmented_expiry(ui, sc, &mut n.expiry);
        });
        ui.add_space(14.0);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(!n.name.trim().is_empty(), sc.filled("Create agent")).clicked() {
                create = true;
            }
            if ui.add(sc.text_button("Cancel", sc.primary)).clicked() {
                close = true;
            }
        });
    });
    if create {
        app.create_agent(&n);
    } else if !close {
        app.new_agent = Some(n);
    }
}

/// One-time key reveal. You have to tick the box before it goes away.
fn key_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    let Some((name, key, mut saved)) = app.shown_key.take() else { return };
    let mut done = false;
    dialog(ctx, "Save this key now", |ui| {
        ui.set_width(560.0);
        ui.label(RichText::new(format!("This is the only time 1Claw shows the key for \"{name}\". Put it in the agent's environment as ONECLAW_API_KEY.")).color(sc.on_surface_variant));
        ui.add_space(10.0);
        egui::Frame::new().fill(sc.surface_container_highest).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let shown = if key.is_empty() { "(no key returned: this agent doesn't use api_key auth)".to_string() } else { key.clone() };
            ui.label(RichText::new(shown).monospace().size(15.0).color(sc.on_surface));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if !key.is_empty() && ui.add(sc.tonal("🗐  Copy")).clicked() {
                ui.ctx().copy_text(key.clone());
            }
            ui.checkbox(&mut saved, "I've stored it somewhere safe");
        });
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(saved || key.is_empty(), sc.filled("Done")).clicked() {
                done = true;
            }
        });
    });
    if done {
        ctx.copy_text(String::new()); // don't leave it in the clipboard
    } else {
        app.shown_key = Some((name, key, saved));
    }
}

fn confirm_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    let Some(c) = app.confirm.clone() else { return };
    let id = match &c {
        Confirm::Kill(i) | Confirm::Rotate(i) | Confirm::Delete(i) => i.clone(),
    };
    let name = app.agent(&id).map(|a| a.name.clone()).unwrap_or_default();
    let (title, body, button) = match c {
        Confirm::Kill(_) => ("Pull the leash?", format!("\"{name}\" is disabled right away and its key is rotated and thrown away. Anything using the old key stops working."), "Kill switch"),
        Confirm::Rotate(_) => ("Rotate key?", format!("\"{name}\" gets a new key. The old one stops working immediately."), "Rotate"),
        Confirm::Delete(_) => ("Delete agent?", format!("\"{name}\" and its key are removed from 1Claw. This can't be undone."), "Delete"),
    };
    let mut keep = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
    dialog(ctx, title, |ui| {
        ui.set_width(440.0);
        ui.label(RichText::new(body).color(sc.on_surface_variant));
        ui.add_space(14.0);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let b = if matches!(c, Confirm::Rotate(_)) { sc.filled(button) } else { sc.danger(button) };
            if ui.add(b).clicked() {
                app.run_confirm(c.clone());
                keep = false;
            }
            if ui.add(sc.text_button("Cancel", sc.primary)).clicked() {
                keep = false;
            }
        });
    });
    if !keep {
        app.confirm = None;
    }
}
