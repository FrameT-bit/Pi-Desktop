//! Opt-in native regression fixture. All mutations are in-memory; run with the
//! offline RPC fixture and an isolated PI_DESKTOP_CONFIG, not a live session.
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use adw::prelude::AdwApplicationWindowExt;
use serde_json::{json, Value};

use super::AppUi;
use crate::config::ViewMode;

pub(super) fn schedule(ui: &Rc<AppUi>) {
    let Ok(path) = std::env::var("PI_DESKTOP_QA_REPORT") else { return };
    let ui = ui.clone();
    glib::timeout_add_local_once(Duration::from_secs(3), move || {
        glib::spawn_future_local(async move {
            let scenario = std::env::var("PI_DESKTOP_QA_SCENARIO").unwrap_or_else(|_| "code".into());
            if let Ok(pass) = std::env::var("PI_DESKTOP_QA_GEOMETRY_PASS") {
                if pass == "save" {
                    ui.window.unmaximize();
                    ui.window.set_default_size(1100, 720);
                    ui.rail_width.set(460);
                    ui.rail_open.set(false);
                    ui.apply_rail_layout();
                    glib::timeout_future(Duration::from_millis(400)).await;
                }
                let report = json!({"size":[ui.window.width(),ui.window.height()],
                    "maximized":ui.window.is_maximized(),"rail_width":ui.rail_width.get(),"rail_open":ui.rail_open.get()});
                std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
                if pass == "restore" {
                    ui.window.maximize();
                    glib::timeout_future(Duration::from_millis(400)).await;
                }
                ui.window.close();
                return;
            }
            ui.window.unmaximize();
            if let Ok(size) = std::env::var("PI_DESKTOP_QA_SIZE") {
                let mut parts = size.split('x');
                let width = parts.next().and_then(|value| value.parse::<i32>().ok()).unwrap_or(720);
                let height = parts.next().and_then(|value| value.parse::<i32>().ok()).unwrap_or(700);
                ui.window.set_default_size(width, height);
            } else if std::env::var("PI_DESKTOP_QA_SMALL").is_ok() {
                ui.window.set_default_size(420, 700);
            } else {
                ui.window.set_default_size(1280, if scenario.starts_with("git") || scenario.starts_with("plan-") { 840 } else if scenario == "gallery" { 720 } else { 600 });
            }
            ui.apply_view(ViewMode::Code, false);
            ui.window.present();
            glib::timeout_future(Duration::from_millis(350)).await;
            let mut messages = vec![
                json!({"role":"user","content":"Check the session metadata, theme contrast, reasoning and rail."}),
                json!({"role":"assistant","content":[{"type":"text","text":"## Native UI checks\n\nThe selected themes are preserved when switching appearance.\n\n```rust\nlet theme = preferences.dark;\nprintln!(\"Readable code on every theme\");\n```\n\n[Pi documentation](https://pi.dev)"}]}),
                json!({"role":"toolResult","tool":"bash","toolCallId":"qa-tool","content":[{"type":"text","text":"Checks passed. Tool output remains readable on the card surface."}]}),
            ];
            if matches!(scenario.as_str(), "gallery" | "viewer") {
                let first = crate::images::encode_base64(include_bytes!("../../resources/brand/logo-256.png"));
                let second = crate::images::encode_base64(include_bytes!("../../resources/brand/mark-on-dark-256.png"));
                messages = vec![json!({"role":"assistant","content":[
                    {"type":"text","text":"## Images in the conversation\n\nThe gallery belongs between these two paragraphs."},
                    {"type":"image","mimeType":"image/png","data":first},
                    {"type":"image","mimeType":"image/png","data":second},
                    {"type":"text","text":"Source: Pi Desktop artwork."}
                ]})];
            } else if let Ok(path) = std::env::var("PI_DESKTOP_QA_IMAGE") {
                messages.push(json!({"role":"assistant","content":[{"type":"text","text":format!("Here is the generated plot.\n\n```pi-image\n{{\"path\":\"{path}\",\"alt\":\"generated plot\"}}\n```")}]}));
            }
            if std::env::var("PI_DESKTOP_QA_CLARIFY").is_ok() {
                messages.push(json!({"role":"assistant","content":[{"type":"text","text":"I need one detail before writing the migration.\n\n```pi-clarify\n{\"question\":\"Which database should the migration target?\",\"options\":[\"SQLite\",\"PostgreSQL\"]}\n```"}]}));
            }
            ui.chat.load_messages(&messages);
            if let Ok(paths) = std::env::var("PI_DESKTOP_QA_ATTACH") {
                let paths: Vec<String> = paths
                    .split(',')
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .map(str::to_string)
                    .collect();
                ui.composer.append_paths(&paths);
            }
            ui.on_extension_ui(&json!({
                "type":"extension_ui_request","method":"setWidget","widgetKey":"subagent-async","widgetPlacement":"aboveEditor",
                "widgetLines":[format!("{}{}", crate::subagents::WIDGET_PREFIX, json!({
                    "kind":"pi-subagents.async-status-snapshot","version":1,
                    "runs":[{"id":"qa-worker","label":"worker","state":"running","children":[{
                        "id":"qa-step","label":"Review UI","state":"running","model":"openai/gpt-6.1-sol","thinking":"high",
                        "activity":{"turnCount":17,"toolCount":17,"currentTool":"read"}
                    }]}]
                }))]
            }));
            ui.composer.focus();
            glib::timeout_future(Duration::from_millis(200)).await;
            let theme_button = descendants(ui.header.root.upcast_ref()).into_iter()
                .find(|widget| widget.has_css_class("appearance-toggle")).unwrap().downcast::<gtk::Button>().unwrap();
            let before = crate::tokens::active("pageBg");
            theme_button.emit_clicked();
            let opposite = crate::tokens::active("pageBg");
            theme_button.emit_clicked();
            let restored = crate::tokens::active("pageBg");
            let mut resize = Vec::new();
            for wanted in [300, 520, 340] {
                ui.rail_width.set(wanted);
                ui.apply_rail_layout();
                allocate_window(&ui.window);
                glib::timeout_future(Duration::from_millis(180)).await;
                for _ in 0..8 {
                    if (ui.rail_column.width() - wanted).abs() <= 5 { break; }
                    ui.rail_paned.queue_allocate();
                    glib::timeout_future(Duration::from_millis(100)).await;
                }
                resize.push(json!({"wanted":wanted,"actual":ui.rail_column.width(),"paned":ui.rail_paned.width(),"position":ui.rail_paned.position()}));
            }
            let before_drag = ui.rail_column.width();
            let grip = descendants(ui.rail_column.upcast_ref()).into_iter().find(|widget| widget.has_css_class("rail-grip")).unwrap();
            let controllers = grip.observe_controllers();
            let drag = (0..controllers.n_items()).filter_map(|i| controllers.item(i)).find_map(|item| item.downcast::<gtk::GestureDrag>().ok()).unwrap();
            drag.emit_by_name::<()>("drag-begin", &[&0.0_f64, &0.0_f64]);
            drag.emit_by_name::<()>("drag-update", &[&(-140.0_f64), &0.0_f64]);
            drag.emit_by_name::<()>("drag-end", &[&(-140.0_f64), &0.0_f64]);
            allocate_window(&ui.window);
            glib::timeout_future(Duration::from_millis(180)).await;
            let after_drag = ui.rail_column.width();
            ui.rail_width.set(340);
            ui.apply_rail_layout();
            if matches!(scenario.as_str(), "chat" | "gallery" | "viewer") {
                ui.apply_view(ViewMode::Chat, false);
            }
            if scenario == "tabs" {
                ui.header.set_session_tabs(true);
                ui.refresh_header();
            }
            if scenario == "reasoning" {
                ui.apply_view(ViewMode::Chat, false);
                glib::timeout_future(Duration::from_millis(200)).await;
                if let Some(popover) = descendants(ui.composer.root.upcast_ref()).into_iter().find(|widget| widget.has_css_class("think-popover")) {
                    popover.set_width_request(390);
                    // Snapshot checks must not dismiss when the operator keeps
                    // typing in another window on the shared Wayland desktop.
                    if let Some(popover) = popover.downcast_ref::<gtk::Popover>() { popover.set_autohide(false); }
                }
                ui.composer.open_thinking();
                if let Some(button) = descendants(ui.composer.root.upcast_ref()).iter()
                    .filter_map(|widget| widget.downcast_ref::<gtk::ToggleButton>())
                    .find(|button| button.has_css_class("reasoning-option") && button.label().as_deref() == Some("Low")) {
                    button.emit_clicked();
                }
            }
            if let Ok(tab) = std::env::var("PI_DESKTOP_QA_SETTINGS_TAB") {
                ui.open_settings_tab(&tab);
            } else if scenario == "settings" {
                ui.open_settings_tab("PERSONALIZATION");
            }
            let mut feature = Value::Null;
            if scenario.starts_with("compaction-") {
                feature = compaction_checks(&ui, &scenario).await;
            } else if scenario.starts_with("skills-") {
                feature = skills_checks(&ui, &scenario).await;
            } else if scenario.starts_with("queue-") {
                ui.chat.clear();
                let mut running_after_abort_ack = None;
                if scenario == "queue-idle" {
                    ui.handle_queue("fixture-queue-one");
                } else {
                    ui.composer.set_text("fixture-queue-hold");
                    ui.submit(super::composer::SubmitKind::Enter);
                    glib::timeout_future(Duration::from_millis(180)).await;
                    ui.composer.set_text("fixture-queue-one");
                    ui.submit(super::composer::SubmitKind::AltEnter);
                    ui.handle_queue("fixture-queue-two");
                    glib::timeout_future(Duration::from_millis(100)).await;
                    if scenario == "queue-stop" {
                        ui.stop();
                        glib::timeout_future(Duration::from_millis(520)).await;
                        running_after_abort_ack = Some(ui.state.borrow().running);
                    }
                    if scenario == "queue-clear" { ui.escape_streaming(); }
                    if scenario == "queue-background" { ui.new_session(); }
                }
                glib::timeout_future(Duration::from_millis(2300)).await;
                let texts = label_texts(ui.chat.list.upcast_ref());
                feature = json!({"running":ui.state.borrow().running,"pending":ui.state.borrow().pending_messages,
                    "one":texts.iter().any(|text| text == "Completed fixture-queue-one"),
                    "two":texts.iter().any(|text| text == "Completed fixture-queue-two"),
                    "restored":ui.composer.text(),"pool":ui.pool.borrow().len(),
                    "running_after_abort_ack":running_after_abort_ack,
                    "session":ui.state.borrow().session_id});
            } else if scenario.starts_with("provider-list-") {
                use crate::providers::{Providers, Provider, Model};
                let agent = crate::config::pi_agent_dir();
                let mut store = Providers::load(&agent);
                let mut provider = Provider::new("test");
                provider.base_url = "http://127.0.0.1:1/v1".into();
                provider.api = "openai-completions".into();
                let count = if scenario.ends_with("short") { 2 } else { 9 };
                provider.models = (0..count).map(|i| Model {
                    id:format!("fixture-model-{i}"), name:format!("Model {i}"), ..Model::default()
                }).collect();
                store.upsert(&provider);
                store.save_atomic(&agent).unwrap();
                ui.open_settings_tab("PROVIDERS");
                let settings = window("settings");
                let expander = descendants(settings.upcast_ref()).into_iter().filter_map(|w| w.downcast::<gtk::Expander>().ok())
                    .find(|expander| expander.label_widget().is_some_and(|label| label_texts(&label).iter().any(|t| t == "test"))).unwrap();
                // Exercise the same nested scrolling at narrow and desktop widths,
                // independent of the settings window's desktop-only navigation.
                let parent = expander.parent().unwrap().downcast::<gtk::Box>().unwrap();
                parent.remove(&expander);
                settings.set_visible(false);
                let width = if scenario.ends_with("390") { 390 } else { 1280 };
                let outer = gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never).child(&expander).build();
                let dialog = gtk::Window::builder().title("Provider list")
                    .default_width(width).default_height(720).child(&outer).build();
                expander.set_valign(gtk::Align::Start);
                dialog.present();
                expander.set_expanded(true);
                glib::timeout_future(Duration::from_millis(650)).await;
                let scroll = expander.child().unwrap().downcast::<gtk::ScrolledWindow>().unwrap();
                let rows: Vec<_> = descendants(expander.upcast_ref()).into_iter()
                    .filter(|w| w.has_css_class("provider-model-row")).collect();
                let viewport = scroll.vadjustment().page_size();
                let initial: Vec<_> = rows.iter().map(|row| bounds(row,scroll.upcast_ref())).collect();
                let adjustment = scroll.vadjustment();
                let overflow = adjustment.upper() > viewport;
                adjustment.set_value(adjustment.upper());
                glib::timeout_future(Duration::from_millis(180)).await;
                let last = bounds(rows.last().unwrap(),scroll.upcast_ref());
                adjustment.set_value(0.0);
                glib::timeout_future(Duration::from_millis(180)).await;
                feature = json!({"width":dialog.width(),"rows":initial,"viewport":viewport,
                    "scrolling":overflow,"last":last,"requested_height":scroll.min_content_height(),
                    "actual_height":scroll.height(),"count":count,
                    "foreground":crate::tokens::active("text"),"muted":crate::tokens::active("muted"),
                    "background":crate::tokens::active("cardBgSoft"),
                    "checkbox":bounds(&descendants(&rows[0]).into_iter()
                        .find(|w| w.is::<gtk::CheckButton>()).unwrap(),scroll.upcast_ref())});
            } else if scenario == "model-preferences" {
                use crate::providers::{Providers, Provider, Model};
                let agent = crate::config::pi_agent_dir();
                let mut store = Providers::load(&agent);
                let mut provider = Provider::new("test");
                provider.base_url = "http://127.0.0.1:1/v1".into();
                provider.api = "openai-completions".into();
                provider.models = vec![Model { id:"fixture-cheap".into(), name:"Cheap".into(), ..Model::default() },
                    Model { id:"fixture-other".into(), name:"Other".into(), ..Model::default() }];
                provider.models.extend((0..7).map(|i| Model {
                    id:format!("fixture-extra-{i}"), name:format!("Extra {i}"), ..Model::default()
                }));
                store.upsert(&provider);
                store.save_atomic(&agent).unwrap();
                ui.open_settings_tab("PROVIDERS");
                let dialog = window("settings");
                glib::timeout_future(Duration::from_millis(300)).await;
                let expander = descendants(dialog.upcast_ref()).into_iter().filter_map(|w| w.downcast::<gtk::Expander>().ok())
                    .find(|expander| expander.label_widget().is_some_and(|label| label_texts(&label).iter().any(|t| t == "test"))).unwrap();
                let collapsed = !expander.is_expanded();
                expander.set_expanded(true);
                glib::timeout_future(Duration::from_millis(250)).await;
                let widgets = descendants(dialog.upcast_ref());
                let checks: Vec<_> = widgets.iter().filter_map(|w| w.downcast_ref::<gtk::CheckButton>())
                    .filter(|check| check.tooltip_text().is_some_and(|text| text.starts_with("Show test/"))).collect();
                let count = checks.len();
                let model_scroll = expander.child().unwrap().downcast::<gtk::ScrolledWindow>().unwrap();
                let five_rows = widgets.iter().filter(|w| w.has_css_class("provider-model-row")).take(5)
                    .all(|row| {
                        let rect = bounds(row,model_scroll.upcast_ref());
                        let y = rect[1].as_f64().unwrap();
                        y >= 0.0 && y + rect[3].as_f64().unwrap() <= model_scroll.vadjustment().page_size() + 1.0
                    });
                let check = checks.iter().find(|check| check.tooltip_text().is_some_and(|text| text.contains("fixture-cheap"))).unwrap();
                check.set_active(false);
                let checkbox_bounds = bounds(check.upcast_ref(),dialog.upcast_ref());
                let model_tab = widgets.iter().filter_map(|w| w.downcast_ref::<gtk::ToggleButton>())
                    .find(|b| b.child().is_some_and(|child| label_texts(&child).iter().any(|text| text == "MODEL"))).unwrap();
                model_tab.set_active(true);
                let picker = widgets.iter().find(|w| w.has_css_class("default-model-picker")).unwrap().downcast_ref::<gtk::DropDown>().unwrap();
                let list = picker.model().unwrap();
                let selected = (0..list.n_items()).find(|i| list.item(*i).and_downcast::<gtk::StringObject>()
                    .is_some_and(|item| item.string().contains("test/fixture-cheap"))).unwrap();
                picker.set_selected(selected);
                glib::timeout_future(Duration::from_millis(250)).await;
                let picker_bounds = bounds(picker.upcast_ref(),dialog.upcast_ref());
                let rounded_settings = rendered_rounding(&dialog);
                button(dialog.upcast_ref(), |b| b.label().as_deref() == Some("save")).emit_clicked();
                glib::timeout_future(Duration::from_millis(500)).await;
                let config = ui.config.borrow().clone();
                let mut saved = crate::config::Config::default();
                saved.merge(&std::fs::read_to_string(crate::config::config_path().unwrap()).unwrap());
                feature = json!({"collapsed":collapsed,"checkboxes":count,"five_rows":five_rows,
                    "hidden":!config.model_visible("test","fixture-cheap"),"other_visible":config.model_visible("test","fixture-other"),
                    "default":config.default_model,"saved_default":saved.default_model,
                    "checkbox_bounds":checkbox_bounds,"picker_bounds":picker_bounds,
                    "rounded_settings":rounded_settings,
                    "saved_hidden":saved.hidden_models,"new_args":config.for_session(None,Some("new-fixture")).args(),
                    "resume_args":config.for_session(Some("/fixture/old.jsonl"),None).args()});
                for _ in 0..20 {
                    if ui.state.borrow().connection.is_connected() { break; }
                    glib::timeout_future(Duration::from_millis(100)).await;
                }
                ui.new_session();
                for _ in 0..30 {
                    if ui.state.borrow().model_provider == "test" { break; }
                    glib::timeout_future(Duration::from_millis(100)).await;
                }
                feature["started_model"] = json!(format!("{}/{}",ui.state.borrow().model_provider,ui.state.borrow().model_id));
            } else if scenario == "theme-fade" {
                glib::timeout_future(Duration::from_millis(900)).await;
                ui.theme.cycle();
                glib::timeout_future(Duration::from_millis(100)).await;
                let early = descendants(ui.window.upcast_ref()).into_iter().find(|w| w.has_css_class("theme-fade")).unwrap();
                let early_opacity = early.opacity();
                glib::timeout_future(Duration::from_millis(350)).await;
                let later_opacity = early.opacity();
                glib::timeout_future(Duration::from_millis(600)).await;
                let cleaned = !descendants(ui.window.upcast_ref()).iter().any(|w| w.has_css_class("theme-fade"));
                let settings = gtk::Settings::default().unwrap();
                settings.set_gtk_enable_animations(false);
                ui.theme.cycle();
                let reduced = !descendants(ui.window.upcast_ref()).iter().any(|w| w.has_css_class("theme-fade"));
                settings.set_gtk_enable_animations(true);
                feature = json!({"early":early_opacity,"later":later_opacity,"cleaned":cleaned,"reduced":reduced});
            } else if scenario == "long-session" {
                feature = ui.chat.qa_long_session().await;
            } else if scenario.starts_with("thought-clicks-") {
                let chat = super::chat::ChatView::new(&ui.theme);
                let width = if scenario.ends_with("390") { 390 } else { 1280 };
                let dialog = gtk::Window::builder().title("Thought click proof").transient_for(&ui.window)
                    .application(&ui.window.application().unwrap()).default_width(width).default_height(720)
                    .decorated(false).child(&chat.root).build();
                dialog.present();
                glib::timeout_future(Duration::from_millis(300)).await;
                feature = chat.qa_thought_clicks(&dialog).await;
            } else if scenario.starts_with("thought-layout") {
                let (chat, thought_window) = if scenario.ends_with("390") {
                    let chat = super::chat::ChatView::new(&ui.theme);
                    let dialog = gtk::Window::builder().title("Thought layout").transient_for(&ui.window)
                        .application(&ui.window.application().unwrap()).default_width(390).default_height(500)
                        .decorated(false).child(&chat.root).build();
                    dialog.present();
                    glib::timeout_future(Duration::from_millis(250)).await;
                    (chat, dialog)
                } else { (ui.chat.clone(), ui.window.clone().upcast::<gtk::Window>()) };
                chat.clear();
                chat.thinking_start("high");
                chat.thinking_delta("**Creating temporary proof script**");
                glib::timeout_future(Duration::from_millis(150)).await;
                let first = descendants(chat.list.upcast_ref()).into_iter()
                    .find(|w| w.has_css_class("thinking-title")).unwrap().downcast::<gtk::Label>().unwrap();
                let first_title = first.text().to_string();
                chat.thinking_delta("\n\n**Checking thinking clamp behavior**");
                glib::timeout_future(Duration::from_millis(150)).await;
                let second_title = first.text().to_string();
                chat.thinking_end("**Checking thinking clamp behavior**");
                chat.expand_thinking();
                glib::timeout_future(Duration::from_millis(500)).await;
                let body = descendants(chat.list.upcast_ref()).into_iter().find(|w| w.has_css_class("thinking-body")).unwrap();
                feature = json!({"first":first_title,"second":second_title,"final":first.text().to_string(),
                    "window":[thought_window.width(),thought_window.height()],
                    "body":bounds(&body,thought_window.upcast_ref()),"minimum":body.downcast_ref::<gtk::ScrolledWindow>().unwrap().min_content_height()});
                feature["head"] = bounds(button(chat.list.upcast_ref(), |b| b.has_css_class("thinking-head")).upcast_ref(),thought_window.upcast_ref());
                feature["text_color"] = json!(crate::tokens::active("thinkingText"));
                feature["background"] = json!(crate::tokens::active("cardBg"));
                chat.thinking_start("high");
                chat.thinking_delta(&"A reported reasoning line.\n".repeat(80));
                glib::timeout_future(Duration::from_millis(700)).await;
                let bodies: Vec<_> = descendants(chat.list.upcast_ref()).into_iter().filter(|w| w.has_css_class("thinking-body")).collect();
                let scroll = bodies.last().unwrap().downcast_ref::<gtk::ScrolledWindow>().unwrap();
                let adjustment = scroll.vadjustment();
                feature["following"] = json!(adjustment.upper() - adjustment.page_size() - adjustment.value() < 1.0);
                feature["bounded"] = json!(scroll.height() <= 120);
                chat.expand_thinking();
                glib::timeout_future(Duration::from_millis(400)).await;
                feature["expanded_height"] = json!(scroll.height());
                chat.thinking_end(&format!("**Checking thinking clamp behavior**\n\n{}", "A reported reasoning line.\n".repeat(80)));
            } else if scenario == "shortcuts" {
                super::hotkeys::show(&ui.window);
                let dialog = window("Shortcuts");
                dialog.set_size_request(390, 420);
                dialog.set_default_size(390, 420);
                glib::timeout_future(Duration::from_millis(650)).await;
                let widgets = descendants(dialog.upcast_ref());
                let scroll = widgets.iter().find_map(|w| w.downcast_ref::<gtk::ScrolledWindow>()).unwrap();
                feature = json!({"width":dialog.width(),"height":dialog.height(),
                    "scrolls":scroll.vadjustment().upper() > scroll.vadjustment().page_size(),
                    "body":bounds(scroll.upcast_ref(),dialog.upcast_ref()),
                    "close":bounds(button(dialog.upcast_ref(), |b| b.label().as_deref()==Some("Close")).upcast_ref(),dialog.upcast_ref())});
                feature["rows"] = json!(widgets.iter().filter(|w| w.has_css_class("shortcut-row")).map(|row| {
                    let key = row.first_child().unwrap();
                    let desc = key.next_sibling().unwrap();
                    json!({"key":bounds(&key,dialog.upcast_ref()),"description":bounds(&desc,dialog.upcast_ref())})
                }).collect::<Vec<_>>());
            } else if scenario == "smooth" {
                ui.chat.clear();
                ui.chat.set_smooth_streaming(true);
                ui.chat.begin_assistant();
                ui.chat.assistant_delta(0, "# Live heading\n\n**Formatted** body ".repeat(10).as_str());
                glib::timeout_future(Duration::from_millis(120)).await;
                let early = label_texts(ui.chat.list.upcast_ref());
                glib::timeout_future(Duration::from_millis(900)).await;
                let later = label_texts(ui.chat.list.upcast_ref());
                ui.chat.assistant_text_end(0, "");
                let final_labels = label_texts(ui.chat.list.upcast_ref());
                feature = json!({"early_chars":early.join("").len(),"later_chars":later.join("").len(),
                    "heading":descendants(ui.chat.list.upcast_ref()).iter().any(|w| w.has_css_class("md-h1")),
                    "cursor_final":final_labels.iter().any(|text| text.contains('▍'))});
                ui.chat.begin_assistant();
                ui.chat.assistant_delta(0, "**Cancelled** reply");
                ui.chat.turn_finish("STOPPED", "00:01", 0);
                glib::timeout_future(Duration::from_millis(250)).await;
                let labels = label_texts(ui.chat.list.upcast_ref());
                feature["abort_flushed"] = json!(labels.iter().any(|text| text == "Cancelled reply")
                    && !labels.iter().any(|text| text.contains('▍')));
                let settings = gtk::Settings::default().unwrap();
                settings.set_gtk_enable_animations(false);
                ui.chat.set_smooth_streaming(true);
                ui.chat.begin_assistant();
                ui.chat.assistant_delta(0, "Reduced motion reveals the whole reply.");
                glib::timeout_future(Duration::from_millis(120)).await;
                feature["reduced_motion"] = json!(label_texts(ui.chat.list.upcast_ref()).iter()
                    .any(|text| text.contains("Reduced motion reveals the whole reply.")));
                ui.chat.assistant_text_end(0, "");
                settings.set_gtk_enable_animations(true);
            } else if matches!(scenario.as_str(), "live-stream" | "live-wait") {
                ui.chat.clear();
                ui.config.borrow_mut().wait_for_response = scenario == "live-wait";
                ui.send(json!({"id":ui.id(),"type":"prompt","message":"Write 80 numbered short sentences about gardens. Use the word garden in each sentence. No introduction, no tools, no code."}));
                let mut early = false;
                let mut saw_running = false;
                let mut writing = false;
                for _ in 0..500 {
                    glib::timeout_future(Duration::from_millis(100)).await;
                    let running = ui.state.borrow().running;
                    saw_running |= running;
                    writing |= ui.state.borrow().phase.label() == "WRITING";
                    if running {
                        early |= descendants(ui.chat.list.upcast_ref()).iter().any(|w|
                            (w.has_css_class("md-p") || w.has_css_class("md-h1"))
                            && w.downcast_ref::<gtk::Label>().is_some_and(|l| !l.text().is_empty()));
                    }
                    if saw_running && !running { break; }
                }
                let texts = label_texts(ui.chat.list.upcast_ref());
                feature = json!({"real_provider":true,"early":early,"running_early":saw_running,
                    "running_final":ui.state.borrow().running,"phase":if writing { "WRITING" } else { "THINKING" },
                    "final":texts.iter().any(|text| text.to_lowercase().contains("garden")),
                    "cursor_final":texts.iter().any(|text| text.ends_with('▍'))});
            } else if matches!(scenario.as_str(), "stream" | "thinking" | "wait") {
                ui.chat.clear();
                ui.config.borrow_mut().wait_for_response = scenario == "wait";
                ui.send(json!({"id":ui.id(),"type":"prompt","message":if scenario == "thinking" { "fixture-thinking" } else { "fixture-stream" }}));
                glib::timeout_future(Duration::from_millis(400)).await;
                let labels = label_texts(ui.chat.list.upcast_ref());
                let early = labels.iter().any(|text| text.contains(if scenario == "thinking" { "Thinking fixture is visible" } else { "abcdefghij" }));
                let phase = ui.state.borrow().phase.label().to_string();
                let running_early = ui.state.borrow().running;
                glib::timeout_future(Duration::from_millis(1900)).await;
                let labels = label_texts(ui.chat.list.upcast_ref());
                let marker = if scenario == "thinking" { "Thinking finished.".into() } else { "abcdefghij".repeat(80) };
                let final_text = labels.iter().any(|text| text.contains(&marker));
                feature = json!({"early":early,"phase":phase,"running_early":running_early,"running_final":ui.state.borrow().running,
                    "final":final_text,"cursor_final":labels.iter().any(|text| text.ends_with('▍'))});
            } else if scenario == "tools" {
                ui.chat.clear();
                let names = ["read", "edit", "write", "bash", "grep", "web_search", "subagent", "mcp__fixture", "todo"];
                for name in names {
                    ui.on_record(&json!({"type":"tool_execution_start","toolCallId":name,"toolName":name,"args":{"path":"fixture.txt"}}));
                    if name != "todo" {
                        ui.on_record(&json!({"type":"tool_execution_end","toolCallId":name,"toolName":name,"result":{"content":[{"type":"text","text":"Fixture completed"}]}}));
                    }
                }
                let widgets = descendants(ui.chat.list.upcast_ref());
                feature = json!({"icons":widgets.iter().filter(|w| w.has_css_class("tool-file-icon") && w.is_visible()).count(),
                    "running":widgets.iter().filter(|w| w.has_css_class("tool-running") && w.is_visible()).count(),
                    "names":label_texts(ui.chat.list.upcast_ref())});
            } else if scenario == "status" {
                ui.on_record(&json!({"type":"agent_start"}));
                ui.on_record(&json!({"type":"agent_settled"}));
                let active_done = !ui.state.borrow().running && ui.state.borrow().phase.label() == "DONE";
                let session = crate::state::RemoteSession {
                    path:"/fixture/background.jsonl".into(), session_id:"background".into(), name:Some("Background fixture".into()),
                    model:None, preview:None, mtime:0, last_response:None,
                };
                ui.state.borrow_mut().sessions.push(session.clone());
                let key = Rc::new(std::cell::RefCell::new(session.session_id.clone()));
                ui.activity.borrow_mut().insert(session.session_id.clone(), crate::state::SessionActivity {
                    running:true, phase:"WRITING".into(), started:Some(std::time::Instant::now()), unread:false, waiting:false,
                });
                ui.on_background_event(&key, crate::rpc::RpcEvent::Record(json!({"type":"agent_settled"})));
                let snapshot = ui.activity_snapshot(&ui.state.borrow());
                let background_done = [&session.path, &session.session_id].iter().all(|key|
                    snapshot.get(*key).is_some_and(|a| !a.running && a.phase == "DONE" && a.started.is_none()));
                let index = ui.state.borrow().sessions.len() - 1;
                ui.close_tab(index);
                let closed = ui.closed_tabs.borrow().contains(&session.path);
                ui.reopen_tab();
                let reopened = !ui.closed_tabs.borrow().contains(&session.path);
                for _ in 0..20 {
                    glib::timeout_future(Duration::from_millis(100)).await;
                    if ui.state.borrow().connection.is_connected() { break; }
                }
                feature = json!({"active_done":active_done,"background_done":background_done,"closed":closed,
                    "reopened":reopened,"running_after_select":ui.state.borrow().running});
            } else if matches!(scenario.as_str(), "git-ux" | "git-clean") {
                ui.select_nav(5);
                glib::timeout_future(Duration::from_millis(300)).await;
                feature = if scenario == "git-ux" { ui.git.qa_ux().await } else { ui.git.qa_clean().await };
            } else if scenario == "git-repository" {
                ui.select_nav(5);
                glib::timeout_future(Duration::from_millis(300)).await;
                let workspace_before = ui.config.borrow().effective_workspace().to_string();
                feature = ui.git.qa_repository().await;
                ui.select_nav(2);
                ui.select_nav(5);
                glib::timeout_future(Duration::from_millis(200)).await;
                feature["after_navigation"] = ui.git.qa_state();
                feature["chat_workspace_unchanged"] = json!(workspace_before == ui.config.borrow().effective_workspace());
            } else if scenario.starts_with("git") {
                ui.select_nav(5);
                glib::timeout_future(Duration::from_millis(300)).await;
                let initial = ui.git.qa_state();
                let texts = label_texts(ui.git.root.upcast_ref());
                let partial_rows = descendants(ui.git.root.upcast_ref()).into_iter()
                    .filter(|w| w.has_css_class("git-file") && label_texts(w).iter().any(|text| text == "partial.txt")).count();
                ui.git.preview_first();
                glib::timeout_future(Duration::from_millis(if scenario == "git-large" { 700 } else { 250 })).await;
                feature = json!({"state":initial,"partial_rows":partial_rows,"labels":texts,
                    "diff_rows":descendants(ui.git.root.upcast_ref()).iter().filter(|w| w.has_css_class("diff-line")).count()});
                if scenario == "git-large" {
                    let widgets = descendants(ui.git.root.upcast_ref());
                    let scroll = widgets.iter().find(|w| w.has_css_class("git-diff-scroll")).unwrap().downcast_ref::<gtk::ScrolledWindow>().unwrap();
                    feature["truncated"] = json!(label_texts(ui.git.root.upcast_ref()).iter().any(|t| t.contains("2,000 lines")));
                    feature["horizontal_scroll"] = json!(scroll.hadjustment().upper() > scroll.hadjustment().page_size());
                    feature["unellipsized"] = json!(widgets.iter().filter(|w| w.has_css_class("diff-text"))
                        .all(|w| w.downcast_ref::<gtk::Label>().is_some_and(|l| l.ellipsize() == gtk::pango::EllipsizeMode::None)));
                } else if scenario == "git-workbench" {
                    feature["workbench"] = ui.git.qa_workbench().await;
                    let controllers = ui.window.observe_controllers();
                    let controller = (0..controllers.n_items()).find_map(|i|
                        controllers.item(i).and_downcast::<gtk::EventControllerKey>()).unwrap();
                    let handled = controller.emit_by_name::<bool>("key-pressed",
                        &[&gtk::gdk::Key::f, &0_u32, &gtk::gdk::ModifierType::CONTROL_MASK]);
                    let focused = gtk::prelude::GtkWindowExt::focus(&ui.window)
                        .is_some_and(|w| w.is_ancestor(&ui.git.root));
                    feature["filter_shortcut"] = json!(handled && focused && ui.stack.visible_child_name().as_deref() == Some("git"));
                } else if scenario == "git-history" {
                    feature["history"] = ui.git.qa_history().await;
                } else if scenario == "git-390" {
                    // Exercise the Git component's actual narrow allocation, not
                    // the desktop shell's intentional minimum width.
                    let narrow = super::git::GitUi::build(std::path::PathBuf::from(ui.config.borrow().workspace.clone()));
                    let window = gtk::Window::builder().title("Git workbench")
                        .default_width(390).default_height(840).decorated(false).child(&narrow.root).build();
                    let hold = narrow.clone();
                    window.connect_destroy(move |_| { let _ = &hold; });
                    window.present();
                    glib::timeout_future(Duration::from_millis(600)).await;
                    feature["narrow"] = json!({"width":window.width(),"height":window.height(),
                        "state":narrow.qa_state(),"bounds":bounds(narrow.root.upcast_ref(), window.upcast_ref()),
                        "controls":descendants(narrow.root.upcast_ref()).iter()
                            .filter(|w| w.is_mapped() && w.is::<gtk::Button>())
                            .map(|w| bounds(w, window.upcast_ref())).collect::<Vec<_>>()});
                } else if scenario == "git-actions" {
                    button(ui.git.root.upcast_ref(), |b| b.label().as_deref() == Some("Stage all")).emit_clicked();
                    glib::timeout_future(Duration::from_millis(300)).await;
                    let staged = ui.git.qa_state();
                    let entry = descendants(ui.git.root.upcast_ref()).into_iter().find(|w| w.has_css_class("git-commit-entry")).unwrap().downcast::<gtk::Entry>().unwrap();
                    entry.set_text("Fixture commit");
                    button(ui.git.root.upcast_ref(), |b| b.label().as_deref() == Some("Commit")).emit_clicked();
                    glib::timeout_future(Duration::from_millis(400)).await;
                    let committed = ui.git.qa_state();
                    entry.set_text("Do not commit an empty index");
                    entry.emit_activate();
                    glib::timeout_future(Duration::from_millis(150)).await;
                    feature["staged_all"] = staged;
                    feature["committed"] = committed;
                    feature["empty_enter_status"] = ui.git.qa_state()["status"].clone();
                } else if scenario == "git-recovery" {
                    button(ui.git.root.upcast_ref(), |b| b.label().as_deref() == Some("Abort merge")).emit_clicked();
                    button(window("Abort operation?").upcast_ref(), |b| b.label().as_deref() == Some("Abort")).emit_clicked();
                    glib::timeout_future(Duration::from_millis(400)).await;
                    feature["aborted"] = ui.git.qa_state();
                    let dropdown = descendants(ui.git.root.upcast_ref()).into_iter().find(|w| w.has_css_class("git-branches"))
                        .unwrap().downcast::<gtk::DropDown>().unwrap();
                    dropdown.set_selected(1);
                    glib::timeout_future(Duration::from_millis(400)).await;
                    feature["switched"] = ui.git.qa_state();
                }
            } else if scenario == "plan-bar" {
                let before_bounds = bounds(ui.status.root.upcast_ref(), ui.window.upcast_ref());
                let mut single = json!({});
                for (key, name) in [("plan-a", "Session A"), ("plan-b", "Session B")] {
                    let request = crate::extension_ui::Request::parse(&json!({"type":"extension_ui_request","id":key,
                        "method":"select","title":"Plan mode - what next?",
                        "options":["Execute the plan (track progress)","Stay in plan mode","Refine the plan"]})).unwrap();
                    let handle = ui.rpc.borrow().clone();
                    let id = request.id.clone();
                    ui.plan_bar.push(key.into(), name.into(), request, move |response| handle.send(crate::extension_ui::response_json(&id, &response)));
                    if key == "plan-a" {
                        glib::timeout_future(Duration::from_millis(250)).await;
                        single = plan_state(&ui.plan_bar, ui.window.upcast_ref());
                    }
                }
                glib::timeout_future(Duration::from_millis(250)).await;
                let multiple = plan_state(&ui.plan_bar, ui.window.upcast_ref());
                descendants(ui.plan_bar.root.upcast_ref()).into_iter().find_map(|w| w.downcast::<gtk::MenuButton>().ok()
                    .filter(|b| b.tooltip_text().as_deref() == Some("Session A — Plan"))).unwrap().popup();
                button(ui.plan_bar.root.upcast_ref(), |b| b.label().as_deref() == Some("Stay in plan mode")).emit_clicked();
                let remaining = label_texts(ui.plan_bar.root.upcast_ref());
                let lines: Vec<_> = (0..12).map(|index| format!("{} Step {}", if index < 3 { "☑" } else { "☐" }, index + 1)).collect();
                ui.on_extension_ui(&json!({"type":"extension_ui_request","method":"setWidget","widgetKey":"plan-todos","widgetLines":lines}));
                ui.apply_view(ViewMode::Chat, false);
                glib::timeout_future(Duration::from_millis(300)).await;
                feature = json!({"both":multiple["menus"] == json!(["Session A — Plan","Session B — Plan"]),
                    "remaining_b":remaining.contains(&"Plan".into()) && !remaining.iter().any(|text| text.contains("Session A")),
                    "pending":ui.plan_bar.is_pending(),"rail_visible":ui.rail.root.is_mapped(),
                    "items":descendants(ui.rail.root.upcast_ref()).iter().filter(|w| w.has_css_class("rail-plan-item")).count(),
                    "current":descendants(ui.rail.root.upcast_ref()).iter().filter(|w| w.has_css_class("rail-plan-row") && w.has_css_class("current")).count(),
                    "counter":label_texts(ui.rail.root.upcast_ref()).contains(&"Plan 3/12".into()),
                    "single":single,"multiple":multiple,"remaining":plan_state(&ui.plan_bar,ui.window.upcast_ref()),
                    "bar_before":before_bounds,"bar_after":bounds(ui.plan_bar.root.upcast_ref(),ui.window.upcast_ref())});
            } else if scenario == "plan-single" {
                let before = bounds(ui.status.root.upcast_ref(),ui.window.upcast_ref());
                push_plan(&ui, "plan-single-select", "Single", false);
                glib::timeout_future(Duration::from_millis(300)).await;
                let initial = plan_state(&ui.plan_bar,ui.window.upcast_ref());
                button(ui.plan_bar.root.upcast_ref(), |b| b.label().as_deref() == Some("Refine")).emit_clicked();
                let select_answered = !ui.plan_bar.is_pending();
                push_plan(&ui, "plan-single-confirm", "Single", true);
                glib::timeout_future(Duration::from_millis(250)).await;
                let confirm = plan_state(&ui.plan_bar,ui.window.upcast_ref());
                button(ui.plan_bar.root.upcast_ref(), |b| b.label().as_deref() == Some("Stay in plan")).emit_clicked();
                let confirm_answered = !ui.plan_bar.is_pending();
                push_plan(&ui, "plan-single-preview", "Single", false);
                glib::timeout_future(Duration::from_millis(250)).await;
                feature = json!({"before":before,"initial":initial,"confirm":confirm,
                    "select_answered":select_answered,"confirm_answered":confirm_answered,
                    "final":plan_state(&ui.plan_bar,ui.window.upcast_ref())});
            } else if scenario == "plan-single-390" {
                let narrow = super::plan_bar::PlanBar::build();
                let window = gtk::Window::builder().title("Plan bar")
                    .default_width(390).default_height(48).decorated(false).child(&narrow.root).build();
                let request = crate::extension_ui::Request::parse(&json!({"type":"extension_ui_request","id":"narrow","method":"select",
                    "title":"Plan mode - what next?","options":["Execute the plan (track progress)","Stay in plan mode","Refine the plan"]})).unwrap();
                narrow.push("narrow".into(),"Single".into(),request, |_| {});
                let hold = narrow.clone();
                window.connect_destroy(move |_| { let _ = &hold; });
                window.present();
                glib::timeout_future(Duration::from_millis(500)).await;
                feature = json!({"width":window.width(),"height":window.height(),
                    "plan":plan_state(&narrow,window.upcast_ref())});
            } else if scenario == "models" {
                button(ui.window.upcast_ref(), |button| button.has_css_class("model-chip")).emit_clicked();
                glib::timeout_future(Duration::from_millis(150)).await;
                let search = descendants(ui.window.upcast_ref()).into_iter()
                    .find(|widget| widget.has_css_class("palette-search-entry") && widget.is_mapped())
                    .and_downcast::<gtk::Entry>().unwrap();
                let focused = gtk::prelude::GtkWindowExt::focus(&ui.window)
                    .is_some_and(|focus| focus == search || focus.is_ancestor(&search))
                    && super::focus_is_text_input(&ui.window);
                let mut end = 0;
                search.insert_text("test/fixture-cheap", &mut end);
                feature = json!({"focused": focused, "text":search.text().as_str(),
                    "matches":descendants(ui.window.upcast_ref()).into_iter().filter(|w| w.is_mapped() && w.has_css_class("palette-model-id")).count()});
            } else if matches!(scenario.as_str(), "gallery" | "viewer") {
                let root = ui.window.upcast_ref();
                let gallery = descendants(root).into_iter().find(|w| w.has_css_class("chat-gallery")).unwrap();
                let next = button(&gallery, |b| b.tooltip_text().as_deref() == Some("Next image"));
                next.emit_clicked();
                if scenario == "viewer" {
                    button(&gallery, |b| b.has_css_class("chat-gallery-image")).emit_clicked();
                    let viewer = window("Image preview");
                    viewer.set_size_request(-1, -1);
                    viewer.set_default_size(390, 520);
                    glib::timeout_future(Duration::from_millis(350)).await;
                    feature = json!({"width":viewer.width(), "height":viewer.height(),
                        "next":bounds(&button(viewer.upcast_ref(), |b| b.tooltip_text().as_deref() == Some("Next image")).upcast(), viewer.upcast_ref())});
                } else {
                    glib::timeout_future(Duration::from_millis(200)).await;
                    feature = json!({"window_width":ui.window.width(), "gallery":bounds(&gallery, root),
                        "next":bounds(next.upcast_ref(), root),
                        "page_two":descendants(&gallery).into_iter().find_map(|w| w.downcast::<gtk::Label>().ok().filter(|l| l.text() == "2 / 2")).is_some()});
                }
            } else if scenario.starts_with("compact-") {
                let (tab, label) = match scenario.as_str() {
                    "compact-memory" => ("MEMORY", "Compact memory"),
                    "compact-system" => ("SOUL", "Compact system prompt"),
                    _ => ("SOUL", "Compact personality"),
                };
                ui.open_settings_tab(tab);
                let settings = window("settings");
                button(settings.upcast_ref(), |b| b.label().as_deref() == Some(label)).emit_clicked();
                let picker = window(label);
                let dropdown = descendants(picker.upcast_ref()).into_iter()
                    .find_map(|w| w.downcast::<gtk::DropDown>().ok()).unwrap();
                dropdown.set_selected(1);
                button(picker.upcast_ref(), |b| b.label().as_deref() == Some("Compact")).emit_clicked();
                for _ in 0..20 {
                    glib::timeout_future(Duration::from_millis(100)).await;
                    let applied = descendants(settings.upcast_ref()).into_iter().any(|w|
                        w.downcast::<gtk::Label>().is_ok_and(|l| l.text().contains("characters. Review and save")));
                    if applied {
                        feature = json!({"applied":true});
                        break;
                    }
                }
            } else if scenario == "updates" {
                ui.open_settings_tab("UPDATES");
                let settings = window("settings");
                button(settings.upcast_ref(), |b| b.label().as_deref() == Some("Check now")).emit_clicked();
                for _ in 0..50 {
                    glib::timeout_future(Duration::from_millis(100)).await;
                    if descendants(settings.upcast_ref()).into_iter().any(|w| w.downcast::<gtk::LinkButton>()
                        .is_ok_and(|b| b.label().as_deref() == Some("Open release on GitHub"))) {
                        feature = json!({"release_link":true});
                        break;
                    }
                }
            }
            glib::timeout_future(Duration::from_millis(450)).await;
            let root: &gtk::Widget = ui.window.upcast_ref();
            let widgets = descendants(root);
            let controls: Vec<Value> = widgets.iter().filter(|widget|
                widget.is_mapped() && ["model-chip","mode-switch","mode-option","settings-button","reasoning-option","rail-toggle"]
                    .iter().any(|class| widget.has_css_class(class)))
                .map(|widget| json!({"classes":widget.css_classes().iter().map(|name| name.to_string()).collect::<Vec<_>>(),"bounds":bounds(widget,root)})).collect();
            let labels: Vec<String> = widgets.iter().filter_map(|widget| widget.downcast_ref::<gtk::Label>())
                .map(|label| label.text().to_string()).collect();
            let horizontal_overflow = [ui.header.root.upcast_ref::<gtk::Widget>(), ui.stack.upcast_ref(), ui.rail_column.upcast_ref(), ui.plan_bar.root.upcast_ref()]
                .iter().filter(|widget| widget.is_mapped()).any(|widget| widget.compute_bounds(root)
                    .is_some_and(|rect| rect.x() < 0.0 || rect.x() + rect.width() > ui.window.width() as f32 + 1.0));
            if scenario.starts_with("git") {
                feature["geometry"] = json!({
                    "root":bounds(ui.git.root.upcast_ref(), root),
                    "controls":descendants(ui.git.root.upcast_ref()).iter()
                        .filter(|w| w.is_mapped() && (w.is::<gtk::Button>() || w.is::<gtk::ListBoxRow>() || w.is::<gtk::SearchEntry>()))
                        .map(|w| bounds(w, root)).collect::<Vec<_>>(),
                    "foreground":crate::tokens::active("text"), "background":crate::tokens::active("canvas"),
                    "selected_background":crate::tokens::active("selectedBg")});
            }
            let report = json!({
                "window":[ui.window.width(),ui.window.height()], "scenario":scenario,
                "app_version":crate::APP_VERSION,
                "footer_version":descendants(ui.sidebar.root.upcast_ref()).iter()
                    .find(|w| w.has_css_class("footer-version"))
                    .and_then(|w| w.downcast_ref::<gtk::Label>()).map(|label| label.text().to_string()),
                "feature":feature,
                "theme_round_trip":{"before":before,"opposite":opposite,"restored":restored},
                "rail_resizes":resize,"rail":bounds(ui.rail_column.upcast_ref(),root),
                "drag_handler":{"before":before_drag,"after":after_drag},
                "controls":controls,
                "header_borders":widgets.iter().filter(|widget| widget.is_mapped() &&
                    ["model-chip","theme-button","mode-switch","session-tab-group"].iter().any(|class| widget.has_css_class(class)))
                    .map(border_widths).collect::<Vec<_>>(),
                "header_outer_border":border_widths(ui.header.root.upcast_ref()),
                "header_icons":descendants(ui.header.root.upcast_ref()).iter()
                    .filter(|widget| widget.is_mapped() && widget.is::<gtk::Image>())
                    .map(|widget| json!({"detail":widget.has_css_class("model-chip-chevron"),
                        "bounds":bounds(widget,root)})).collect::<Vec<_>>(),
                "approval_bounds":bounds(ui.plan_bar.root.upcast_ref(),root),
                "raw_snapshot_visible":labels.iter().any(|text| text.contains(crate::subagents::WIDGET_PREFIX)),
                "connected_visible":ui.status.conn_text.is_visible() && ui.status.conn_text.is_mapped(),
                "tabs_visible":widgets.iter().any(|widget| widget.has_css_class("session-tabs") && widget.is_mapped()),
                "code_foreground":crate::tokens::active("mdCodeBlock"),"card_background":crate::tokens::active("cardBg"),
                "settings_visible":ui.header.settings.is_mapped(),
                "horizontal_overflow":horizontal_overflow,
                "rounded_nodes":rendered_rounding(ui.window.upcast_ref()),
                "popovers":widgets.iter().filter(|widget| widget.is::<gtk::Popover>()).map(|widget| json!({"mapped":widget.is_mapped(),"visible":widget.is_visible(),"bounds":bounds(widget,root)})).collect::<Vec<_>>(),
                "text":["Sub-agent JSON is parsed into the rail, not hidden in the composer."],
            });
            std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).expect("write QA report");
        });
    });
}

async fn compaction_checks(ui: &Rc<AppUi>, scenario: &str) -> Value {
    ui.open_settings_tab("COMPACTION");
    let settings = window("settings");
    let widgets = descendants(settings.upcast_ref());
    let nav = widgets.iter().find(|w| w.has_css_class("settings-nav")).unwrap();
    let mut labels = Vec::new();
    let mut child = nav.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        labels.extend(label_texts(&widget));
    }
    let tools = labels.iter().position(|label| label == "TOOLS").unwrap();
    let compaction = labels.iter().position(|label| label == "COMPACTION").unwrap();
    let advanced = labels.iter().position(|label| label == "ADVANCED").unwrap();
    let under_tools = tools < compaction && compaction < advanced;
    let page = widgets.iter().find(|w| w.has_css_class("compaction-page")).unwrap();
    let switch = descendants(page).into_iter().find_map(|w| w.downcast::<gtk::Switch>().ok()).unwrap();
    let scale = widgets.iter().find(|w| w.has_css_class("compaction-trigger"))
        .and_then(|w| w.downcast_ref::<gtk::Scale>()).unwrap();
    let model = widgets.iter().find(|w| w.has_css_class("compaction-model"))
        .and_then(|w| w.downcast_ref::<gtk::DropDown>()).unwrap();
    let thinking = widgets.iter().find(|w| w.has_css_class("compaction-thinking"))
        .and_then(|w| w.downcast_ref::<gtk::DropDown>()).unwrap();
    switch.set_active(true);
    scale.set_value(73.0);
    let choices = model.model().unwrap();
    let selected = (0..choices.n_items()).find(|i| choices.item(*i)
        .and_downcast::<gtk::StringObject>().is_some_and(|item| item.string().contains("test/fixture-cheap"))).unwrap();
    model.set_selected(selected);
    thinking.set_selected(1);
    let recommended: Vec<String> = (0..thinking.model().unwrap().n_items())
        .filter_map(|i| thinking.model().unwrap().item(i).and_downcast::<gtk::StringObject>())
        .map(|item| item.string().to_string()).filter(|label| label.contains("Recommended")).collect();
    let session = ui.state.borrow().session_id.clone();
    let chat_thinking = ui.config.borrow().thinking;
    // Saving while busy must not restart the RPC fixture or kill a real turn.
    ui.state.borrow_mut().running = true;
    button(settings.upcast_ref(), |b| b.label().as_deref() == Some("save")).emit_clicked();
    let running_kept = ui.state.borrow().running && ui.state.borrow().session_id == session;
    ui.state.borrow_mut().running = false;
    let loaded = crate::config::Config::load();
    let persisted = loaded.compaction_custom && loaded.compaction_trigger == 73
        && loaded.compaction_model == "test/fixture-cheap"
        && loaded.compaction_thinking == crate::config::Thinking::Minimal
        && loaded.thinking == chat_thinking;
    ui.open_settings_tab("COMPACTION");
    let settings = window("settings");
    let widgets = descendants(settings.upcast_ref());
    let page = widgets.iter().find(|w| w.has_css_class("compaction-page")).unwrap().clone();
    let reference_switch = widgets.iter().filter_map(|w| w.downcast_ref::<gtk::Switch>())
        .find(|w| !w.is_ancestor(&page)).unwrap();
    let reference_switch_height = reference_switch.measure(gtk::Orientation::Vertical, -1).1;
    let restored = descendants(&page).into_iter().find_map(|w| w.downcast::<gtk::Scale>().ok())
        .is_some_and(|scale| scale.value() == 73.0);
    let dialog = if scenario.ends_with("390") {
        page.parent().unwrap().downcast::<gtk::Box>().unwrap().remove(&page);
        settings.set_visible(false);
        let content = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
            .child(&page).build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("pi-settings");
        content.set_vexpand(true);
        root.append(&content);
        let dialog = gtk::Window::builder().title("Compaction").default_width(390)
            .default_height(800).decorated(false).child(&root).build();
        dialog.add_css_class("pi-settings");
        dialog.present();
        dialog
    } else {
        settings.set_size_request(1280, 800);
        settings.set_default_size(1280, 800);
        settings
    };
    glib::timeout_future(Duration::from_millis(650)).await;
    let controls: Vec<Value> = descendants(&page).iter().filter(|w|
        w.is::<gtk::Scale>() || w.is::<gtk::DropDown>())
        .map(|w| bounds(w, dialog.upcast_ref())).collect();
    let switch = descendants(&page).into_iter().find(|w| w.is::<gtk::Switch>()).unwrap();
    let switch_row = descendants(&page).into_iter().find(|w| w.has_css_class("settings-row")).unwrap();
    let removed_copy = !label_texts(&page).iter().any(|text| text.contains("Off keeps Pi's own settings.")
        || text.contains("Requires the npm installation of Pi and Node.js on the selected host."));
    let overflow = descendants(&page).iter().filter(|w| w.is_mapped()).any(|w|
        w.compute_bounds(&dialog).is_some_and(|r| r.x() < 0.0 || r.x() + r.width() > dialog.width() as f32 + 1.0));
    json!({"under_tools":under_tools,"persisted":persisted,"running_kept":running_kept,"restored":restored,
        "recommended":recommended,"width":dialog.width(),"height":dialog.height(),
        "page":bounds(&page, dialog.upcast_ref()),"controls":controls,"overflow":overflow,
        "switch":bounds(&switch, dialog.upcast_ref()),"switch_row":bounds(&switch_row, dialog.upcast_ref()),
        "reference_switch_height":reference_switch_height,"removed_copy":removed_copy,
        "foreground":crate::tokens::active("text"),"muted":crate::tokens::active("muted"),
        "background":crate::tokens::active("pageBg")})
}

async fn skills_wait(ui: &super::skills::SkillsUi) {
    for _ in 0..150 {
        if !ui.is_busy() { break; }
        glib::timeout_future(Duration::from_millis(100)).await;
    }
    assert!(!ui.is_busy(), "Skill operation timed out");
    assert!(!ui.status.has_css_class("error"), "{}", ui.status.text());
    glib::timeout_future(Duration::from_millis(180)).await;
}

async fn skills_checks(ui: &Rc<AppUi>, scenario: &str) -> Value {
    let sidebar = ui.sidebar.nav.len() == 7
        && label_texts(ui.sidebar.nav[6].button.upcast_ref()).iter().any(|text| text == "Skills");
    ui.select_nav(6);
    skills_wait(&ui.skills).await;
    let loaded = ui.skills.count() == 3;
    if let Ok(path) = std::env::var("PI_DESKTOP_SNAPSHOT") {
        crate::snapshot(ui.window.upcast_ref(), &format!("{path}.sidebar.png"));
    }
    ui.state.borrow_mut().running = true;
    ui.skills.apply.emit_clicked();
    let running_guard = ui.state.borrow().running && ui.skills.status.has_css_class("error");
    ui.state.borrow_mut().running = false;
    let session = ui.state.borrow().session_id.clone();
    ui.skills.apply.emit_clicked();
    for _ in 0..50 {
        if ui.state.borrow().connection.is_connected() { break; }
        glib::timeout_future(Duration::from_millis(100)).await;
    }
    let reloaded = ui.state.borrow().connection.is_connected() && ui.state.borrow().session_id == session;
    ui.stack.remove(&ui.skills.root);
    let width = if scenario.ends_with("390") { 390 } else { 1280 };
    let dialog = gtk::Window::builder().title("Skills library").default_width(width)
        .default_height(800).decorated(false).child(&ui.skills.root).build();
    dialog.present();
    glib::timeout_future(Duration::from_millis(400)).await;
    let alpha = ui.skills.items().into_iter().find(|s| s.name == "alpha").unwrap();
    let check = descendants(ui.skills.list.upcast_ref()).into_iter()
        .find_map(|w| w.downcast::<gtk::CheckButton>().ok()).unwrap();
    let physical_checkbox = std::env::var("GDK_BACKEND").as_deref() == Ok("x11");
    if physical_checkbox {
        let output = std::process::Command::new("xdotool")
            .args(["search", "--onlyvisible", "--name", "^Skills library$"]).output().unwrap();
        assert!(output.status.success(), "Skills test window was not found");
        let id = String::from_utf8(output.stdout).unwrap().lines().last().unwrap().to_string();
        let rect = check.compute_bounds(&dialog).unwrap();
        assert!(std::process::Command::new("xdotool").args(["mousemove", "--window", &id,
            &((rect.x() + rect.width() / 2.0) as i32).to_string(),
            &((rect.y() + rect.height() / 2.0) as i32).to_string()]).status().unwrap().success());
        glib::timeout_future(Duration::from_millis(100)).await;
        assert!(std::process::Command::new("xdotool").args(["click", "1"]).status().unwrap().success());
        glib::timeout_future(Duration::from_millis(150)).await;
    } else {
        check.set_active(false);
    }
    skills_wait(&ui.skills).await;
    let toggled = !ui.skills.items().into_iter().find(|s| s.key == alpha.key).unwrap().enabled;
    ui.skills.refresh();
    skills_wait(&ui.skills).await;
    let persisted = !ui.skills.items().into_iter().find(|s| s.key == alpha.key).unwrap().enabled;
    ui.skills.request(json!({"action":"group","key":alpha.key,"group":"Writing"}), None);
    skills_wait(&ui.skills).await;
    let grouped = ui.skills.items().into_iter().any(|s| s.key == alpha.key && s.group == "Writing");
    let expander = descendants(ui.skills.list.upcast_ref()).into_iter()
        .filter_map(|w| w.downcast::<gtk::Expander>().ok())
        .find(|e| e.label().is_some_and(|text| text.starts_with("Writing"))).unwrap();
    expander.set_expanded(false);
    ui.skills.search.set_text("alpha");
    let collapse_retained = descendants(ui.skills.list.upcast_ref()).into_iter()
        .filter_map(|w| w.downcast::<gtk::Expander>().ok()).all(|e| !e.is_expanded());
    ui.skills.search.set_text("beta");
    let searched = descendants(ui.skills.list.upcast_ref()).iter()
        .filter(|w| w.has_css_class("skills-name")).count() == 1;
    let name = descendants(ui.skills.list.upcast_ref()).into_iter()
        .find(|w| w.has_css_class("skills-name")).unwrap().downcast::<gtk::Button>().unwrap();
    name.emit_clicked();
    skills_wait(&ui.skills).await;
    let reader = window("beta");
    let read = label_texts(reader.upcast_ref()).iter().any(|s| s.contains("supporting references"));
    reader.close();
    ui.skills.add.emit_clicked();
    glib::timeout_future(Duration::from_millis(200)).await;
    let create = window("Add skill");
    let entries: Vec<_> = descendants(create.upcast_ref()).into_iter()
        .filter_map(|w| w.downcast::<gtk::Entry>().ok()).collect();
    entries[0].set_text("created-in-ui");
    entries[1].set_text("Created through the native form");
    let button = descendants(create.upcast_ref()).into_iter()
        .filter_map(|w| w.downcast::<gtk::Button>().ok())
        .find(|b| b.label().as_deref() == Some("Create skill")).unwrap();
    button.emit_clicked();
    skills_wait(&ui.skills).await;
    let created = ui.skills.items().into_iter().any(|s| s.name == "created-in-ui");
    ui.skills.request(json!({"action":"remove","key":alpha.key}), None);
    skills_wait(&ui.skills).await;
    let removed = ui.skills.items().into_iter().any(|s| s.key == alpha.key && s.removed);
    ui.skills.request(json!({"action":"restore","key":alpha.key}), None);
    skills_wait(&ui.skills).await;
    let restored = ui.skills.items().into_iter().any(|s| s.key == alpha.key && !s.removed);
    ui.skills.search.set_text("");
    for widget in descendants(ui.skills.list.upcast_ref()) {
        if let Some(expander) = widget.downcast_ref::<gtk::Expander>() { expander.set_expanded(true); }
    }
    glib::timeout_future(Duration::from_millis(500)).await;
    let root: &gtk::Widget = dialog.upcast_ref();
    let controls: Vec<_> = descendants(ui.skills.root.upcast_ref()).iter()
        .filter(|w| w.is_mapped() && (w.is::<gtk::Button>() || w.is::<gtk::CheckButton>()
            || w.is::<gtk::Entry>() || w.is::<gtk::DropDown>()))
        .map(|w| bounds(w, root)).collect();
    let overflow = controls.iter().any(|b| b[0].as_f64().unwrap() < 0.0
        || b[0].as_f64().unwrap() + b[2].as_f64().unwrap() > dialog.width() as f64 + 1.0);
    json!({"sidebar":sidebar,"loaded":loaded,"toggled":toggled,"persisted":persisted,"physical_checkbox":physical_checkbox,
        "running_guard":running_guard,"reloaded":reloaded,
        "grouped":grouped,"collapse_retained":collapse_retained,"searched":searched,"read":read,
        "created":created,"removed":removed,"restored":restored,"width":dialog.width(),"height":dialog.height(),
        "root":bounds(ui.skills.root.upcast_ref(),root),"controls":controls,"overflow":overflow,
        "foreground":crate::tokens::active("text"),"muted":crate::tokens::active("muted"),
        "background":crate::tokens::active("canvas")})
}

fn push_plan(ui: &AppUi, id: &str, session: &str, confirm: bool) {
    let request = crate::extension_ui::Request::parse(&json!({"type":"extension_ui_request","id":id,
        "method":if confirm { "confirm" } else { "select" },
        "title":if confirm { "Execute the plan?" } else { "Plan mode - what next?" },
        "options":["Execute the plan (track progress)","Stay in plan mode","Refine the plan"]})).unwrap();
    let handle = ui.rpc.borrow().clone();
    let response_id = request.id.clone();
    ui.plan_bar.push(id.into(),session.into(),request,move |response|
        handle.send(crate::extension_ui::response_json(&response_id,&response)));
}

fn plan_state(plan: &super::plan_bar::PlanBar, root: &gtk::Widget) -> Value {
    let widgets = descendants(plan.root.upcast_ref());
    json!({"bar":bounds(plan.root.upcast_ref(),root),"border":border_widths(plan.root.upcast_ref()),
        "tag_foreground":crate::tokens::active("text"),"tag_background":crate::tokens::active("selectedBg"),
        "menus":widgets.iter().filter(|w| w.is_mapped()).filter_map(|w| w.downcast_ref::<gtk::MenuButton>())
            .filter_map(|b| b.tooltip_text().map(|text| text.to_string())).collect::<Vec<_>>(),
        "tags":widgets.iter().filter(|w| w.is_mapped() && w.has_css_class("plan-tag"))
            .map(|w| json!({"bounds":bounds(w,root),"border":border_widths(w)})).collect::<Vec<_>>(),
        "buttons":widgets.iter().filter(|w| w.is_mapped() && w.has_css_class("plan-choice"))
            .filter_map(|w| w.downcast_ref::<gtk::Button>())
            .map(|b| json!({"label":b.label().as_deref(),"bounds":bounds(b.upcast_ref(),root),"border":border_widths(b.upcast_ref())}))
            .collect::<Vec<_>>(),
        "menu_borders":widgets.iter().filter(|w| w.is_mapped() && w.has_css_class("plan-approval-title"))
            .filter_map(|w| w.first_child()).map(|w| border_widths(&w)).collect::<Vec<_>>()})
}

fn button(root: &gtk::Widget, predicate: impl Fn(&gtk::Button) -> bool) -> gtk::Button {
    descendants(root).into_iter().filter_map(|w| w.downcast::<gtk::Button>().ok())
        .find(predicate).unwrap()
}

fn label_texts(root: &gtk::Widget) -> Vec<String> {
    descendants(root).iter().filter_map(|w| w.downcast_ref::<gtk::Label>()).map(|label| label.text().to_string()).collect()
}

fn allocate_window(window: &adw::ApplicationWindow) {
    // Occluded Wayland windows can defer frame-clock layout indefinitely.
    // Flush GTK's actual allocation, not guessed geometry, before measuring it.
    window.queue_allocate();
    window.allocate(window.width(), window.height(), -1, None);
}

#[allow(deprecated)]
fn border_widths(widget: &gtk::Widget) -> Value {
    let border = widget.style_context().border();
    json!([border.top(), border.right(), border.bottom(), border.left()])
}

fn rendered_rounding(window: &gtk::Window) -> Option<usize> {
    window.queue_allocate();
    window.allocate(window.width(), window.height(), -1, None);
    let child = window.downcast_ref::<adw::ApplicationWindow>()
        .and_then(|window| window.content()).or_else(|| window.child())?;
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(&child)).snapshot(&snapshot, child.width() as f64, child.height() as f64);
    snapshot.to_node().or_else(|| {
        let snapshot = gtk::Snapshot::new();
        child.parent()?.snapshot_child(&child, &snapshot);
        snapshot.to_node()
    }).map(|node| rounded_nodes(&node))
}

fn rounded_nodes(node: &gtk::gsk::RenderNode) -> usize {
    use gtk::gsk;
    if let Some(node) = node.downcast_ref::<gsk::ContainerNode>() {
        return (0..node.n_children()).map(|i| rounded_nodes(&node.child(i))).sum();
    }
    if let Some(node) = node.downcast_ref::<gsk::RoundedClipNode>() {
        return usize::from(!node.clip().is_rectilinear()) + rounded_nodes(&node.child());
    }
    if let Some(node) = node.downcast_ref::<gsk::BorderNode>() {
        return usize::from(!node.outline().is_rectilinear());
    }
    if let Some(node) = node.downcast_ref::<gsk::OutsetShadowNode>() {
        return usize::from(!node.outline().is_rectilinear());
    }
    if let Some(node) = node.downcast_ref::<gsk::InsetShadowNode>() {
        return usize::from(!node.outline().is_rectilinear());
    }
    macro_rules! child {
        ($($kind:ty),*) => { $(if let Some(node) = node.downcast_ref::<$kind>() { return rounded_nodes(&node.child()); })* };
    }
    child!(gsk::TransformNode, gsk::ClipNode, gsk::OpacityNode, gsk::ShadowNode,
        gsk::ColorMatrixNode, gsk::BlurNode, gsk::DebugNode, gsk::RepeatNode);
    if let Some(node) = node.downcast_ref::<gsk::CrossFadeNode>() {
        return rounded_nodes(&node.start_child()) + rounded_nodes(&node.end_child());
    }
    0
}

fn window(title: &str) -> gtk::Window {
    let windows = gtk::Window::toplevels();
    (0..windows.n_items()).filter_map(|i| windows.item(i).and_downcast::<gtk::Window>())
        .find(|w| w.title().as_deref() == Some(title) && w.is_visible()).unwrap()
}

fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut widgets = vec![root.clone()];
    let mut index = 0;
    while index < widgets.len() {
        let mut child = widgets[index].first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            widgets.push(widget);
        }
        index += 1;
    }
    widgets
}

fn bounds(widget: &gtk::Widget, root: &gtk::Widget) -> Value {
    widget.compute_bounds(root).map(|rect| json!([rect.x(),rect.y(),rect.width(),rect.height()])).unwrap_or(Value::Null)
}
