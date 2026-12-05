use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::icons::{self, Tone};
use crate::skills::{self, Context, Skill, Snapshot};

use super::{dialog, fit, menu};

type Completion = Box<dyn FnOnce(Result<Value, String>)>;
type Callback = RefCell<Option<Box<dyn Fn()>>>;

pub struct SkillsUi {
    pub root: gtk::Box,
    pub search: gtk::Entry,
    pub filter: gtk::DropDown,
    pub list: gtk::Box,
    pub status: gtk::Label,
    pub add: gtk::Button,
    pub apply: gtk::Button,
    context: RefCell<Option<Context>>,
    snapshot: RefCell<Snapshot>,
    busy: Cell<bool>,
    generation: Cell<u64>,
    collapsed: RefCell<HashSet<String>>,
    on_changed: Callback,
    on_apply: Callback,
}

impl SkillsUi {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        root.add_css_class("skills-page");
        root.set_hexpand(true);
        root.set_vexpand(true);
        let title = label("Skills", "panel-title");
        title.set_hexpand(true);
        let add = action("Add skill");
        add.add_css_class("plugin-install");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        heading.append(&title);
        heading.append(&add);
        root.append(&heading);
        root.append(&label("Instructions available to Pi · user, project and package sources", "plugins-subtitle"));

        let search = gtk::Entry::new();
        search.add_css_class("plugin-entry");
        search.add_css_class("skills-search");
        search.set_placeholder_text(Some("Search name, description, group or path"));
        search.set_hexpand(true);
        let refresh = action("Refresh");
        refresh.set_tooltip_text(Some("Refresh skills from Pi settings"));
        let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        search_row.append(&search);
        search_row.append(&refresh);
        root.append(&search_row);

        let filter = gtk::DropDown::from_strings(&["All skills", "Enabled", "Disabled", "Trash"]);
        filter.add_css_class("skills-action");
        filter.add_css_class("skills-filter");
        filter.set_halign(gtk::Align::Start);
        root.append(&filter);
        let status = label("Open Skills to load the library.", "plugin-status");
        root.append(&status);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 16);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true).child(&list).build();
        root.append(&scroll);
        let apply = action("Apply to idle session");
        apply.set_halign(gtk::Align::Start);
        apply.set_tooltip_text(Some("Reload the current idle Pi session without changing its conversation. Running tasks are never stopped."));
        root.append(&apply);
        root.append(&label("Saved changes apply to new sessions. Existing tasks are not interrupted.", "plugins-subtitle"));
        let ui = Rc::new(Self { root, search, filter, list, status, add, apply,
            context: RefCell::new(None), snapshot: RefCell::new(Snapshot::default()),
            busy: Cell::new(false), generation: Cell::new(0),
            collapsed: RefCell::new(HashSet::new()),
            on_changed: RefCell::new(None), on_apply: RefCell::new(None) });
        let weak = Rc::downgrade(&ui);
        ui.search.connect_changed(move |_| { if let Some(ui) = weak.upgrade() { ui.render(); } });
        let weak = Rc::downgrade(&ui);
        ui.filter.connect_selected_notify(move |_| { if let Some(ui) = weak.upgrade() { ui.render(); } });
        let weak = Rc::downgrade(&ui);
        refresh.connect_clicked(move |_| { if let Some(ui) = weak.upgrade() { ui.refresh(); } });
        let weak = Rc::downgrade(&ui);
        ui.add.connect_clicked(move |_| { if let Some(ui) = weak.upgrade() { ui.add_dialog(); } });
        let weak = Rc::downgrade(&ui);
        ui.apply.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                if let Some(callback) = ui.on_apply.borrow().as_ref() { callback(); }
            }
        });
        ui
    }

    pub fn set_context(self: &Rc<Self>, context: Context) {
        self.generation.set(self.generation.get().wrapping_add(1));
        *self.context.borrow_mut() = Some(context);
        *self.snapshot.borrow_mut() = Snapshot::default();
        self.busy.set(false);
        self.refresh();
    }

    pub fn on_changed(&self, callback: impl Fn() + 'static) { *self.on_changed.borrow_mut() = Some(Box::new(callback)); }
    pub fn on_apply(&self, callback: impl Fn() + 'static) { *self.on_apply.borrow_mut() = Some(Box::new(callback)); }
    pub fn count(&self) -> usize { self.snapshot.borrow().items.iter().filter(|item| !item.removed).count() }
    pub fn is_busy(&self) -> bool { self.busy.get() }
    pub fn items(&self) -> Vec<Skill> { self.snapshot.borrow().items.clone() }
    pub fn refresh(self: &Rc<Self>) { self.request(json!({"action":"list"}), None); }

    pub fn message(&self, text: &str, error: bool) {
        self.status.set_text(text);
        if error { self.status.add_css_class("error"); } else { self.status.remove_css_class("error"); }
    }

    pub fn request(self: &Rc<Self>, request: Value, completion: Option<Completion>) {
        if self.busy.get() {
            if let Some(done) = completion { done(Err("Wait for the current skill operation to finish.".into())); }
            return;
        }
        let Some(context) = self.context.borrow().clone() else {
            self.message("Open Skills to choose a Pi workspace.", true);
            return;
        };
        self.busy.set(true);
        self.root.set_sensitive(false);
        self.message("Reading Pi skills…", false);
        let epoch = self.generation.get();
        let read = request["action"] == "read";
        let changed = request["action"] != "list" && !read;
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || { let _ = tx.send_blocking(skills::execute(&context, request)); });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(mut result) = rx.recv().await else { return; };
            let Some(ui) = weak.upgrade() else { return; };
            if ui.generation.get() != epoch { return; }
            ui.busy.set(false);
            ui.root.set_sensitive(true);
            if !read {
                if let Ok(value) = &result {
                    match serde_json::from_value::<Snapshot>(value.clone()) {
                        Ok(snapshot) => { *ui.snapshot.borrow_mut() = snapshot; }
                        Err(error) => result = Err(format!("Invalid Pi skill response: {error}")),
                    }
                }
                ui.render();
            }
            match &result {
                Ok(_) => {
                    let snapshot = ui.snapshot.borrow();
                    let enabled = snapshot.items.iter().filter(|item| item.enabled && !item.removed).count();
                    ui.message(&format!("{} skills · {enabled} enabled in settings{}{}",
                        ui.count(), if changed { " · saved" } else { "" },
                        if snapshot.notice.is_empty() { String::new() } else { format!("\n{}", snapshot.notice) }), false);
                }
                Err(error) => ui.message(error, true),
            }
            if !read && result.is_ok() {
                if let Some(callback) = ui.on_changed.borrow().as_ref() { callback(); }
            }
            if let Some(done) = completion { done(result); }
        });
    }

    fn parent(&self) -> gtk::Window { self.root.root().unwrap().downcast::<gtk::Window>().unwrap() }

    fn render(self: &Rc<Self>) {
        while let Some(child) = self.list.first_child() { self.list.remove(&child); }
        let query = self.search.text().trim().to_lowercase();
        let filter = self.filter.selected();
        let mut groups: BTreeMap<String, Vec<Skill>> = BTreeMap::new();
        for item in &self.snapshot.borrow().items {
            if (filter == 3) != item.removed { continue; }
            if filter == 1 && !item.enabled || filter == 2 && item.enabled { continue; }
            if !format!("{} {} {} {}", item.name, item.description, item.key, item.group_label())
                .to_lowercase().contains(&query) { continue; }
            groups.entry(item.group_label().into()).or_default().push(item.clone());
        }
        if groups.is_empty() {
            self.list.append(&label(if filter == 3 { "Trash is empty." } else { "No matching skills." }, "plugin-empty"));
        }
        for (name, mut items) in groups {
            items.sort_by(|a,b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            let group = gtk::Expander::new(Some(&format!("{name} · {}", items.len())));
            group.add_css_class("skills-group");
            group.set_expanded(!self.collapsed.borrow().contains(&name));
            let weak = Rc::downgrade(self);
            let group_name = name.clone();
            group.connect_expanded_notify(move |group| {
                if let Some(ui) = weak.upgrade() {
                    if group.is_expanded() { ui.collapsed.borrow_mut().remove(&group_name); }
                    else { ui.collapsed.borrow_mut().insert(group_name.clone()); }
                }
            });
            let rows = gtk::Box::new(gtk::Orientation::Vertical, 8);
            for item in items { rows.append(&self.row(item)); }
            group.set_child(Some(&rows));
            self.list.append(&group);
        }
    }

    fn row(self: &Rc<Self>, item: Skill) -> gtk::Box {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.add_css_class("skills-row");
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let check = gtk::CheckButton::new();
        check.add_css_class("skills-check");
        check.set_active(item.enabled && !item.removed);
        check.set_sensitive(!item.cli && !item.removed);
        check.set_tooltip_text(Some(&format!("{} {}{}", if item.enabled { "Disable" } else { "Enable" }, item.name,
            if item.cli { " · forced by --skill in advanced settings" } else { "" })));
        let weak = Rc::downgrade(self);
        let key = item.key.clone();
        check.connect_toggled(move |check| {
            if let Some(ui) = weak.upgrade() { ui.request(json!({"action":"toggle","key":key,"enabled":check.is_active()}), None); }
        });
        let name = action(&item.name);
        name.add_css_class("skills-name");
        name.set_hexpand(true);
        if let Some(child) = name.child().and_downcast::<gtk::Label>() {
            child.set_xalign(0.0);
            child.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        let weak = Rc::downgrade(self);
        let selected = item.clone();
        name.connect_clicked(move |_| { if let Some(ui) = weak.upgrade() { ui.read(selected.clone()); } });
        let more = action("");
        more.set_child(Some(&icons::icon("sliders", Tone::Muted)));
        more.set_tooltip_text(Some(&format!("Actions for {}", item.name)));
        let weak = Rc::downgrade(self);
        let selected = item.clone();
        more.connect_clicked(move |button| {
            let Some(ui) = weak.upgrade() else { return; };
            let mut actions = Vec::new();
            if selected.removed {
                let weak = Rc::downgrade(&ui);
                let key = selected.key.clone();
                actions.push(menu::Item::new("Restore skill", move || {
                    if let Some(ui) = weak.upgrade() { ui.request(json!({"action":"restore","key":key}), None); }
                }));
            } else {
                let weak = Rc::downgrade(&ui);
                let item = selected.clone();
                actions.push(menu::Item::new("Move to group…", move || {
                    if let Some(ui) = weak.upgrade() { ui.group_dialog(item.clone()); }
                }));
                if !selected.cli {
                    let weak = Rc::downgrade(&ui);
                    let item = selected.clone();
                    actions.push(menu::Item::new("Move to trash…", move || {
                        if let Some(ui) = weak.upgrade() { ui.remove(item.clone()); }
                    }));
                }
            }
            menu::show_items(button, actions);
        });
        top.append(&check);
        top.append(&name);
        top.append(&more);
        root.append(&top);
        root.append(&label(&item.description, "plugins-subtitle"));
        let path = label(&format!("{} · {} · {}", item.scope, item.source, item.key), "plugin-config-path");
        path.set_wrap(false);
        path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        path.set_tooltip_text(Some(&item.key));
        root.append(&path);
        if !item.diagnostics.is_empty() || item.shadowed || item.removed {
            let note = if item.removed { item.removal.clone() }
                else if item.shadowed { "Name collision: Pi currently prefers another skill with this name.".into() }
                else { item.diagnostics.join("\n") };
            root.append(&label(&note, "plugins-subtitle"));
        }
        root
    }

    fn read(self: &Rc<Self>, item: Skill) {
        let weak = Rc::downgrade(self);
        let key = item.key.clone();
        self.request(json!({"action":"read","key":key}), Some(Box::new(move |result| {
            if let (Some(ui), Ok(data)) = (weak.upgrade(), result) { ui.reader(item, data); }
        })));
    }

    fn reader(self: &Rc<Self>, item: Skill, data: Value) {
        let (window, content, actions) = shell(&self.parent(), &item.name);
        content.append(&label(&item.key, "plugin-config-path"));
        let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let read = action("Read");
        let source = action(if item.editable && !item.removed { "Edit source" } else { "Source" });
        tabs.append(&read); tabs.append(&source); content.append(&tabs);
        let stack = gtk::Stack::new();
        stack.set_vexpand(true);
        let rendered = gtk::Box::new(gtk::Orientation::Vertical, 8);
        for widget in crate::markdown::render(data["text"].as_str().unwrap_or("")) { rendered.append(&widget); }
        let read_scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true).child(&rendered).build();
        let editor = gtk::TextView::new();
        editor.add_css_class("plugin-config-text");
        editor.set_wrap_mode(gtk::WrapMode::WordChar);
        editor.set_editable(item.editable && !item.removed);
        editor.buffer().set_text(data["text"].as_str().unwrap_or(""));
        let source_scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true).child(&editor).build();
        source_scroll.add_css_class("skills-editor-scroll");
        stack.add_named(&read_scroll, Some("read"));
        stack.add_named(&source_scroll, Some("source"));
        content.append(&stack);
        let stack_c = stack.clone(); read.connect_clicked(move |_| stack_c.set_visible_child_name("read"));
        let stack_c = stack.clone(); source.connect_clicked(move |_| stack_c.set_visible_child_name("source"));
        if item.editable && !item.removed {
            let save = action("Save changes");
            save.add_css_class("plugin-install");
            actions.append(&save);
            let weak = Rc::downgrade(self);
            let window_c = window.clone();
            let key = item.key.clone();
            let expected = data["hash"].clone();
            let status = label("", "plugin-status");
            content.append(&status);
            save.connect_clicked(move |button| {
                let Some(ui) = weak.upgrade() else { return; };
                let buffer = editor.buffer();
                let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string();
                button.set_sensitive(false);
                let button = button.clone(); let window = window_c.clone(); let status = status.clone();
                ui.request(json!({"action":"save","key":key,"hash":expected,"text":text}),
                    Some(Box::new(move |result| {
                        button.set_sensitive(true);
                        match result { Ok(_) => window.close(), Err(error) => status.set_text(&error) }
                    })));
            });
        }
        window.present();
    }

    fn group_dialog(self: &Rc<Self>, item: Skill) {
        let (window, content, actions) = shell(&self.parent(), "Move skill to group");
        content.append(&label("Group name (blank restores grouping by source)", "plugins-subtitle"));
        let entry = gtk::Entry::new();
        entry.add_css_class("plugin-entry");
        entry.add_css_class("skills-search");
        entry.set_text(&item.group);
        content.append(&entry);
        let save = action("Save group");
        save.add_css_class("plugin-install");
        actions.append(&save);
        let status = label("", "plugin-status");
        content.append(&status);
        let weak = Rc::downgrade(self);
        let window_c = window.clone();
        save.connect_clicked(move |button| {
            if let Some(ui) = weak.upgrade() {
                let window = window_c.clone();
                let status = status.clone(); let button_c = button.clone();
                button.set_sensitive(false);
                ui.request(json!({"action":"group","key":item.key,"group":entry.text().to_string()}),
                    Some(Box::new(move |result| {
                        button_c.set_sensitive(true);
                        match result { Ok(_) => window.close(), Err(error) => status.set_text(&error) }
                    })));
            }
        });
        window.present();
    }

    fn remove(self: &Rc<Self>, item: Skill) {
        let weak = Rc::downgrade(self);
        dialog::confirm(&self.parent(), "Move skill to trash?",
            &format!("{}\n\nOwned local skill folders are moved to a recoverable trash. Package and external files are kept; only their loading reference is removed.", item.name),
            "Move to trash", move || {
                if let Some(ui) = weak.upgrade() { ui.request(json!({"action":"remove","key":item.key}), None); }
            });
    }

    fn add_dialog(self: &Rc<Self>) {
        let (window, content, actions) = shell(&self.parent(), "Add skill");
        content.append(&label("Create a user skill, or import a folder with its scripts and references.", "plugins-subtitle"));
        let name = gtk::Entry::new();
        name.add_css_class("plugin-entry"); name.add_css_class("skills-search");
        name.set_placeholder_text(Some("skill-name"));
        content.append(&label("Name", "plugins-subtitle")); content.append(&name);
        let description = gtk::Entry::new();
        description.add_css_class("plugin-entry"); description.add_css_class("skills-search");
        description.set_placeholder_text(Some("What this skill does and when to use it"));
        content.append(&label("Description", "plugins-subtitle")); content.append(&description);
        let text = gtk::TextView::new();
        text.add_css_class("plugin-config-text");
        text.set_wrap_mode(gtk::WrapMode::WordChar);
        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true).child(&text).build();
        scroll.add_css_class("skills-editor-scroll");
        content.append(&label("Instructions", "plugins-subtitle")); content.append(&scroll);
        let import = action("Import SKILL.md…");
        content.append(&import);
        let status = label("", "plugin-status"); content.append(&status);
        let create = action("Create skill");
        create.add_css_class("plugin-install");
        actions.append(&create);
        let weak = Rc::downgrade(self);
        let window_c = window.clone();
        let create_status = status.clone();
        create.connect_clicked(move |button| {
            let Some(ui) = weak.upgrade() else { return; };
            let buffer = text.buffer();
            let body = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string();
            button.set_sensitive(false);
            let button = button.clone(); let status = create_status.clone(); let window = window_c.clone();
            ui.request(json!({"action":"create","name":name.text().to_string(),
                "description":description.text().to_string(),"text":body}), Some(Box::new(move |result| {
                    button.set_sensitive(true);
                    match result { Ok(_) => window.close(), Err(error) => status.set_text(&error) }
                })));
        });
        let weak = Rc::downgrade(self);
        let window_c = window.clone();
        import.connect_clicked(move |_| {
            let Some(ui) = weak.upgrade() else { return; };
            let remote = ui.context.borrow().as_ref().is_some_and(|context| matches!(context.transport, crate::state::Transport::Remote { .. }));
            if remote {
                ui.remote_import(window_c.clone());
                return;
            }
            let parent = window_c.clone();
            let weak = Rc::downgrade(&ui);
            let status = status.clone();
            glib::spawn_future_local(async move {
                let chooser = gtk::FileDialog::builder().title("Choose SKILL.md").build();
                if let Ok(file) = chooser.open_future(Some(&parent)).await {
                    if let (Some(ui), Some(path)) = (weak.upgrade(), file.path()) {
                        let window = parent.clone();
                        ui.request(json!({"action":"import","path":path}), Some(Box::new(move |result| {
                            match result { Ok(_) => window.close(), Err(error) => status.set_text(&error) }
                        })));
                    }
                }
            });
        });
        window.present();
    }

    fn remote_import(self: &Rc<Self>, parent: gtk::Window) {
        let (window, content, actions) = shell(&parent, "Import remote skill");
        content.append(&label("Path on the remote host, not on this computer", "plugins-subtitle"));
        let entry = gtk::Entry::new();
        entry.add_css_class("plugin-entry"); entry.add_css_class("skills-search");
        entry.set_placeholder_text(Some("~/skills/example/SKILL.md"));
        content.append(&entry);
        let import = action("Import");
        import.add_css_class("plugin-install"); actions.append(&import);
        let status = label("", "plugin-status"); content.append(&status);
        let weak = Rc::downgrade(self); let window_c = window.clone();
        import.connect_clicked(move |button| {
            if let Some(ui) = weak.upgrade() {
                let window = window_c.clone();
                let status = status.clone(); let parent = parent.clone(); let button_c = button.clone();
                button.set_sensitive(false);
                ui.request(json!({"action":"import","path":entry.text().to_string()}),
                    Some(Box::new(move |result| {
                        button_c.set_sensitive(true);
                        match result { Ok(_) => { window.close(); parent.close(); }, Err(error) => status.set_text(&error) }
                    })));
            }
        });
        window.present();
    }
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class(class);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label
}

fn action(text: &str) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.add_css_class("plugin-config");
    button.add_css_class("skills-action");
    button
}

fn shell(parent: &gtk::Window, title: &str) -> (gtk::Window, gtk::Box, gtk::Box) {
    let window = gtk::Window::builder().title(title).transient_for(parent)
        .modal(true).destroy_with_parent(true).decorated(false).resizable(true).build();
    if let Some(app) = parent.application() { window.set_application(Some(&app)); }
    window.add_css_class("plugin-config-window");
    fit::fit(&window, 720, 640);
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.add_css_class("skills-dialog");
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = label(title, "panel-title"); title.set_hexpand(true);
    let close = action("Close");
    let weak = window.downgrade();
    close.connect_clicked(move |_| { if let Some(window) = weak.upgrade() { window.close(); } });
    heading.append(&title); heading.append(&close); root.append(&heading);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_vexpand(true);
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true).child(&content).build();
    root.append(&scroll);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    root.append(&actions);
    window.set_child(Some(&root));
    (window, content, actions)
}
