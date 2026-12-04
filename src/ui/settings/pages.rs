
use gtk::prelude::*;

use super::{Control, Form};
use crate::config::Config;
use crate::state::{resolve_pi_bin, ModelItem};
use crate::theme::{self, FontChoice, Palette};


pub fn choice_value(key: &str, index: usize) -> &'static str {
    match key {
        "target" => ["local", "remote"].get(index).copied().unwrap_or("local"),
        "thinking" => ["", "off", "minimal", "low", "medium", "high", "xhigh", "max"]
            .get(index)
            .copied()
            .unwrap_or(""),
        "approve" => ["ask", "yes", "no"].get(index).copied().unwrap_or("ask"),
        "subagent_tier" => ["off", "best", "balanced", "cheap"]
            .get(index)
            .copied()
            .unwrap_or("balanced"),
        "theme" => ["system", "light", "dark"]
            .get(index)
            .copied()
            .unwrap_or("system"),
        _ => "",
    }
}


pub fn blank() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, 0)
}

pub fn connection_target(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let values: &'static [&'static str] = &["local", "remote"];
    let target = dropdown(
        values,
        &["this computer (standard)", "server via ssh (alternative)"],
        config.target.index(),
    );
    push_choice(form, "target", target.clone());
    rows.append(&row(
        "where Pi runs",
        "default: this computer. Server is an explicit alternative - UI stays here and the agent runs there",
        &target,
    ));

    let bin = text_entry(&config.bin, 300);
    push_text(form, "bin", bin.clone());
    let detected = resolve_pi_bin(&config.bin)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "not found".to_string());
    rows.append(&row(
        "Pi binary",
        &format!("binary used in local mode — resolved: {detected}"),
        &bin,
    ));

    let ssh = text_entry(&config.remote_ssh, 300);
    push_text(form, "remote_ssh", ssh.clone());
    let cmd = text_entry(&config.remote_cmd, 300);
    push_text(form, "remote_cmd", cmd.clone());

    let remote = gtk::Box::new(gtk::Orientation::Vertical, 0);
    remote.append(&row("ssh server", "user", &ssh));
    remote.append(&row(
        "Remote control",
        "empty = mounts command with workspace and session",
        &cmd,
    ));
    remote.set_visible(config.target == crate::config::Target::Remote);
    rows.append(&remote);

    let remote_c = remote.clone();
    target.connect_selected_notify(move |dropdown| {
        remote_c.set_visible(dropdown.selected() == 1);
    });
    page
}

pub fn connection_session(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let workspace = text_entry(&config.workspace, 300);
    push_text(form, "workspace", workspace.clone());
    rows.append(&row(
        "workspace",
        "working directory of the pi process",
        &workspace,
    ));

    let id = text_entry(&config.session_id, 300);
    push_text(form, "session_id", id.clone());
    rows.append(&row("session id", "lowercase letters, numbers and hyphen", &id));

    let start_last = toggle(config.start_last);
    push_switch(form, "start_last", start_last.clone());
    rows.append(&row(
        "start with the last conversation",
        "Off (standard): each opening starts a new session; linked: continues the latest",
        &start_last,
    ));

    page
}

pub fn connection_session_advanced(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let dir = text_entry(&config.session_dir, 300);
    push_text(form, "session_dir", dir.clone());
    rows.append(&row("Session directory", "empty = Pi default", &dir));

    let name = text_entry(&config.name, 300);
    push_text(form, "name", name.clone());
    rows.append(&row("initial name", "Initial display name", &name));

    let no_session = toggle(config.no_session);
    push_switch(form, "no_session", no_session.clone());
    rows.append(&row(
        "No session",
        "session in memory, not recorded on disk",
        &no_session,
    ));
    page
}

pub fn connection_trust(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let values: &'static [&'static str] = &["ask", "yes", "no"];
    let approve = dropdown(
        values,
        &["ask (ask)", "allow (yes)", "deny (no)"],
        config.approve.index(),
    );
    push_choice(form, "approve", approve.clone());
    rows.append(&row(
        "trust",
        "local project files: ask, allow or deny",
        &approve,
    ));

    let offline = toggle(config.offline);
    push_switch(form, "offline", offline.clone());
    rows.append(&row(
        "offline",
        "Disable automatic network activity at startup",
        &offline,
    ));
    page
}

pub fn main_model(config: &Config, form: &mut Form, aux_models: &[ModelItem]) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let model = text_entry(&config.model, 300);
    push_text(form, "model", model.clone());
    let mut values = vec![String::new()];
    let mut labels = vec!["Pi default".to_string()];
    for item in aux_models {
        let value = format!("{}/{}", item.provider, item.id);
        if !values.contains(&value) {
            labels.push(format!("{} · {}", item.name, value));
            values.push(value);
        }
    }
    if !config.default_model.is_empty() && !values.contains(&config.default_model) {
        labels.push(config.default_model.clone());
        values.push(config.default_model.clone());
    }
    let selected = values.iter().position(|value| value == &config.default_model).unwrap_or(0);
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let picker = gtk::DropDown::new(Some(gtk::StringList::new(&refs)), gtk::Expression::NONE);
    picker.add_css_class("settings-dropdown");
    picker.add_css_class("default-model-picker");
    picker.set_enable_search(true);
    picker.set_selected(selected as u32);
    picker.set_hexpand(true);
    let default = text_entry(&config.default_model, 0);
    push_text(form, "default_model", default.clone());
    let model_c = default;
    picker.connect_selected_notify(move |picker| {
        if let Some(value) = values.get(picker.selected() as usize) {
            model_c.set_text(value);
        }
    });
    rows.append(&row(
        "Default Model",
        "Every new session starts with this model. Existing sessions keep their model.",
        &picker,
    ));
    rows.append(&row(
        "model override",
        "Advanced: overrides Default Model, including when resuming a session",
        &model,
    ));

    let provider = text_entry(&config.provider, 300);
    push_text(form, "provider", provider.clone());
    rows.append(&row(
        "provider",
        "provider restriction for --model",
        &provider,
    ));

    let values: &'static [&'static str] = &[
        "", "off", "minimal", "low", "medium", "high", "xhigh", "max",
    ];
    let labels: &'static [&'static str] = &[
        "Pi default",
        "off",
        "minimal",
        "low",
        "medium",
        "high",
        "xhigh",
        "max",
    ];
    let thinking = dropdown(values, labels, config.thinking.index());
    push_choice(form, "thinking", thinking.clone());
    rows.append(&row(
        "reasoning",
        "reasoning level; default = Pi decides",
        &thinking,
    ));

    let auxiliary = aux_model_picker(config, form, aux_models);
    rows.append(&row(
        "auxiliary model",
        "used for titles and verifications; empty = session model",
        &auxiliary,
    ));

    page
}

fn aux_model_picker(config: &Config, form: &mut Form, models: &[ModelItem]) -> gtk::Box {
    let mut values: Vec<String> = vec![String::new()];
    let mut labels: Vec<String> = vec!["same as session model".to_string()];
    for model in models {
        let value = format!("{}/{}", model.provider, model.id);
        if values.iter().any(|item| item == &value) {
            continue;
        }
        let label = if model.name.trim().is_empty() {
            value.clone()
        } else {
            format!("{} · {}", model.name, value)
        };
        labels.push(label);
        values.push(value);
    }
    let configured = config.aux_model.trim();
    if !configured.is_empty() && !values.iter().any(|item| item == configured) {
        labels.push(format!("custom · {configured}"));
        values.push(configured.to_string());
    }
    let selected = values
        .iter()
        .position(|item| item == configured)
        .unwrap_or(0);

    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let list = gtk::StringList::new(&label_refs);
    let dropdown = gtk::DropDown::new(Some(list), gtk::Expression::NONE);
    dropdown.add_css_class("settings-dropdown");
    dropdown.set_enable_search(true);
    dropdown.set_width_request(330);
    dropdown.set_selected(selected as u32);

    let value = text_entry(configured, 300);
    value.set_visible(false);
    push_text(form, "aux_model", value.clone());
    let entry = value.clone();
    dropdown.connect_selected_notify(move |dropdown| {
        let index = dropdown.selected() as usize;
        if let Some(model) = values.get(index) {
            entry.set_text(model);
        }
    });

    let test = gtk::Button::with_label("test");
    test.add_css_class("settings-mini");
    test.set_tooltip_text(Some("makes an invisible call and shows if the model answers"));
    let status = gtk::Label::new(None);
    status.add_css_class("settings-row-desc");
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.set_visible(false);

    let config_c = config.clone();
    let value_c = value.clone();
    let status_c = status.clone();
    let test_c = test.clone();
    test.connect_clicked(move |_| {
        test_c.set_sensitive(false);
        status_c.set_text("testing the model...");
        status_c.set_visible(true);
        let mut test_config = config_c.clone();
        test_config.aux_model = value_c.text().trim().to_string();
        let selected = test_config.aux_model.clone();
        let (tx, rx) = async_channel::bounded::<Result<String, String>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::title::probe_model(&test_config, &selected));
        });
        let status_c = status_c.clone();
        let test_c = test_c.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(reply)) => {
                    status_c.set_text(&format!("ok · answer: {reply}"));
                    status_c.remove_css_class("error");
                }
                Ok(Err(error)) => {
                    status_c.set_text(&format!("failed: {error}"));
                    status_c.add_css_class("error");
                }
                Err(_) => {
                    status_c.set_text("failed: no process responds");
                    status_c.add_css_class("error");
                }
            }
            test_c.set_sensitive(true);
        });
    });

    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    line.append(&dropdown);
    line.append(&test);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
    body.append(&line);
    body.append(&status);
    body
}

pub fn model_cycle(config: &Config, form: &mut Form, agent_dir: &std::path::Path) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let models = text_entry(&config.models, 300);
    push_text(form, "models", models.clone());
    rows.append(&row(
        "scope of models",
        "comma-separated globs (Ctrl+P): anthropic/*, *sonnet*",
        &models,
    ));

    let known = crate::providers::known_models(agent_dir);
    if !known.is_empty() {
        let label = gtk::Label::new(Some("KNOWN MODELS"));
        label.add_css_class("settings-block-label");
        label.set_xalign(0.0);
        rows.append(&label);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("settings-known");
        rows.append(&list);

        for model in known.iter().take(80) {
            let token = format!("{}/{}", model.provider, model.id);
            let check = gtk::CheckButton::with_label(&token);
            check.add_css_class("settings-check");
            check.set_active(
                models
                    .text()
                    .split(',')
                    .any(|item| item.trim() == token),
            );
            if !model.name.trim().is_empty() {
                check.set_tooltip_text(Some(&model.name));
            }
            list.append(&check);

            let entry = models.clone();
            let token = token.clone();
            check.connect_toggled(move |check| {
                let mut tokens: Vec<String> = entry
                    .text()
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string)
                    .collect();
                if check.is_active() {
                    if !tokens.iter().any(|item| item == &token) {
                        tokens.push(token.clone());
                    }
                } else {
                    tokens.retain(|item| item != &token);
                }
                entry.set_text(&tokens.join(", "));
            });
        }
    }
    page
}

pub fn model_tools(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let tools = text_entry(&config.tools, 300);
    push_text(form, "tools", tools.clone());
    rows.append(&row(
        "tools",
        "allowlist; accept +name/-name",
        &tools,
    ));

    let exclude = text_entry(&config.exclude_tools, 300);
    push_text(form, "exclude_tools", exclude.clone());
    rows.append(&row(
        "excluded tools",
        "names or globs separated by comma",
        &exclude,
    ));

    for (key, label, desc, value) in [
        ("no_tools", "No tools", "turn off all tools", config.no_tools),
        (
            "no_builtin_tools",
            "no built-in tools",
            "keeps only those of extensions",
            config.no_builtin_tools,
        ),
        ("no_mcp", "No MCP", "no MCP server connections", config.no_mcp),
    ] {
        let switch = toggle(value);
        push_switch(form, key, switch.clone());
        rows.append(&row(label, desc, &switch));
    }
    page
}

pub fn model_context(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let skills = text_entry(&config.skills, 300);
    push_text(form, "skills", skills.clone());
    rows.append(&row("skills", "paths, separated by commas", &skills));

    let extensions = text_entry(&config.extensions, 300);
    push_text(form, "extensions", extensions.clone());
    rows.append(&row("extensions", "paths, separated by commas", &extensions));

    let templates = text_entry(&config.prompt_templates, 300);
    push_text(form, "prompt_templates", templates.clone());
    rows.append(&row(
        "quick templates",
        "paths, separated by commas",
        &templates,
    ));

    for (key, label, desc, value) in [
        ("no_skills", "No skills", "ignores skills discovered", config.no_skills),
        (
            "no_extensions",
            "No extensions",
            "ignore discovered extensions",
            config.no_extensions,
        ),
        (
            "no_prompt_templates",
            "without prompt templates",
            "ignore discovered templates",
            config.no_prompt_templates,
        ),
        (
            "no_context_files",
            "Ignore context files",
            "does not read AGENTS.md or CLAUDE.md",
            config.no_context_files,
        ),
    ] {
        let switch = toggle(value);
        push_switch(form, key, switch.clone());
        rows.append(&row(label, desc, &switch));
    }
    page
}

pub fn features(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let note = gtk::Label::new(Some(
        "Both features add instructions to the system prompt. Turn them off to keep the prompt compact.",
    ));
    note.add_css_class("settings-row-desc");
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.set_max_width_chars(64);
    rows.append(&note);

    for (key, label, desc, value) in [
        (
            "ai_images",
            "images placed by the assistant",
            "images appear directly in the conversation, with a carousel and an enlarged view",
            config.ai_images,
        ),
        (
            "clarify",
            "clarify questions",
            "the model may end a turn with a multiple-choice question plus a free-text answer",
            config.clarify,
        ),
    ] {
        let switch = toggle(value);
        push_switch(form, key, switch.clone());
        rows.append(&row(label, desc, &switch));
    }
    page
}

pub fn subagents(config: &Config, form: &mut Form, models: &[ModelItem]) -> gtk::Box {
    use std::cell::RefCell;
    use std::rc::Rc;

    let page = blank();
    let rows = rows(&page);

    let tier = dropdown(
        &["off", "best", "balanced", "cheap"],
        &[
            "off · inherit the parent model",
            "best · strongest model in the family",
            "balanced · middle of the family",
            "cheap · cheapest capable model",
        ],
        config.subagent_tier.index(),
    );
    push_choice(form, "subagent_tier", tier.clone());
    rows.append(&row(
        "sub-agent tier",
        "when a sub-agent starts without an explicit model, pick one inside the currently selected model's family",
        &tier,
    ));

    let groups = crate::families::families(models);
    let choices = Rc::new(RefCell::new(crate::families::resolved_choices(
        &groups,
        &config.subagent_models,
    )));
    let raw = text_entry(&config.subagent_models, 300);
    raw.set_visible(false);
    push_text(form, "subagent_models", raw.clone());

    if groups.is_empty() {
        let empty = gtk::Label::new(Some(
            "No models discovered yet. Connect a provider and reopen settings to choose per-family models.",
        ));
        empty.add_css_class("settings-row-desc");
        empty.set_xalign(0.0);
        empty.set_wrap(true);
        empty.set_max_width_chars(64);
        rows.append(&empty);
        return page;
    }

    let sync: Rc<dyn Fn()> = Rc::new({
        let choices = choices.clone();
        let raw = raw.clone();
        move || {
            let serialized = crate::families::serialize_overrides(&choices.borrow());
            raw.set_text(&serialized);
        }
    });

    for group in &groups {
        let block = gtk::Box::new(gtk::Orientation::Vertical, 4);
        block.add_css_class("settings-family");
        let title = gtk::Label::new(Some(&group.label));
        title.add_css_class("settings-block-label");
        title.set_xalign(0.0);
        block.append(&title);

        for (tier, label) in [
            (crate::config::SubagentTier::Best, "best"),
            (crate::config::SubagentTier::Balanced, "balanced"),
            (crate::config::SubagentTier::Cheap, "cheap"),
        ] {
            let labels: Vec<String> = group
                .models
                .iter()
                .map(|token| {
                    let name = models
                        .iter()
                        .find(|model| format!("{}/{}", model.provider, model.id) == *token)
                        .map(|model| model.name.trim().to_string())
                        .unwrap_or_default();
                    if name.is_empty() || name == *token {
                        token.clone()
                    } else {
                        format!("{name} · {token}")
                    }
                })
                .collect();
            let current = choices
                .borrow()
                .get(&group.family)
                .map(|choice| choice.get(tier).to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| group.models.last().cloned().unwrap_or_default());
            let selected = group
                .models
                .iter()
                .position(|token| *token == current)
                .unwrap_or(0);
            let picker = dropdown_owned(&labels, selected);
            let family = group.family.clone();
            let choices_c = choices.clone();
            let tokens = group.models.clone();
            let sync = sync.clone();
            picker.connect_selected_notify(move |dropdown| {
                let Some(token) = tokens.get(dropdown.selected() as usize) else {
                    return;
                };
                {
                    let mut choices = choices_c.borrow_mut();
                    let entry = choices
                        .entry(family.clone())
                        .or_insert_with(crate::families::FamilyChoice::default);
                    match tier {
                        crate::config::SubagentTier::Best => entry.best = token.clone(),
                        crate::config::SubagentTier::Balanced => entry.balanced = token.clone(),
                        crate::config::SubagentTier::Cheap => entry.cheap = token.clone(),
                        crate::config::SubagentTier::Off => {}
                    }
                }
                sync();
            });
            block.append(&row(label, "", &picker));
        }
        rows.append(&block);
    }

    let note = gtk::Label::new(Some(
        "Saved to Pi's settings.json as subagents.defaultModel and per-provider role overrides. Anything else in that file is preserved.",
    ));
    note.add_css_class("settings-row-desc");
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.set_max_width_chars(64);
    rows.append(&note);
    page
}

pub fn personalization(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    let current = theme::load_preferences();
    let theme = dropdown_owned(&["System".into(), "Light".into(), "Dark".into()], current.appearance_index());
    push_choice(form, "theme", theme.clone());
    rows.append(&row(
        "appearance",
        "Follow the system or select a mode. The header button switches between your saved themes.",
        &theme,
    ));

    for (key, label, palette, selected) in [
        ("light_theme", "light theme", Palette::Light, current.light),
        ("dark_theme", "dark theme", Palette::Dark, current.dark),
    ] {
        let modes = theme::palette_modes(palette);
        let labels: Vec<String> = modes.iter().map(|mode| mode.menu_label()).collect();
        let index = modes.iter().position(|mode| *mode == selected).unwrap_or(0);
        let control = dropdown_owned(&labels, index);
        push_choice(form, key, control.clone());
        rows.append(&row(label, "Used whenever this appearance is active.", &control));
    }

    let tabs = toggle(config.session_tabs);
    push_switch(form, "session_tabs", tabs.clone());
    rows.append(&row("session tabs", "Optional tabs in the header. Sessions remain available in the sidebar.", &tabs));

    let font_labels: Vec<String> = (0..3)
        .map(|index| FontChoice::from_index(index).label().to_string())
        .collect();
    let font = dropdown_owned(&font_labels, config.font.index());
    push_choice(form, "font", font.clone());
    rows.append(&row(
        "font",
        "typeface for prose and code; the size stays adjustable below",
        &font,
    ));

    let scale = text_entry(&config.font_scale.to_string(), 120);
    push_text(form, "font_scale", scale.clone());
    rows.append(&row("font size", "90 to 130 (%) applied to CSS", &scale));

    page
}

pub fn interface(config: &Config, form: &mut Form) -> gtk::Box {
    let page = blank();
    let rows = rows(&page);

    for (key, label, desc, value) in [
        ("timestamps", "time in messages", "HH:MM shows above each message", config.timestamps),
        ("auto_scroll", "Auto-scroll", "follows the end during streaming", config.auto_scroll),
        ("wait_for_response", "Prefer waiting for responses", "Show the complete response instead of streaming text and thinking.", config.wait_for_response),
        ("show_costs", "cost in status bar", "shows the token/cost block", config.show_costs),
        (
            "cards_expanded",
            "keep tool cards expanded",
            "off: tool and diff cards start collapsed (click a card to open it). on: they open by default.",
            config.cards_expanded,
        ),
    ] {
        let switch = toggle(value);
        push_switch(form, key, switch.clone());
        rows.append(&row(label, desc, &switch));
    }

    let smooth = toggle(config.smooth_streaming);
    push_switch(form, "smooth_streaming", smooth.clone());
    let smooth_row = row("Smooth streaming", "Buffer a few tokens and reveal them at a steady pace.", &smooth);
    smooth_row.set_visible(!config.wait_for_response);
    if let Some(super::Control::Switch(wait)) = form.controls.get("wait_for_response") {
        let smooth_row = smooth_row.clone();
        wait.connect_active_notify(move |wait| smooth_row.set_visible(!wait.is_active()));
    }
    rows.append(&smooth_row);

    let width = text_entry(&config.chat_width.to_string(), 120);
    push_text(form, "chat_width", width.clone());
    rows.append(&row("prose width", "60 to 120 characters", &width));

    page
}


fn rows(page: &gtk::Box) -> gtk::Box {
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    rows.add_css_class("settings-rows");
    rows.set_valign(gtk::Align::Start);
    page.append(&rows);
    rows
}

pub fn row(label: &str, description: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    row.add_css_class("settings-row");

    let left = gtk::Box::new(gtk::Orientation::Vertical, 2);
    left.set_hexpand(true);

    let title = gtk::Label::new(Some(label));
    title.add_css_class("settings-row-label");
    title.set_xalign(0.0);
    title.set_wrap(true);

    left.append(&title);
    if !description.is_empty() {
        let desc = gtk::Label::new(Some(description));
        desc.add_css_class("settings-row-desc");
        desc.set_xalign(0.0);
        desc.set_wrap(true);
        desc.set_max_width_chars(58);
        left.append(&desc);
    }

    row.append(&left);
    control.as_ref().set_valign(gtk::Align::Center);
    row.append(control);
    row
}

pub fn text_entry(value: &str, width: i32) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.add_css_class("settings-entry");
    entry.set_text(value);
    entry.set_width_chars((width / 10).max(10));
    entry.set_max_width_chars(60);
    entry
}

pub fn text_view_sized(value: &str, min_height: i32, max_height: i32) -> gtk::ScrolledWindow {
    let view = gtk::TextView::new();
    view.add_css_class("settings-editor");
    view.set_wrap_mode(gtk::WrapMode::Word);
    view.buffer().set_text(value);
    view.set_left_margin(8);
    view.set_right_margin(8);
    view.set_top_margin(8);
    view.set_bottom_margin(8);

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .min_content_height(min_height)
        .max_content_height(max_height)
        .width_request(380)
        .child(&view)
        .build();
    scroll.add_css_class("settings-view");
    scroll
}

pub fn view_text(scroll: &gtk::ScrolledWindow) -> String {
    let Some(view) = scroll.child().and_then(|child| child.downcast::<gtk::TextView>().ok()) else {
        return String::new();
    };
    let buffer = view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string()
}

pub fn toggle(value: bool) -> gtk::Switch {
    let switch = gtk::Switch::new();
    switch.add_css_class("settings-switch");
    switch.set_active(value);
    switch
}

pub fn dropdown_owned(labels: &[String], selected: usize) -> gtk::DropDown {
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let list = gtk::StringList::new(&refs);
    let dropdown = gtk::DropDown::new(Some(list), gtk::Expression::NONE);
    dropdown.add_css_class("settings-dropdown");
    dropdown.set_enable_search(true);
    dropdown.set_width_request(330);
    let selected = if selected < labels.len() { selected } else { 0 };
    dropdown.set_selected(selected as u32);
    dropdown
}

pub fn dropdown(
    values: &'static [&'static str],
    labels: &'static [&'static str],
    selected: usize,
) -> gtk::DropDown {
    let _ = values;
    let list = gtk::StringList::new(labels);
    let dropdown = gtk::DropDown::new(Some(list), gtk::Expression::NONE);
    dropdown.add_css_class("settings-dropdown");
    let selected = if selected < labels.len() { selected } else { 0 };
    dropdown.set_selected(selected as u32);
    dropdown
}

pub fn push_choice(form: &mut Form, key: &'static str, dropdown: gtk::DropDown) {
    form.controls.insert(key, Control::Choice(dropdown));
}

pub fn push_text(form: &mut Form, key: &'static str, entry: gtk::Entry) {
    form.controls.insert(key, Control::Entry(entry));
}

pub fn push_editor(form: &mut Form, key: &'static str, view: gtk::ScrolledWindow) {
    form.controls.insert(key, Control::View(view));
}

pub fn push_switch(form: &mut Form, key: &'static str, switch: gtk::Switch) {
    form.controls.insert(key, Control::Switch(switch));
}

pub fn block(rows: &gtk::Box, title: &str) -> gtk::Box {
    let label = gtk::Label::new(Some(title));
    label.add_css_class("settings-block-label");
    label.set_xalign(0.0);
    rows.append(&label);

    let block = gtk::Box::new(gtk::Orientation::Vertical, 0);
    block.add_css_class("settings-block");
    rows.append(&block);
    block
}
