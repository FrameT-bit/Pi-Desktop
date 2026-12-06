use gtk::prelude::*;

use super::{pages, Control, Form};
use crate::config::{Config, MIN_COMPACTION_TRIGGER, MAX_COMPACTION_TRIGGER};
use crate::state::ModelItem;

// Sliders and pickers keep the native hit area; switches use the shared
// settings row and its standard compact size.
const CONTROL_HEIGHT: i32 = 44;
const FIELD_GAP: i32 = 8;

pub fn page(config: &Config, form: &mut Form, models: &[ModelItem]) -> gtk::Box {
    let page = pages::blank();
    page.add_css_class("settings-page-content");
    page.add_css_class("compaction-page");

    let enable = pages::toggle(config.compaction_custom);
    enable.update_property(&[gtk::accessible::Property::Label("Custom compaction")]);
    pages::push_switch(form, "compaction_custom", enable.clone());
    let defaults = pages::block(&page, "CONTEXT");
    defaults.append(&pages::row("Custom compaction", "", &enable));

    let controls = gtk::Box::new(gtk::Orientation::Vertical, FIELD_GAP);
    controls.set_sensitive(config.compaction_custom);
    let trigger = pages::block(&controls, "AUTOMATIC TRIGGER");
    let description = gtk::Label::new(Some(
        "Summarize above this percentage of the session model's context window. Pi keeps control of overflow recovery."));
    description.add_css_class("settings-row-desc");
    description.set_xalign(0.0);
    description.set_wrap(true);
    trigger.append(&description);
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal,
        MIN_COMPACTION_TRIGGER as f64, MAX_COMPACTION_TRIGGER as f64, 1.0);
    scale.add_css_class("compaction-trigger");
    scale.set_height_request(CONTROL_HEIGHT);
    scale.set_hexpand(true);
    scale.set_draw_value(true);
    scale.set_digits(0);
    scale.set_format_value_func(|_, value| format!("{value:.0}%"));
    scale.set_value(config.compaction_trigger as f64);
    scale.update_property(&[gtk::accessible::Property::Label("Compaction trigger percentage")]);
    form.controls.insert("compaction_trigger", Control::Scale(scale.clone()));
    trigger.append(&scale);

    let summary = pages::block(&controls, "SUMMARY");
    summary.set_spacing(FIELD_GAP);
    let mut values = vec![String::new()];
    let mut labels = vec!["Same as session model".to_string()];
    for model in models {
        let token = format!("{}/{}", model.provider, model.id);
        if !values.contains(&token) {
            labels.push(format!("{} · {token}", model.name));
            values.push(token);
        }
    }
    if !config.compaction_model.is_empty() && !values.contains(&config.compaction_model) {
        values.push(config.compaction_model.clone());
        labels.push(format!("Saved · {}", config.compaction_model));
    }
    let selected = values.iter().position(|value| value == &config.compaction_model).unwrap_or(0);
    let picker = pages::dropdown_owned(&labels, selected);
    picker.add_css_class("compaction-model");
    picker.set_width_request(0);
    picker.set_hexpand(true);
    picker.set_height_request(CONTROL_HEIGHT);
    picker.update_property(&[gtk::accessible::Property::Label("Compaction model")]);
    // Long provider/model IDs must not impose their natural width on the page.
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let label = gtk::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(24);
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().unwrap();
        let label = item.child().and_downcast::<gtk::Label>().unwrap();
        if let Some(value) = item.item().and_downcast::<gtk::StringObject>() {
            label.set_text(&value.string());
        }
    });
    picker.set_factory(Some(&factory));
    let value = pages::text_entry(&config.compaction_model, 0);
    pages::push_text(form, "compaction_model", value.clone());
    picker.connect_selected_notify(move |picker| {
        if let Some(selected) = values.get(picker.selected() as usize) { value.set_text(selected); }
    });
    // Stack fields vertically so this page works independently at narrow widths.
    field(&summary, "Compaction model", &picker);
    let thinking = pages::dropdown(
        &["off", "minimal", "low", "medium", "high", "xhigh", "max"],
        &["Off · Recommended", "Minimum · Recommended", "Low", "Medium", "High", "Extra high", "Maximum"],
        config.compaction_thinking.index().saturating_sub(1));
    thinking.add_css_class("compaction-thinking");
    thinking.set_height_request(CONTROL_HEIGHT);
    thinking.update_property(&[gtk::accessible::Property::Label("Compaction thinking level")]);
    pages::push_choice(form, "compaction_thinking", thinking.clone());
    field(&summary, "Thinking level", &thinking);
    page.append(&controls);
    let controls_c = controls.clone();
    enable.connect_active_notify(move |enable| controls_c.set_sensitive(enable.is_active()));

    let note = gtk::Label::new(Some(
        "Applies to automatic compaction and /compact, not document editors. The chat model and its thinking stay unchanged. Save applies on reconnect; running turns are not interrupted."));
    note.add_css_class("settings-row-desc");
    note.set_wrap(true);
    note.set_xalign(0.0);
    page.append(&note);
    page
}

fn field(parent: &gtk::Box, title: &str, control: &impl IsA<gtk::Widget>) {
    let field = gtk::Box::new(gtk::Orientation::Vertical, FIELD_GAP);
    let label = gtk::Label::new(Some(title));
    label.add_css_class("settings-row-label");
    label.set_xalign(0.0);
    field.append(&label);
    field.append(control);
    parent.append(&field);
}
