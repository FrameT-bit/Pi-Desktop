
use gtk::prelude::*;

const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "COMPOSITION",
        &[
            ("Enter", "send; Shift+Enter steers a running turn"),
            ("Shift+Enter", "new line"),
            ("Alt+Enter", "queue a follow-up"),
            ("Ctrl+Shift+Enter", "run as bash outside context"),
            ("↑ / ↓ in the empty field", "prompt history"),
            ("/", "command and skill palette"),
            ("@", "skills and workspace files"),
            ("/checkpoints · /rollback", "view and restore files before write/edit"),
            ("/plan · /todos", "read-only plan mode and plan progress"),
            ("/guard", "permission mode: ask, trusted or plan"),
            ("/memory", "see/save memory between sessions"),
            ("/sessions", "search the content of past sessions"),
            ("Ctrl+V", "paste an image as an attachment"),
            ("Esc", "stop and clear the queue (text returns to the field)"),
        ],
    ),
    (
        "NAVIGATION",
        &[
            ("Ctrl+K", "commands, sessions and actions"),
            ("Ctrl+F", "search in chat / filter the current Git view"),
            ("Ctrl+Shift+F", "search for sessions"),
            ("Shift+Tab", "change persona"),
            ("Ctrl+P", "next model"),
            ("Ctrl+T", "next reasoning level"),
            ("Ctrl+N", "new session"),
            ("Ctrl+,", "settings"),
            ("Ctrl+/", "this sheet"),
            ("Ctrl+Shift+G", "Git workbench: staging, diff and history"),
        ],
    ),
    (
        "GIT WORKBENCH",
        &[
            ("Ctrl / Shift + click", "select multiple files"),
            ("Space / Enter", "stage / unstage the selected files"),
            ("Ctrl+Enter", "commit the staged changes"),
            ("Right-click / Menu / Shift+F10", "open file, recoverable discard, destroy"),
        ],
    ),
    (
        "SESSION AND MESSAGE",
        &[
            ("Right-click", "branch / copy"),
            ("Ctrl+C in selection", "copy text"),
        ],
    ),
];

pub fn show(parent: &impl IsA<gtk::Window>) {
    let window = gtk::Window::new();
    window.set_transient_for(Some(parent));
    window.set_modal(true);
    window.set_destroy_with_parent(true);
    window.set_decorated(false);
    window.set_resizable(true);
    if let Some(app) = parent.as_ref().application() {
        window.set_application(Some(&app));
    }
    window.add_css_class("pi-dialog");
    window.set_title(Some("Shortcuts"));
    crate::ui::fit::fit(&window, 620, 620);

    let title = gtk::Label::new(Some("Shortcuts"));
    title.add_css_class("dialog-title");
    title.set_xalign(0.0);
    title.set_hexpand(true);

    let escape = gtk::Label::new(Some("esc"));
    escape.add_css_class("dialog-note");

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.add_css_class("pi-dialog-header");
    header.append(&title);
    header.append(&escape);
    let close = gtk::Button::with_label("Close");
    close.add_css_class("dialog-cancel");
    close.add_css_class("shortcuts-close");
    let window_c = window.clone();
    close.connect_clicked(move |_| window_c.close());
    header.append(&close);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.add_css_class("pi-dialog-body");
    body.set_vexpand(true);
    let mut shortcut_rows = Vec::new();

    for (group, rows) in GROUPS {
        let label = gtk::Label::new(Some(group));
        label.add_css_class("dialog-note");
        label.set_xalign(0.0);
        body.append(&label);

        for (keys, description) in rows.iter() {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.add_css_class("shortcut-row");
            let key = gtk::Label::new(Some(keys));
            key.add_css_class("palette-name");
            key.set_xalign(0.0);
            key.set_width_chars(20);
            key.set_max_width_chars(20);
            key.set_wrap(true);
            key.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            key.set_valign(gtk::Align::Start);
            let desc = gtk::Label::new(Some(description));
            desc.add_css_class("palette-desc");
            desc.set_xalign(0.0);
            desc.set_hexpand(true);
            desc.set_wrap(true);
            line.append(&key);
            line.append(&desc);
            body.append(&line);
            shortcut_rows.push((line, key));
        }
    }

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("pi-dialog");
    root.append(&header);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&body)
        .build();
    root.append(&scroll);
    window.set_child(Some(&root));
    let previous_width = std::cell::Cell::new(0);
    window.add_tick_callback(move |window, _| {
        if previous_width.replace(window.width()) != window.width() {
            let narrow = window.width() < 560;
            for (line, key) in &shortcut_rows {
                line.set_orientation(if narrow { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
                line.set_spacing(if narrow { 4 } else { 12 });
                key.set_width_chars(if narrow { -1 } else { 20 });
                key.set_max_width_chars(if narrow { -1 } else { 20 });
            }
        }
        glib::ControlFlow::Continue
    });

    let key = gtk::EventControllerKey::new();
    key.set_propagation_phase(gtk::PropagationPhase::Capture);
    let window_c = window.clone();
    key.connect_key_pressed(move |_, key, _, _| match key {
        gtk::gdk::Key::Escape | gtk::gdk::Key::q | gtk::gdk::Key::Q => {
            window_c.close();
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    });
    window.add_controller(key);

    window.present();
}
