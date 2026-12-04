
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use serde_json::{json, Value};

use crate::clarify::{self, Clarify};
use crate::diff;
use crate::icons::{self, Tone};
use crate::images::{self, ImageBlock};
use crate::markdown;
use crate::state::format_tokens;
use crate::theme::{Palette, Theme};

use super::{gallery, thumb};

const CHAT_MARGIN: i32 = 24;
/// Opening a long conversation used to build a widget for every message before
/// the first frame. Render a bounded tail instead and page backwards on demand.
const INITIAL_MESSAGES: usize = 20;
const MESSAGE_PAGE: usize = 20;

pub struct FileBlock {
    pub name: String,
    pub path: String,
    pub bytes: usize,
}

pub struct ChatView {
    pub root: gtk::Overlay,
    pub scroll: gtk::ScrolledWindow,
    pub list: gtk::Box,
    empty: gtk::Box,
    empty_quick: gtk::Box,
    empty_hint: gtk::Label,
    inner: RefCell<Inner>,
    stream_scheduled: Cell<bool>,
    smooth_streaming: Cell<bool>,
    assistant_had_thinking: Cell<bool>,
    messages: RefCell<Vec<Value>>,
    history_start: Cell<usize>,
    more: gtk::Button,
    sink: RefCell<Option<gtk::Box>>,
    show_timestamps: Cell<bool>,
    auto_scroll: Rc<Cell<bool>>,
    follow: Rc<Cell<bool>>,
    follow_scheduled: Rc<Cell<bool>>,
    programmatic: Rc<Cell<bool>>,
    window_hooked: Cell<bool>,
    thinking_rows: RefCell<Vec<ThinkingRow>>,
    width: Cell<i32>,
    on_user_menu: RefCell<Option<Rc<dyn Fn(gtk::Box, String)>>>,
    diff_cards: RefCell<Vec<std::rc::Weak<DiffState>>>,
    find: RefCell<Find>,
    last_think_follow: Cell<Option<std::time::Instant>>,
    on_empty_action: RefCell<Option<Box<dyn Fn(&str)>>>,
    chat_mode: Cell<bool>,
    expand_cards: Rc<Cell<bool>>,
    show_ai_images: Cell<bool>,
    show_clarify: Cell<bool>,
    on_clarify: RefCell<Option<Rc<dyn Fn(String)>>>,
    on_clarify_used: RefCell<Option<Rc<dyn Fn(&Clarify)>>>,
    tool_rows: RefCell<Vec<ToolRow>>,
    theme: Theme,
    empty_mark: gtk::Image,
    turn: RefCell<Option<TurnUi>>,
}

struct Find {
    bar: gtk::Box,
    entry: gtk::Entry,
    count: gtk::Label,
    prev: gtk::Button,
    next: gtk::Button,
    close: gtk::Button,
    hits: Vec<(gtk::Label, usize)>,
    index: usize,
}

fn glyph_button(glyph: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::with_label(glyph);
    button.add_css_class("find-button");
    button.set_tooltip_text(Some(tooltip));
    button.set_valign(gtk::Align::Center);
    button
}

fn collect_labels(widget: &impl IsA<gtk::Widget>, callback: &mut impl FnMut(&gtk::Label)) {
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Ok(label) = current.clone().downcast::<gtk::Label>() {
            callback(&label);
        }
        collect_labels(&current, callback);
        child = current.next_sibling();
    }
}

#[derive(Default)]
struct Inner {
    streams: HashMap<i64, Stream>,
    thinking: Option<ThinkingRow>,
    tools: HashMap<String, ToolRow>,
}

struct Stream {
    wrapper: gtk::Box,
    label: gtk::Label,
    body: gtk::Box,
    tail: gtk::Box,
    text: String,
    rendered: usize,
    committed: usize,
    updated: std::time::Instant,
    pacer: crate::streaming::Pacer,
    finished: bool,
}

struct TurnUi {
    root: gtk::Box,
    phase: gtk::Label,
    detail: gtk::Label,
    track: gtk::DrawingArea,
    running: Rc<Cell<bool>>,
    offset: Rc<Cell<i32>>,
    source: RefCell<Option<glib::SourceId>>,
}

impl TurnUi {
    fn new(bubble: gtk::Box, theme: &Theme) -> Self {
        bubble.set_halign(gtk::Align::Fill);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::Start);

        let track = gtk::DrawingArea::new();
        track.add_css_class("turn-track");
        track.set_height_request(1);
        track.set_hexpand(true);
        track.set_halign(gtk::Align::Fill);
        let offset = Rc::new(Cell::new(-72));
        let draw_offset = offset.clone();
        let draw_theme = theme.clone();
        track.set_draw_func(move |_, cr, width, height| {
            let (br, bg, bb) = draw_theme.border_rgb();
            cr.set_source_rgba(br, bg, bb, 0.25);
            cr.rectangle(0.0, 0.0, width as f64, height as f64);
            let _ = cr.fill();
            let (ar, ag, ab) = draw_theme.accent_rgb();
            cr.set_source_rgb(ar, ag, ab);
            cr.rectangle(draw_offset.get() as f64, 0.0, 72.0, height as f64);
            let _ = cr.fill();
        });

        let receipt = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        receipt.add_css_class("turn-receipt");
        receipt.set_halign(gtk::Align::End);
        receipt.set_margin_top(4);
        let phase = gtk::Label::new(Some("SENT"));
        phase.add_css_class("turn-phase");
        let sep = gtk::Label::new(Some("·"));
        sep.add_css_class("turn-sep");
        let detail = gtk::Label::new(Some("00:00 · 0 tok"));
        detail.add_css_class("turn-detail");
        receipt.append(&phase);
        receipt.append(&sep);
        receipt.append(&detail);

        root.append(&bubble);
        root.append(&track);
        root.append(&receipt);

        let turn = Self {
            root,
            phase,
            detail,
            track,
            running: Rc::new(Cell::new(false)),
            offset,
            source: RefCell::new(None),
        };
        turn.start();
        turn
    }

    fn start(&self) {
        if self.source.borrow().is_some() {
            return;
        }
        self.running.set(true);
        let running = self.running.clone();
        let track = self.track.clone();
        let offset = self.offset.clone();
        let id = glib::timeout_add_local(Duration::from_millis(40), move || {
            if !running.get() {
                return glib::ControlFlow::Break;
            }
            let width = track.width().max(1);
            let span = width + 72;
            let next = (offset.get() + 5) % span;
            offset.set(next);
            track.queue_draw();
            glib::ControlFlow::Continue
        });
        *self.source.borrow_mut() = Some(id);
    }

    fn stop(&self) {
        self.running.set(false);
        if let Some(id) = self.source.borrow_mut().take() {
            id.remove();
        }
        self.offset.set(-72);
        self.track.queue_draw();
    }

    fn set(&self, phase: &str, elapsed: &str, tokens: u64, running: bool) {
        self.phase.set_text(phase);
        self.phase.remove_css_class("done");
        self.phase.remove_css_class("error");
        if phase == "DONE" {
            self.phase.add_css_class("done");
        } else if phase == "ERROR" || phase == "STOPPED" {
            self.phase.add_css_class("error");
        }
        self.detail
            .set_text(&format!("{elapsed} · {} tok", format_tokens(tokens)));
        if running {
            self.start();
        } else {
            self.stop();
        }
    }
}

impl Drop for TurnUi {
    fn drop(&mut self) {
        self.stop();
    }
}

impl ChatView {
    pub fn new(theme: &Theme) -> Rc<Self> {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 12);
        list.add_css_class("chat-area");
        list.set_valign(gtk::Align::Start);
        list.set_margin_top(16);
        list.set_margin_bottom(16);
        list.set_margin_start(CHAT_MARGIN);
        list.set_margin_end(CHAT_MARGIN);

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .build();
        scroll.add_css_class("chat-scroll");
        scroll.set_child(Some(&list));

        let mark = gtk::Image::new();
        mark.add_css_class("chat-empty-mark");
        mark.set_pixel_size(64);
        let hint = gtk::Label::new(Some(
            "Enter sends · / commands · Ctrl+K all · Ctrl+F search · Ctrl+/ shortcuts",
        ));
        hint.add_css_class("chat-empty-hint");
        let empty = gtk::Box::new(gtk::Orientation::Vertical, 14);
        empty.add_css_class("chat-empty");
        empty.set_halign(gtk::Align::Center);
        empty.set_valign(gtk::Align::Center);

        let quick = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        quick.set_halign(gtk::Align::Center);
        let empty_buttons: Vec<(String, gtk::Button)> = [
            ("provider", "configure provider"),
            ("sessions", "search for session"),
            ("new", "new prompt"),
            ("hotkeys", "shortcuts"),
        ]
        .into_iter()
        .map(|(id, label)| {
            let button = gtk::Button::with_label(label);
            button.add_css_class("empty-chip");
            quick.append(&button);
            (id.to_string(), button)
        })
        .collect();
        empty.append(&mark);
        empty.append(&quick);
        empty.append(&hint);

        let root = gtk::Overlay::new();
        root.set_child(Some(&scroll));

        let more = gtk::Button::with_label("load earlier messages");
        more.add_css_class("chat-more");
        more.set_halign(gtk::Align::Center);
        more.set_visible(false);

        let find_entry = gtk::Entry::new();
        find_entry.add_css_class("find-entry");
        find_entry.set_placeholder_text(Some("search chat..."));
        find_entry.set_hexpand(true);

        let find_count = gtk::Label::new(None);
        find_count.add_css_class("find-count");

        let find_prev = glyph_button("↑", "Previous (Shift+Enter)");
        let find_next = glyph_button("↓", "Next (Enter)");
        let find_close = glyph_button("✕", "Close (Sc)");

        let find_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        find_bar.add_css_class("find-bar");
        find_bar.set_halign(gtk::Align::End);
        find_bar.set_valign(gtk::Align::Start);
        find_bar.set_margin_top(8);
        find_bar.set_margin_end(18);
        find_bar.append(&find_entry);
        find_bar.append(&find_count);
        find_bar.append(&find_prev);
        find_bar.append(&find_next);
        find_bar.append(&find_close);
        find_bar.set_visible(false);
        root.add_overlay(&find_bar);

        root.add_overlay(&empty);
        root.set_hexpand(true);
        root.set_vexpand(true);

        let view = Rc::new(Self {
            root,
            scroll,
            list,
            empty,
            empty_quick: quick.clone(),
            empty_hint: hint.clone(),
            inner: RefCell::new(Inner::default()),
            stream_scheduled: Cell::new(false),
            smooth_streaming: Cell::new(false),
            assistant_had_thinking: Cell::new(false),
            messages: RefCell::new(Vec::new()),
            history_start: Cell::new(0),
            more,
            sink: RefCell::new(None),
            show_timestamps: Cell::new(true),
            auto_scroll: Rc::new(Cell::new(true)),
            follow: Rc::new(Cell::new(true)),
            follow_scheduled: Rc::new(Cell::new(false)),
            programmatic: Rc::new(Cell::new(false)),
            window_hooked: Cell::new(false),
            thinking_rows: RefCell::new(Vec::new()),
            width: Cell::new(78),
            on_user_menu: RefCell::new(None),
            diff_cards: RefCell::new(Vec::new()),
            on_empty_action: RefCell::new(None),
            chat_mode: Cell::new(false),
            expand_cards: Rc::new(Cell::new(false)),
            show_ai_images: Cell::new(true),
            show_clarify: Cell::new(true),
            on_clarify: RefCell::new(None),
            on_clarify_used: RefCell::new(None),
            tool_rows: RefCell::new(Vec::new()),
            theme: theme.clone(),
            empty_mark: mark.clone(),
            turn: RefCell::new(None),
            last_think_follow: Cell::new(None),
            find: RefCell::new(Find {
                entry: find_entry,
                count: find_count,
                bar: find_bar,
                prev: find_prev,
                next: find_next,
                close: find_close,
                hits: Vec::new(),
                index: 0,
            }),
        });
        view.wire_follow();
        view.wire_find();
        view.wire_more();
        view.wire_empty(&empty_buttons);
        view.sync_empty_mark();
        let weak = Rc::downgrade(&view);
        theme.connect_changed(move || {
            if let Some(view) = weak.upgrade() {
                view.sync_empty_mark();
                view.rerender();
            }
        });
        view
    }

    fn sync_empty_mark(&self) {
        let bytes = match self.theme.palette() {
            Palette::Dark => include_bytes!("../../resources/brand/mark-on-dark-64.png").as_slice(),
            Palette::Light => include_bytes!("../../resources/brand/mark-on-light-64.png").as_slice(),
        };
        if let Ok(texture) =
            gtk::gdk::Texture::from_bytes(&glib::Bytes::from_static(bytes))
        {
            self.empty_mark.set_paintable(Some(&texture));
        }
    }

    pub fn set_on_empty_action(&self, callback: impl Fn(&str) + 'static) {
        *self.on_empty_action.borrow_mut() = Some(Box::new(callback));
    }

    pub fn is_empty(&self) -> bool {
        self.messages.borrow().is_empty()
    }

    pub fn set_chat_mode(&self, chat: bool) {
        self.chat_mode.set(chat);
        self.root.remove_css_class("chat-mode");
        if chat {
            self.root.add_css_class("chat-mode");
        }
        self.empty_quick.set_visible(!chat);
        self.empty_hint.set_text(if chat {
            "Ask me something."
        } else {
            "Enter sends · / commands · Ctrl+K all · Ctrl+F search · Ctrl+/ shortcuts"
        });
        for row in self.tool_rows.borrow().iter() {
            row.set_chat_mode(chat);
        }
        for row in self.thinking_rows.borrow().iter() {
            row.set_chat_mode(chat);
        }
    }

    fn remember_tool(&self, row: &ToolRow) {
        row.set_chat_mode(self.chat_mode.get());
        let mut rows = self.tool_rows.borrow_mut();
        rows.push(row.clone());
        let excess = rows.len().saturating_sub(128);
        if excess > 0 {
            rows.drain(..excess);
        }
    }

    fn wire_empty(self: &Rc<Self>, buttons: &[(String, gtk::Button)]) {
        for (id, button) in buttons {
            let me = self.clone();
            let id = id.clone();
            button.connect_clicked(move |_| {
                if let Some(callback) = me.on_empty_action.borrow().as_ref() {
                    callback(&id);
                }
            });
        }
    }

    fn wire_find(self: &Rc<Self>) {
        let me = self.clone();
        self.find.borrow().entry.connect_changed(move |_| {
            let query = me.find.borrow().entry.text().to_string();
            me.find_apply(&query);
        });

        let me = self.clone();
        self.find.borrow().entry.connect_activate(move |_| me.find_step(1));

        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = self.clone();
        key.connect_key_pressed(move |_, key, _, state| {
            let shift = state.contains(gtk::gdk::ModifierType::SHIFT_MASK);
            match key {
                gtk::gdk::Key::Escape => {
                    me.find_close();
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter => {
                    me.find_step(if shift { -1 } else { 1 });
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Up | gtk::gdk::Key::KP_Up => {
                    me.find_step(-1);
                    glib::Propagation::Stop
                }
                gtk::gdk::Key::Down | gtk::gdk::Key::KP_Down => {
                    me.find_step(1);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        self.find.borrow().entry.add_controller(key);

        let me = self.clone();
        self.find
            .borrow()
            .prev
            .connect_clicked(move |_| me.find_step(-1));
        let me = self.clone();
        self.find
            .borrow()
            .next
            .connect_clicked(move |_| me.find_step(1));
        let me = self.clone();
        self.find
            .borrow()
            .close
            .connect_clicked(move |_| me.find_close());
    }

    pub fn find_open(self: &Rc<Self>) {
        {
            let find = self.find.borrow();
            find.bar.set_visible(true);
            find.entry.grab_focus();
            find.entry.select_region(0, -1);
        }
        let query = self.find.borrow().entry.text().to_string();
        if !query.is_empty() {
            self.find_apply(&query);
        }
    }

    fn find_reset(&self) {
        let mut find = self.find.borrow_mut();
        find.hits.clear();
        find.index = 0;
        find.count.set_text("");
    }

    pub fn find_query(&self, text: &str) {
        let entry = self.find.borrow().entry.clone();
        entry.set_text(text);
    }

    pub fn find_is_open(&self) -> bool {
        self.find.borrow().bar.is_visible()
    }

    pub fn find_close(&self) {
        self.find.borrow().bar.set_visible(false);
        let hits = std::mem::take(&mut self.find.borrow_mut().hits);
        for (label, _) in hits {
            label.remove_css_class("find-hit");
            label.remove_css_class("find-current");
        }
        self.find.borrow_mut().index = 0;
        self.find.borrow().count.set_text("");
        let entry = self.find.borrow().entry.clone();
        entry.set_text("");
    }

    fn find_apply(self: &Rc<Self>, query: &str) {
        let mut find = self.find.borrow_mut();
        for (label, _) in &find.hits {
            label.remove_css_class("find-hit");
            label.remove_css_class("find-current");
        }
        find.hits.clear();
        find.index = 0;

        if query.trim().is_empty() {
            find.count.set_text("");
            return;
        }

        let needle = query.to_lowercase();
        collect_labels(&self.list, &mut |label| {
            if find.hits.len() >= 500 {
                return;
            }
            if label.text().to_lowercase().contains(&needle) {
                label.add_css_class("find-hit");
                find.hits.push((label.clone(), 0));
            }
        });

        let total = find.hits.len();
        if total == 0 {
            // Pagination keeps older messages out of the widget tree. Say so
            // instead of implying the text is absent from the conversation.
            let older = self.history_start.get() > 0
                && self
                    .messages
                    .borrow()
                    .get(..self.history_start.get())
                    .is_some_and(|older| {
                        older.iter().any(|message| {
                            message_text(message).to_lowercase().contains(&needle)
                        })
                    });
            if older {
                find.count.set_text("load earlier");
                return;
            }
        }
        find.count.set_text(&format!("0/{total}"));
        drop(find);
        if total > 0 {
            self.find_step(1);
        }
    }

    fn find_step(self: &Rc<Self>, delta: isize) {
        let mut find = self.find.borrow_mut();
        let total = find.hits.len();
        if total == 0 {
            find.count.set_text("0/0");
            return;
        }
        let next = (find.index as isize + delta).rem_euclid(total as isize) as usize;
        for (label, _) in &find.hits {
            label.remove_css_class("find-current");
        }
        find.index = next;
        let label = find.hits[next].0.clone();
        label.add_css_class("find-current");
        find.count.set_text(&format!("{}/{total}", next + 1));
        drop(find);
        self.scroll_to_label(&label);
    }

    fn scroll_to_label(&self, label: &gtk::Label) {
        let Some(bounds) = label.compute_bounds(&self.list) else {
            return;
        };
        let adj = self.scroll.vadjustment();
        let center = bounds.y() as f64 + bounds.height() as f64 / 2.0;
        let target = (center - adj.page_size() / 2.0).clamp(0.0, adj.upper() - adj.page_size());
        adj.set_value(target.max(0.0));
    }

    fn hide_empty(&self) {
        self.empty.set_visible(false);
    }

    pub fn set_show_timestamps(&self, enabled: bool) {
        if self.show_timestamps.get() == enabled {
            return;
        }
        self.show_timestamps.set(enabled);
        self.rerender();
    }

    pub fn set_auto_scroll(&self, enabled: bool) {
        self.auto_scroll.set(enabled);
        if enabled {
            self.scroll_to_bottom();
        }
    }

    pub fn set_ai_images(&self, enabled: bool) {
        self.show_ai_images.set(enabled);
    }

    pub fn set_clarify(&self, enabled: bool) {
        self.show_clarify.set(enabled);
    }

    pub fn set_on_clarify(&self, callback: impl Fn(String) + 'static) {
        *self.on_clarify.borrow_mut() = Some(Rc::new(callback));
    }

    pub fn set_on_clarify_used(&self, callback: impl Fn(&Clarify) + 'static) {
        *self.on_clarify_used.borrow_mut() = Some(Rc::new(callback));
    }

    fn push_clarify(&self, clarify: &Clarify) {
        let Some(on_answer) = self.on_clarify.borrow().as_ref().cloned() else {
            return;
        };
        if let Some(used) = self.on_clarify_used.borrow().as_ref() {
            used(clarify);
        }
        let card = clarify_card(clarify, on_answer);
        self.push_stamped(&card);
    }

    pub fn set_cards_expanded(&self, enabled: bool) {
        self.expand_cards.set(enabled);
        for row in self.tool_rows.borrow().iter() {
            row.apply_default(enabled);
        }
    }

    pub fn set_chat_width(&self, width: i32) {
        let width = width.clamp(60, 120);
        if self.width.get() == width {
            return;
        }
        self.width.set(width);
        markdown::set_width(width);
        self.rerender();
    }

    fn stamp(&self) -> Option<gtk::Label> {
        if !self.show_timestamps.get() {
            return None;
        }
        let text = glib::DateTime::now_local()
            .ok()
            .and_then(|now| now.format("%H:%M").ok())
            .map(|text| text.to_string())
            .unwrap_or_default();
        let label = gtk::Label::new(Some(&text));
        label.add_css_class("chat-stamp");
        label.set_xalign(0.0);
        label.set_halign(gtk::Align::Start);
        Some(label)
    }

    fn push_stamped(&self, widget: &impl IsA<gtk::Widget>) {
        match self.stamp() {
            Some(stamp) => {
                let block = gtk::Box::new(gtk::Orientation::Vertical, 2);
                block.append(&stamp);
                block.append(widget);
                self.push(&block);
            }
            None => self.push(widget),
        }
    }

    fn wire_more(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.more.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.load_earlier();
            }
        });
    }

    fn load_earlier(self: &Rc<Self>) {
        if !self.inner.borrow().streams.is_empty()
            || self.inner.borrow().thinking.is_some()
        {
            return;
        }
        let start = self.history_start.get();
        if start == 0 {
            self.more.set_visible(false);
            return;
        }
        let new_start = start.saturating_sub(MESSAGE_PAGE);
        let batch = {
            let messages = self.messages.borrow();
            messages[new_start..start].to_vec()
        };
        let adj = self.scroll.vadjustment();
        let before_upper = adj.upper();
        let before_value = adj.value();

        self.render_batch_top(&batch);
        self.history_start.set(new_start);
        self.more.set_visible(new_start > 0);

        // The new upper bound only exists after the next allocation; restore the
        // same content under the cursor instead of jumping to the new top.
        let guard = self.programmatic.clone();
        let first = adj.clone();
        glib::idle_add_local_once(move || {
            guard.set(true);
            first.set_value(before_value + (first.upper() - before_upper).max(0.0));
            guard.set(false);
        });
        let guard = self.programmatic.clone();
        let later = adj.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
            guard.set(true);
            later.set_value(before_value + (later.upper() - before_upper).max(0.0));
            guard.set(false);
        });
    }

    fn render_batch_top(&self, batch: &[Value]) {
        let sink = gtk::Box::new(gtk::Orientation::Vertical, 12);
        *self.sink.borrow_mut() = Some(sink.clone());
        self.render_messages(batch);
        *self.sink.borrow_mut() = None;

        let mut cursor: Option<gtk::Widget> = Some(self.more.clone().upcast());
        let mut child = sink.first_child();
        while let Some(current) = child {
            let next = current.next_sibling();
            sink.remove(&current);
            self.list.insert_child_after(&current, cursor.as_ref());
            cursor = Some(current);
            child = next;
        }
    }

    fn wire_follow(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let previous_size = Cell::new((0, 0));
        self.root.add_tick_callback(move |root, _| {
            let Some(view) = weak.upgrade() else { return glib::ControlFlow::Break };
            let size = (root.width(), root.height());
            if size != previous_size.replace(size) {
                for row in view.thinking_rows.borrow().iter().filter(|row| row.expanded.get()) {
                    size_thinking_viewport(&row.body, &row.content, true);
                }
            }
            glib::ControlFlow::Continue
        });
        let follow = self.follow.clone();
        let guard = self.programmatic.clone();
        self.scroll.vadjustment().connect_value_changed(move |adj| {
            if guard.get() {
                return;
            }
            follow.set(adj.upper() - adj.page_size() - adj.value() <= 24.0);
        });

        // Layout is deferred while the window is in the background, so the
        // adjustment's upper bound changes only after the window comes back.
        // Re-anchor whenever the content height settles and we are following.
        let weak = Rc::downgrade(self);
        self.scroll
            .vadjustment()
            .connect_notify_local(Some("upper"), move |_, _| {
                if let Some(view) = weak.upgrade() {
                    if view.auto_scroll.get() && view.follow.get() {
                        view.maybe_follow();
                    }
                }
            });

        // Coming back from the background / another workspace: if the user was
        // following, catch up immediately instead of staying mid-history.
        let weak = Rc::downgrade(self);
        self.scroll.connect_map(move |scroll| {
            if scroll.root().is_none() {
                return;
            }
            let Some(view) = weak.upgrade() else {
                return;
            };
            if view.window_hooked.replace(true) {
                return;
            }
            let Some(root) = scroll.root() else {
                return;
            };
            let Ok(window) = root.downcast::<gtk::Window>() else {
                return;
            };
            let weak = weak.clone();
            window.connect_notify_local(Some("is-active"), move |window, _| {
                if !window.is_active() {
                    return;
                }
                if let Some(view) = weak.upgrade() {
                    if view.auto_scroll.get() && view.follow.get() {
                        view.scroll_to_bottom();
                    }
                }
            });
        });
    }

    fn maybe_follow(&self) {
        if !self.auto_scroll.get() || !self.follow.get() {
            return;
        }
        if self.follow_scheduled.replace(true) {
            return;
        }
        let adj = self.scroll.vadjustment();
        let flag = self.follow_scheduled.clone();
        let guard = self.programmatic.clone();
        let adj_idle = adj.clone();
        glib::idle_add_local_once(move || {
            flag.set(false);
            jump(&adj_idle, &guard);
        });

        let auto = self.auto_scroll.clone();
        let follow = self.follow.clone();
        let guard = self.programmatic.clone();
        for delay in [80u64, 240] {
            let adj = adj.clone();
            let auto = auto.clone();
            let follow = follow.clone();
            let guard = guard.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
                if auto.get() && follow.get() {
                    jump(&adj, &guard);
                }
            });
        }
    }

    fn scroll_to_bottom(&self) {
        self.follow.set(true);
        self.maybe_follow();
        let adj = self.scroll.vadjustment();
        let guard = self.programmatic.clone();
        glib::idle_add_local_once(move || jump(&adj, &guard));
    }

    fn settle_to_bottom(&self) {
        let adj = self.scroll.vadjustment();
        for delay in [100u64, 300, 600] {
            let adj = adj.clone();
            let guard = self.programmatic.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
                jump(&adj, &guard)
            });
        }
    }

    fn push(&self, widget: &impl IsA<gtk::Widget>) {
        self.hide_empty();
        widget.add_css_class("enter");
        let target = self.sink.borrow().clone();
        match target {
            Some(sink) => sink.append(widget),
            None => self.list.append(widget),
        }
        let widget = widget.as_ref().clone();
        glib::idle_add_local_once(move || widget.remove_css_class("enter"));
        if self.sink.borrow().is_none() {
            self.maybe_follow();
        }
    }

    pub fn append_user(&self, text: &str) {
        self.append_user_mark(text, None, &[]);
    }

    pub fn append_user_marked(&self, text: &str, mark: &str) {
        self.append_user_mark(text, Some(mark), &[]);
    }

    pub fn append_user_images(&self, text: &str, images: &[ImageBlock]) {
        self.append_user_mark(text, None, images);
    }

    pub fn append_user_attachments(
        &self,
        text: &str,
        images: &[ImageBlock],
        files: &[FileBlock],
    ) {
        let message = user_message_with_files(text, None, images, files);
        self.messages.borrow_mut().push(message);
        let block = user_block_full(text, None, self.width.get(), images, files);
        self.wire_user_menu(&block, text);
        if !text.trim().is_empty() {
            let turn = TurnUi::new(block, &self.theme);
            let root = turn.root.clone();
            *self.turn.borrow_mut() = Some(turn);
            self.push_stamped(&root);
        } else {
            self.push_stamped(&block);
        }
    }

    fn append_user_mark(&self, text: &str, mark: Option<&str>, images: &[ImageBlock]) {
        let message = user_message(text, mark, images);
        self.messages.borrow_mut().push(message);
        let block = user_block(text, mark, self.width.get(), images);
        self.wire_user_menu(&block, text);
        if mark.is_none() && !text.trim().is_empty() {
            let turn = TurnUi::new(block, &self.theme);
            let root = turn.root.clone();
            *self.turn.borrow_mut() = Some(turn);
            self.push_stamped(&root);
        } else {
            self.push_stamped(&block);
        }
    }

    pub fn turn_update(&self, phase: &str, elapsed: &str, tokens: u64) {
        if let Some(turn) = self.turn.borrow().as_ref() {
            let running = phase != "DONE" && phase != "ERROR" && phase != "STOPPED";
            turn.set(phase, elapsed, tokens, running);
        }
    }

    pub fn turn_finish(&self, phase: &str, elapsed: &str, tokens: u64) {
        self.seal_stream();
        self.thinking_end("");
        if let Some(turn) = self.turn.borrow().as_ref() {
            turn.set(phase, elapsed, tokens, false);
        }
    }

    pub fn append_user_record(&self, message: &Value) {
        let images = images::blocks_from_message(message);
        if images.is_empty() {
            return;
        }
        let text = message_text(message);
        if let Some(last) = self.messages.borrow().last() {
            if last.get("role").and_then(Value::as_str) == Some("user")
                && same_user_content(last, message)
            {
                return;
            }
        }
        self.messages.borrow_mut().push(message.clone());
        let block = user_block(&text, None, self.width.get(), &images);
        self.wire_user_menu(&block, &text);
        self.push_stamped(&block);
    }

    pub fn set_on_user_menu(&self, callback: impl Fn(gtk::Box, String) + 'static) {
        *self.on_user_menu.borrow_mut() = Some(Rc::new(callback));
    }

    fn wire_user_menu(&self, block: &gtk::Box, text: &str) {
        let Some(callback) = self.on_user_menu.borrow().as_ref().cloned() else {
            return;
        };
        // Weak: the gesture lives on the block, so capturing the block strongly
        // would leak every user bubble (and its AppUi) for the session's life.
        let block_c = block.downgrade();
        let text = text.to_string();
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gtk::gdk::BUTTON_SECONDARY);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        gesture.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let Some(block_c) = block_c.upgrade() else {
                return;
            };
            callback(block_c, text.clone());
        });
        block.add_controller(gesture);
    }

    fn wire_assistant_right_click(&self, block: &gtk::Box) {
        // Copy lives in the per-message action button. Right-click has no menu.
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gtk::gdk::BUTTON_SECONDARY);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        gesture.connect_pressed(|gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        block.add_controller(gesture);
    }

    pub fn expand_diffs(&self) {
        let cards = self.diff_cards.borrow().clone();
        for weak in cards {
            if let Some(state) = weak.upgrade() {
                if !state.expanded.get() {
                    state.button.emit_clicked();
                }
            }
        }
    }

    pub fn scroll_to_last_diff(&self) {
        let cards = self.diff_cards.borrow().clone();
        let Some(state) = cards.iter().rev().find_map(|weak| weak.upgrade()) else {
            return;
        };
        let anchor = state.anchor.clone();
        let list = self.list.clone();
        let adj = self.scroll.vadjustment();
        glib::idle_add_local_once(move || {
            let point = anchor.compute_point(&list, &gtk::graphene::Point::new(0.0, 0.0));
            if let Some(point) = point {
                adj.set_value((point.y() as f64 - 16.0).max(0.0));
            }
        });
    }

    fn register_diff(&self, state: &Rc<DiffState>) {
        let mut cards = self.diff_cards.borrow_mut();
        cards.retain(|weak| weak.strong_count() > 0);
        cards.push(Rc::downgrade(state));
    }

    pub fn begin_assistant(&self) {
        self.seal_stream();
        self.thinking_end("");
        self.assistant_had_thinking.set(false);
    }

    pub fn set_smooth_streaming(&self, enabled: bool) {
        self.smooth_streaming.set(enabled && gtk::Settings::default()
            .is_some_and(|settings| settings.is_gtk_enable_animations()));
    }

    fn new_stream(&self) -> Stream {
        let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 8);
        wrapper.set_halign(gtk::Align::Fill);
        wrapper.add_css_class("assistant-msg");

        let label = gtk::Label::new(None);
        label.add_css_class("assistant-text");
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_xalign(0.0);
        label.set_halign(gtk::Align::Start);
        label.set_selectable(true);
        label.set_max_width_chars(self.width.get());
        self.wire_assistant_right_click(&wrapper);
        if let Some(stamp) = self.stamp() {
            wrapper.append(&stamp);
        }
        wrapper.append(&label);
        label.set_visible(false);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let tail = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.append(&tail);
        wrapper.append(&body);

        self.hide_empty();
        self.list.append(&wrapper);
        self.maybe_follow();

        Stream {
            wrapper,
            label,
            body,
            tail,
            text: String::new(),
            rendered: 0,
            committed: 0,
            updated: std::time::Instant::now(),
            pacer: crate::streaming::Pacer::default(),
            finished: false,
        }
    }

    pub fn assistant_delta(self: &Rc<Self>, index: i64, delta: &str) {
        let mut inner = self.inner.borrow_mut();
        if !inner.streams.contains_key(&index) {
            let stream = self.new_stream();
            inner.streams.insert(index, stream);
        }
        let Some(stream) = inner.streams.get_mut(&index) else {
            return;
        };
        stream.text.push_str(delta);
        stream.updated = std::time::Instant::now();
        drop(inner);
        self.schedule_stream();
    }

    fn schedule_stream(self: &Rc<Self>) {
        if !self.stream_scheduled.replace(true) {
            let weak = Rc::downgrade(self);
            let delay = if self.smooth_streaming.get() { crate::streaming::FRAME_MS } else { 80 };
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(me) = weak.upgrade() else { return; };
                me.stream_scheduled.set(false);
                let mut changed = false;
                let mut pending = false;
                for stream in me.inner.borrow_mut().streams.values_mut() {
                    if !stream.finished && stream.rendered != stream.text.len() {
                        let end = stream.pacer.reveal_end(&stream.text, stream.rendered,
                            stream.updated.elapsed(), me.smooth_streaming.get());
                        pending |= end != stream.text.len();
                        if end == stream.rendered { continue; }
                        while let Some(child) = stream.tail.first_child() { stream.tail.remove(&child); }
                        let stable = stream.committed + crate::streaming::stable_end(&stream.text[stream.committed..end]);
                        if stable > stream.committed {
                            stream.body.remove(&stream.tail);
                            for widget in markdown::render(&stream.text[stream.committed..stable]) {
                                stream.body.append(&widget);
                            }
                            stream.body.append(&stream.tail);
                            stream.committed = stable;
                        }
                        for widget in markdown::render(&format!("{}▍", &stream.text[stream.committed..end])) {
                            stream.tail.append(&widget);
                        }
                        stream.rendered = end;
                        changed = true;
                    }
                }
                if changed { me.maybe_follow(); }
                if pending { me.schedule_stream(); }
            });
        }
    }

    pub fn assistant_text_end(&self, index: i64, content: &str) {
        let mut inner = self.inner.borrow_mut();
        if let Some(stream) = inner.streams.get_mut(&index) {
            if stream.finished { return; }
            if !content.is_empty() { stream.text = content.to_string(); }
            stream.label.set_visible(false);
            stream.label.set_text("");
            stream.wrapper.remove(&stream.body);
            self.render_assistant_text(&stream.wrapper, &stream.text);
            stream.finished = true;
        }
        drop(inner);
        self.maybe_follow();
    }

    pub fn assistant_final(&self, message: &Value) {
        self.messages.borrow_mut().push(message.clone());
        let mut streams = std::mem::take(&mut self.inner.borrow_mut().streams);
        let mut previous = None::<gtk::Widget>;
        for (index, block) in assistant_blocks(message, self.show_ai_images.get()) {
            let mut question = None;
            let widget: gtk::Widget = match block {
                HistBlock::Text(text) => {
                    let (text, clarify) = if self.show_clarify.get() && self.on_clarify.borrow().is_some() {
                        clarify::extract(&text)
                    } else {
                        (text, None)
                    };
                    question = clarify;
                    if text.trim().is_empty() && question.is_none() { continue; }
                    if let Some(stream) = streams.remove(&(index as i64)) {
                        // Keep the streamed position, including the timestamp.
                        if stream.finished && stream.text == text && question.is_none() {
                            previous = Some(stream.wrapper.upcast());
                            continue;
                        }
                        while let Some(child) = stream.label.next_sibling() {
                            stream.wrapper.remove(&child);
                        }
                        stream.wrapper.remove(&stream.label);
                        self.render_assistant_text(&stream.wrapper, &text);
                        previous = Some(stream.wrapper.upcast());
                        if let Some(question) = question { self.push_clarify(&question); }
                        continue;
                    }
                    self.assistant_body(&text).upcast()
                }
                HistBlock::Images(images) => gallery::widget(images).upcast(),
                HistBlock::Thinking(text) => {
                    if self.assistant_had_thinking.get() || text.trim().is_empty() { continue; }
                    let row = ThinkingRow::new("medium", self.width.get());
                    row.set_text(&text);
                    row.show_done();
                    self.remember_thinking(&row);
                    row.root.upcast()
                }
            };
            let next = streams.iter().filter(|(key, _)| **key >= index as i64)
                .min_by_key(|(key, _)| *key).map(|(_, stream)| stream.wrapper.clone());
            if let Some(next) = next {
                self.list.insert_child_after(&widget, next.prev_sibling().as_ref());
            } else if let Some(previous) = previous.as_ref() {
                self.list.insert_child_after(&widget, Some(previous));
            } else {
                self.push_stamped(&widget);
            }
            // A stamped widget is wrapped; use the top-level child as anchor.
            previous = if widget.parent().as_ref() == Some(self.list.upcast_ref()) {
                Some(widget)
            } else {
                widget.parent()
            };
            if let Some(question) = question {
                self.push_clarify(&question);
            }
        }
        for (_, stream) in streams {
            self.list.remove(&stream.wrapper);
        }
        self.maybe_follow();
    }

    pub fn seal_stream(&self) {
        let mut inner = self.inner.borrow_mut();
        let streams = std::mem::take(&mut inner.streams);
        for (_, stream) in streams {
            if stream.text.trim().is_empty() {
                self.list.remove(&stream.wrapper);
            } else {
                if !stream.finished {
                    stream.label.set_visible(false);
                    stream.label.set_text("");
                    stream.wrapper.remove(&stream.body);
                    self.render_assistant_text(&stream.wrapper, &stream.text);
                }
            }
        }
    }

    pub fn thinking_start(&self, level: &str) {
        self.assistant_had_thinking.set(true);
        self.seal_stream();
        let row = ThinkingRow::new(level, self.width.get());
        self.remember_thinking(&row);
        let mut inner = self.inner.borrow_mut();
        let handle = row.clone();
        inner.thinking = Some(row);
        drop(inner);
        self.push_stamped(&handle.root);
        handle.show_running();
    }

    fn remember_thinking(&self, row: &ThinkingRow) {
        row.set_chat_mode(self.chat_mode.get());
        row.smooth.set(self.smooth_streaming.get());
        let mut rows = self.thinking_rows.borrow_mut();
        rows.push(row.clone());
        let excess = rows.len().saturating_sub(64);
        if excess > 0 {
            rows.drain(..excess);
        }
    }

    pub fn thinking_delta(&self, delta: &str) {
        {
            let inner = self.inner.borrow();
            if let Some(row) = inner.thinking.as_ref() {
                row.push(delta);
            } else {
                drop(inner);
                self.thinking_start("medium");
                self.thinking_delta(delta);
                return;
            }
        }
        let now = std::time::Instant::now();
        let should_follow = self
            .last_think_follow
            .get()
            .map_or(true, |last| now.duration_since(last).as_millis() >= 90);
        if should_follow {
            self.last_think_follow.set(Some(now));
            self.maybe_follow();
        }
    }

    pub fn expand_thinking(&self) {
        {
            let inner = self.inner.borrow();
            if let Some(row) = inner.thinking.as_ref() {
                row.set_expanded(true);
                return;
            }
        }
        if let Some(row) = self.thinking_rows.borrow().last() {
            row.set_expanded(true);
        }
    }

    pub fn thinking_end(&self, content: &str) {
        let mut inner = self.inner.borrow_mut();
        if let Some(row) = inner.thinking.take() {
            if !content.is_empty() {
                row.set_text(content);
                scroll_thinking_to_end(&row.body);
            }
            row.show_done();
        }
        drop(inner);
        self.maybe_follow();
    }

    pub fn tool_start(&self, id: &str, name: &str, args: &Value) {
        self.seal_stream();
        let row = ToolRow::new(name, args, self.width.get(), self.expand_cards.clone());
        row.set_state("pending");
        self.push_stamped(&row.card);
        self.remember_tool(&row);
        self.inner.borrow_mut().tools.insert(id.to_string(), row);
    }

    pub fn tool_update(&self, id: &str, partial: &Value) {
        {
            let inner = self.inner.borrow();
            if let Some(row) = inner.tools.get(id) {
                let text = text_of_result(partial);
                if !text.is_empty() {
                    row.set_output(&text);
                }
            }
        }
        self.maybe_follow();
    }

    pub fn tool_append(&self, id: &str, delta: &str) {
        let mut inner = self.inner.borrow_mut();
        if !inner.tools.contains_key(id) {
            let row = ToolRow::new(
                "bash",
                &Value::Null,
                self.width.get(),
                self.expand_cards.clone(),
            );
            row.set_state("pending");
            self.push_stamped(&row.card);
            self.remember_tool(&row);
            inner.tools.insert(id.to_string(), row);
        }
        if let Some(row) = inner.tools.get(id) {
            row.append_output(delta);
        }
        drop(inner);
        self.maybe_follow();
    }

    pub fn bash_finish(
        &self,
        id: &str,
        output: &str,
        exit_code: Option<i64>,
        cancelled: bool,
        truncated: bool,
    ) {
        let mut inner = self.inner.borrow_mut();
        let row = match inner.tools.remove(id) {
            Some(row) => row,
            None => {
                let row = ToolRow::new(
                "bash",
                &Value::Null,
                self.width.get(),
                self.expand_cards.clone(),
            );
                self.push_stamped(&row.card);
                self.remember_tool(&row);
                row
            }
        };
        if !output.is_empty() && (!truncated || row.output_text().is_empty()) {
            row.set_output(output);
        }
        let ok = !cancelled && exit_code.unwrap_or(1) == 0;
        row.set_state(if ok { "success" } else { "error" });
        let meta = if cancelled {
            "canceled".to_string()
        } else {
            let mut meta = match exit_code {
                Some(code) => format!("output {code}"),
                None => "no code".to_string(),
            };
            if truncated {
                meta.push_str("· truncated");
            }
            meta
        };
        row.set_meta(&meta);

        self.messages.borrow_mut().push(json!({
            "role": "toolResult",
            "toolCallId": id,
            "tool": "bash",
            "content": [{"type": "text", "text": row.output_text()}],
            "isError": !ok,
        }));
        drop(inner);
        self.maybe_follow();
    }

    pub fn tool_end(&self, id: &str, result: &Value, is_error: bool, duration_ms: Option<f64>) {
        let mut inner = self.inner.borrow_mut();
        if let Some(row) = inner.tools.remove(id) {
            let text = text_of_result(result);
            if !text.is_empty() {
                row.set_output(&text);
            }
            let images = tool_images(result);
            if self.show_ai_images.get() && !images.is_empty() {
                let gallery = gallery::widget(images.iter().cloned().map(Into::into).collect());
                let anchor = row.card.upcast_ref::<gtk::Widget>();
                let wrapped = anchor.parent();
                let top = if wrapped.as_ref() == Some(self.list.upcast_ref()) {
                    Some(anchor.clone())
                } else {
                    wrapped.filter(|parent| parent.parent().as_ref() == Some(self.list.upcast_ref()))
                };
                if let Some(top) = top {
                    self.list.insert_child_after(&gallery, Some(&top));
                } else {
                    self.push(&gallery);
                }
            }
            if let Some(patch) = result
                .get("details")
                .and_then(|details| details.get("patch"))
                .and_then(Value::as_str)
            {
                if row.set_diff(&diff::parse(patch)) {
                    if let Some(state) = row.diff_state() {
                        self.register_diff(&state);
                    }
                }
            }
            row.set_chat_mode(self.chat_mode.get());
            row.set_state(if is_error { "error" } else { "success" });
            if let Some(ms) = duration_ms {
                row.set_meta(&format!("{:.1}s", ms / 1000.0));
            }
            let mut entry = json!({
                "role": "toolResult",
                "toolCallId": id,
                "tool": row.name,
                "content": [{"type": "text", "text": row.output.text().to_string()}],
                "isError": is_error,
            });
            if let Some(details) = result.get("details") {
                entry["details"] = details.clone();
            }
            for image in images {
                entry["content"].as_array_mut().unwrap().push(json!({
                    "type": "image", "data": image.data, "mimeType": image.mime,
                }));
            }
            self.messages.borrow_mut().push(entry);
        }
        drop(inner);
        self.maybe_follow();
    }

    pub fn note(&self, text: &str, is_error: bool) {
        let label = gtk::Label::new(None);
        label.add_css_class("chat-note");
        if is_error {
            label.add_css_class("error");
        }
        label.set_text(text);
        label.set_wrap(true);
        label.set_xalign(0.0);
        label.set_halign(gtk::Align::Start);
        label.set_selectable(true);
        label.set_max_width_chars(self.width.get());
        self.push_stamped(&label);
    }

    pub fn clear(&self) {
        self.find_reset();
        self.turn.borrow_mut().take();
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        *self.inner.borrow_mut() = Inner::default();
        self.messages.borrow_mut().clear();
        self.history_start.set(0);
        self.more.set_visible(false);
        self.diff_cards.borrow_mut().clear();
        self.thinking_rows.borrow_mut().clear();
        self.tool_rows.borrow_mut().clear();
        self.empty.set_visible(true);
    }

    pub fn load_messages(&self, messages: &[Value]) {
        self.clear();
        *self.messages.borrow_mut() = messages.to_vec();
        let start = messages.len().saturating_sub(INITIAL_MESSAGES);
        self.history_start.set(start);
        self.more.set_visible(start > 0);
        self.list.prepend(&self.more);
        self.render_messages(&messages[start..]);
        self.scroll_to_bottom();
        self.settle_to_bottom();
    }

    pub async fn qa_thought_clicks(self: &Rc<Self>, window: &gtk::Window) -> Value {
        fn input(args: &[&str]) -> String {
            let output = std::process::Command::new("xdotool").args(args).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap()
        }
        async fn click(widget: &impl IsA<gtk::Widget>, window: &gtk::Window, id: &str) {
            let rect = widget.compute_bounds(window).unwrap();
            let x = (rect.x() + rect.width() / 2.0).round().to_string();
            let y = (rect.y() + rect.height().min(40.0) / 2.0).round().to_string();
            input(&["mousemove", "--window", id, &x, &y]);
            // Let GTK process crossing/tooltip dismissal before XTest presses.
            glib::timeout_future(Duration::from_millis(80)).await;
            input(&["click", "1"]);
            glib::timeout_future(Duration::from_millis(550)).await;
        }
        let id = input(&["search", "--onlyvisible", "--name", "^Thought click proof$"])
            .lines().last().unwrap().to_string();
        input(&["windowfocus", &id]);
        let mut cases = Vec::new();
        for chat_mode in [false, true] {
            for phase in ["running", "finished", "history"] {
                for long in [false, true] {
                    if cases.len() >= std::env::var("PI_DESKTOP_QA_CLICK_LIMIT").ok()
                        .and_then(|value| value.parse::<usize>().ok()).unwrap_or(usize::MAX) { continue; }
                    self.clear();
                    self.set_chat_mode(chat_mode);
                    self.set_smooth_streaming(phase == "running");
                    let text = format!("**Checking click toggles**\n\n{}",
                        "A reasoning line with selectable text.\n".repeat(if long { 100 } else { 1 }));
                    if phase == "history" {
                        self.load_messages(&[json!({"role":"assistant","content":[{"type":"thinking","thinking":text}]})]);
                    } else {
                        self.thinking_start("high");
                        self.thinking_delta(&text);
                        if phase == "finished" { self.thinking_end(&text); }
                    }
                    glib::timeout_future(Duration::from_millis(550)).await;
                    let row = self.thinking_rows.borrow().last().unwrap().clone();
                    let header = row.root.first_child().unwrap();
                    let before = if row.body.is_visible() { row.body.height() } else { 0 };
                    click(&header, window, &id).await;
                    let opened = row.expanded.get() && row.body.is_visible();
                    let opened_height = row.body.height();
                    let proof = phase == "running" && !chat_mode && long;
                    if proof {
                        if let Ok(path) = std::env::var("PI_DESKTOP_SNAPSHOT") {
                            assert!(crate::snapshot(window, &format!("{path}.expanded.png")));
                        }
                    }
                    click(&header, window, &id).await;
                    let closed = !row.expanded.get() && (!chat_mode || !row.body.is_visible());
                    let closed_height = if row.body.is_visible() { row.body.height() } else { 0 };
                    if proof {
                        if let Ok(path) = std::env::var("PI_DESKTOP_SNAPSHOT") {
                            assert!(crate::snapshot(window, &format!("{path}.collapsed.png")));
                        }
                    }
                    click(&header, window, &id).await;
                    self.set_chat_mode(chat_mode);
                    glib::timeout_future(Duration::from_millis(150)).await;
                    let persisted = row.expanded.get();
                    if !row.expanded.get() { click(&header, window, &id).await; }
                    if phase == "running" {
                        self.thinking_delta("\nA live update must preserve expansion.");
                        glib::timeout_future(Duration::from_millis(150)).await;
                    }
                    let live_preserved = row.expanded.get();
                    let mut resized = true;
                    let mut resize_measure = None;
                    if long {
                        window.set_default_size(window.width(), 420);
                        resized = false;
                        for _ in 0..30 {
                            glib::timeout_future(Duration::from_millis(50)).await;
                            if row.expanded.get() && window.height() <= 420
                                && row.body.height() <= (window.height() * 3 / 5).min(THINK_EXPANDED_HEIGHT) + 16 {
                                resized = true;
                                break;
                            }
                        }
                        resize_measure = Some((window.height(), row.body.height()));
                        window.set_default_size(window.width(), 720);
                        for _ in 0..30 {
                            glib::timeout_future(Duration::from_millis(50)).await;
                            if window.height() == 720 { break; }
                        }
                    }
                    click(&row.body, window, &id).await;
                    let body_closed = !row.expanded.get();
                    let body_selection = row.content.selection_bounds();
                    let mut body_reopens = true;
                    if !chat_mode {
                        click(&row.body, window, &id).await;
                        body_reopens = row.expanded.get();
                    }
                    if !row.expanded.get() { click(&header, window, &id).await; }
                    // Actual pointer dragging must still select text, not fold it.
                    let mut selected = true;
                    let mut double_selected = true;
                    let mut scroll_preserved = true;
                    if long {
                        let rect = row.body.compute_bounds(window).unwrap();
                        let x = (rect.x() + 24.0).round().to_string();
                        let y = (rect.y() + 24.0).round().to_string();
                        let end = (rect.x() + 180.0).round().to_string();
                        input(&["mousemove", "--window", &id, &end, &y]);
                        glib::timeout_future(Duration::from_millis(80)).await;
                        input(&["click", "--repeat", "2", "--delay", "70", "1"]);
                        glib::timeout_future(Duration::from_millis(550)).await;
                        double_selected = row.content.selection_bounds().is_some() && row.expanded.get();
                        row.content.select_region(0, 0);
                        input(&["mousemove", "--window", &id, &x, &y]);
                        glib::timeout_future(Duration::from_millis(80)).await;
                        input(&["mousedown", "1", "mousemove", "--window", &id, &end, &y, "mouseup", "1"]);
                        glib::timeout_future(Duration::from_millis(550)).await;
                        selected = row.content.selection_bounds().is_some() && row.expanded.get();
                        input(&["mousemove", "--window", &id, &x, &y]);
                        glib::timeout_future(Duration::from_millis(80)).await;
                        input(&["click", "4"]);
                        glib::timeout_future(Duration::from_millis(200)).await;
                        scroll_preserved = row.expanded.get();
                    }
                    let mut repeated = true;
                    for _ in 0..4 {
                        let was = row.expanded.get();
                        click(&header, window, &id).await;
                        repeated &= row.expanded.get() != was;
                    }
                    let rect = header.compute_bounds(window).unwrap();
                    let x = (rect.x() + rect.width() / 2.0).round().to_string();
                    let y = (rect.y() + rect.height() / 2.0).round().to_string();
                    let was = row.expanded.get();
                    input(&["mousemove", "--window", &id, &x, &y]);
                    glib::timeout_future(Duration::from_millis(80)).await;
                    input(&["click", "--repeat", "2", "--delay", "70", "1"]);
                    glib::timeout_future(Duration::from_millis(550)).await;
                    let rapid = row.expanded.get() == was;
                    header.grab_focus();
                    let was = row.expanded.get();
                    input(&["key", "space"]);
                    glib::timeout_future(Duration::from_millis(250)).await;
                    let keyboard = row.expanded.get() != was;
                    let was = row.expanded.get();
                    if phase == "running" {
                        self.thinking_end("");
                        glib::timeout_future(Duration::from_millis(150)).await;
                    }
                    let finish_preserved = row.expanded.get() == was;
                    cases.push(json!({"chat":chat_mode,"phase":phase,"long":long,
                        "opened":opened,"before":before,"opened_height":opened_height,
                        "closed":closed,"closed_height":closed_height,"persisted":persisted,
                        "live_preserved":live_preserved,"finish_preserved":finish_preserved,
                        "body_closed":body_closed,"body_selection":body_selection,
                        "body_reopens":body_reopens,"resized":resized,"resize_measure":resize_measure,
                        "selected":selected,"double_selected":double_selected,"scroll_preserved":scroll_preserved,
                        "repeated":repeated,"rapid":rapid,"keyboard":keyboard}));
                }
            }
        }
        json!({"physical_pointer":true,"width":window.width(),"cases":cases})
    }

    pub async fn qa_long_session(self: &Rc<Self>) -> Value {
        let messages: Vec<_> = (0..10_000).map(|index| match index % 3 {
            0 => json!({"role":"user","content":format!("Question {index}: {}", "ação 漢字 🤔 ".repeat(80))}),
            1 => json!({"role":"assistant","content":[{"type":"thinking","thinking":"**Checking thinking clamp behavior**"},
                {"type":"text","text":format!("## Answer {index}\n\n**Formatted** and `code`.\n\n{}", "Long session text. ".repeat(100))}]}),
            _ => json!({"role":"toolResult","tool":"bash","toolCallId":format!("tool-{index}"),
                "content":[{"type":"text","text":"output\n".repeat(100)}]}),
        }).collect();
        let started = std::time::Instant::now();
        self.load_messages(&messages);
        let initial_start = self.history_start.get();
        let initial_widgets = self.list.observe_children().n_items();
        glib::timeout_future(Duration::from_millis(200)).await;
        for _ in 0..10 {
            self.load_earlier();
            glib::timeout_future(Duration::from_millis(20)).await;
        }
        let paged_start = self.history_start.get();
        let retained = (self.thinking_rows.borrow().len(), self.tool_rows.borrow().len());
        self.begin_assistant();
        let text = "# Live formatting\n\n**Bold before completion** and `code`.\n\n".repeat(1000);
        for chunk in text.as_bytes().chunks(173) {
            self.assistant_delta(7, std::str::from_utf8(chunk).unwrap());
        }
        glib::timeout_future(Duration::from_millis(180)).await;
        let live_heading = self.list.last_child().is_some_and(|wrapper| {
            let mut found = false;
            fn visit(widget: &gtk::Widget, found: &mut bool) {
                *found |= widget.has_css_class("md-h1");
                let mut child = widget.first_child();
                while let Some(current) = child { child = current.next_sibling(); visit(&current, found); }
            }
            visit(&wrapper, &mut found);
            found
        });
        self.assistant_text_end(7, &text);
        self.assistant_final(&json!({"role":"assistant","content":[
            {"type":"thinking","thinking":""},{"type":"thinking","thinking":""},{"type":"thinking","thinking":""},
            {"type":"thinking","thinking":""},{"type":"thinking","thinking":""},{"type":"thinking","thinking":""},
            {"type":"thinking","thinking":""},{"type":"text","text":text}]}));
        let count = self.messages.borrow().len();
        self.load_messages(&messages);
        let reloaded = self.history_start.get();
        self.thinking_start("high");
        self.thinking_delta(&"漢".repeat(400_000));
        self.thinking_end("**Checking thinking clamp behavior**");
        self.expand_thinking();
        self.tool_append("unicode-long-output", &"漢".repeat(400_000));
        let unicode_tool_bytes = self.inner.borrow().tools["unicode-long-output"].text.borrow().len();
        glib::timeout_future(Duration::from_millis(450)).await;
        let peak_kib = std::fs::read_to_string("/proc/self/status").ok().and_then(|text|
            text.lines().find_map(|line| line.strip_prefix("VmHWM:")?.split_whitespace().next()?.parse::<u64>().ok()));
        json!({"messages":messages.len(),"initial_start":initial_start,"initial_widgets":initial_widgets,
            "paged_start":paged_start,"retained":retained,"live_heading":live_heading,
            "final_count":count,"reloaded_start":reloaded,"elapsed_ms":started.elapsed().as_millis(),
            "unicode_tool_bytes":unicode_tool_bytes,
            "peak_rss_kib":peak_kib,
            "thought_title":self.thinking_rows.borrow().last().map(|row| row.title.text().to_string())})
    }

    fn render_messages(&self, messages: &[Value]) {
        for message in messages {
            let role = message.get("role").and_then(Value::as_str).unwrap_or("");
            match role {
                "user" => {
                    let text = message_text(message);
                    let images = images::blocks_from_message(message);
                    let files = file_blocks_from_message(message);
                    if !text.trim().is_empty() || !images.is_empty() || !files.is_empty() {
                        let mark = message.get("mark").and_then(Value::as_str);
                        let block =
                            user_block_full(&text, mark, self.width.get(), &images, &files);
                        self.wire_user_menu(&block, &text);
                        self.push_stamped(&block);
                    }
                }
                "assistant" => {
                    for (_, block) in assistant_blocks(message, self.show_ai_images.get()) {
                        match block {
                            HistBlock::Thinking(text) => {
                                if text.trim().is_empty() {
                                    continue;
                                }
                                let row = ThinkingRow::new("medium", self.width.get());
                                row.set_chat_mode(self.chat_mode.get());
                                row.set_text(&text);
                                row.show_done();
                                self.remember_thinking(&row);
                                self.push_stamped(&row.root);
                            }
                            HistBlock::Text(text) => {
                                if text.trim().is_empty() {
                                    continue;
                                }
                                self.append_assistant(&text);
                            }
                            HistBlock::Images(images) => {
                                self.push(&gallery::widget(images));
                            }
                        }
                    }
                }
                "toolResult" => {
                    let row = ToolRow::from_history(
                        message,
                        self.width.get(),
                        self.expand_cards.clone(),
                    );
                    if let Some(state) = row.diff_state() {
                        self.register_diff(&state);
                    }
                    self.remember_tool(&row);
                    self.push_stamped(&row.card);
                    if self.show_ai_images.get() {
                        let images = tool_images(message);
                        if !images.is_empty() {
                            self.push(&gallery::widget(images.into_iter().map(Into::into).collect()));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn rerender(&self) {
        self.find_reset();
        // Move the buffer out instead of cloning it: a long session can hold
        // tens of thousands of messages, and the clone was a full copy.
        let messages = std::mem::take(&mut *self.messages.borrow_mut());
        if messages.is_empty() && self.inner.borrow().streams.is_empty() {
            *self.messages.borrow_mut() = messages;
            return;
        }
        let live_think: Option<String> = {
            let inner = self.inner.borrow();
            inner
                .thinking
                .as_ref()
                .map(|row| row.text.borrow().clone())
                .filter(|text| !text.trim().is_empty())
        };
        let partial: Vec<(i64, String)> = {
            let inner = self.inner.borrow();
            let mut streams: Vec<(i64, String)> = inner
                .streams
                .iter()
                .map(|(index, stream)| (*index, stream.text.clone()))
                .collect();
            streams.sort_by_key(|(index, _)| *index);
            streams
                .into_iter()
                .filter(|(_, text)| !text.trim().is_empty())
                .collect()
        };

        *self.inner.borrow_mut() = Inner::default();
        self.diff_cards.borrow_mut().clear();
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let start = self.history_start.get().min(messages.len());
        self.history_start.set(start);
        self.more.set_visible(start > 0);
        self.list.prepend(&self.more);
        self.render_messages(&messages[start..]);
        for (index, text) in partial {
            let mut stream = self.new_stream();
            stream.label.set_text(&text);
            stream.text = text;
            self.inner.borrow_mut().streams.insert(index, stream);
        }
        if let Some(text) = live_think {
            if !text.trim().is_empty() {
                let row = ThinkingRow::new("medium", self.width.get());
                row.set_chat_mode(self.chat_mode.get());
                row.set_text(&text);
                row.show_running();
                scroll_thinking_to_end(&row.body);
                self.push_stamped(&row.root);
                self.inner.borrow_mut().thinking = Some(row);
            }
        }
        self.empty
            .set_visible(messages.is_empty() && self.inner.borrow().streams.is_empty());
        *self.messages.borrow_mut() = messages;
        self.scroll_to_bottom();
    }

    fn append_assistant(&self, text: &str) {
        let (text, clarify) = if self.show_clarify.get() && self.on_clarify.borrow().is_some() {
            clarify::extract(text)
        } else {
            (text.to_string(), None)
        };
        if !text.trim().is_empty() {
            self.push_stamped(&self.assistant_body(&text));
        }
        if let Some(clarify) = clarify {
            if let Some(answer) = self.on_clarify.borrow().as_ref().cloned() {
                self.push_stamped(&clarify_card(&clarify, answer));
            }
        }
    }

    fn render_assistant_text(&self, wrapper: &gtk::Box, text: &str) {
        let parts = if self.show_ai_images.get() { gallery::parts(text) }
            else { vec![gallery::Part::Text(text)] };
        for part in parts {
            match part {
                gallery::Part::Text(text) => {
                    for widget in markdown::render(text) { wrapper.append(&widget); }
                }
                gallery::Part::Images(images) => wrapper.append(&gallery::widget(images)),
            }
        }
    }

    fn assistant_body(&self, text: &str) -> gtk::Overlay {
        let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 8);
        wrapper.set_halign(gtk::Align::Fill);
        wrapper.add_css_class("assistant-msg");
        self.wire_assistant_right_click(&wrapper);
        self.render_assistant_text(&wrapper, text);
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&wrapper));
        let actions = message_actions(text);
        actions.set_halign(gtk::Align::End);
        actions.set_valign(gtk::Align::Start);
        overlay.add_overlay(&actions);

        let motion = gtk::EventControllerMotion::new();
        {
            let actions = actions.clone();
            motion.connect_enter(move |_, _, _| actions.set_visible(true));
        }
        {
            let actions = actions.clone();
            motion.connect_leave(move |_| actions.set_visible(false));
        }
        overlay.add_controller(motion);

        overlay
    }
}

fn clarify_card(clarify: &Clarify, on_answer: Rc<dyn Fn(String)>) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    card.add_css_class("clarify-card");
    card.set_halign(gtk::Align::Fill);

    let icon = icons::icon("message", Tone::Accent);
    icon.set_pixel_size(16);
    let heading = gtk::Label::new(Some("PI HAS A QUESTION"));
    heading.add_css_class("clarify-heading");
    heading.set_xalign(0.0);
    heading.set_hexpand(true);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    head.append(&icon);
    head.append(&heading);
    card.append(&head);

    let question = gtk::Label::new(Some(&clarify.question));
    question.add_css_class("clarify-question");
    question.set_xalign(0.0);
    question.set_wrap(true);
    question.set_selectable(true);
    question.set_max_width_chars(64);
    card.append(&question);

    let answered = Rc::new(std::cell::Cell::new(false));
    let finish: Rc<dyn Fn(String)> = Rc::new({
        let on_answer = on_answer.clone();
        let answered = answered.clone();
        let card = card.clone();
        let heading = heading.clone();
        move |answer: String| {
            if answered.replace(true) {
                return;
            }
            let answer = answer.trim().to_string();
            if answer.is_empty() {
                answered.set(false);
                return;
            }
            heading.set_text(&format!("ANSWERED · {answer}"));
            card.set_sensitive(false);
            on_answer(answer);
        }
    });

    let options = gtk::Box::new(
        if clarify.options.len() == 2 {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        },
        6,
    );
    options.add_css_class("clarify-options");

    let toggles: Rc<RefCell<Vec<(String, gtk::ToggleButton)>>> =
        Rc::new(RefCell::new(Vec::new()));
    for option in &clarify.options {
        if clarify.multiselect {
            let button = gtk::ToggleButton::with_label(option);
            button.add_css_class("clarify-option");
            button.set_halign(gtk::Align::Start);
            toggles
                .borrow_mut()
                .push((option.clone(), button.clone()));
            options.append(&button);
        } else {
            let button = gtk::Button::with_label(option);
            button.add_css_class("clarify-option");
            button.set_hexpand(true);
            let finish = finish.clone();
            let option = option.clone();
            button.connect_clicked(move |_| finish(option.clone()));
            options.append(&button);
        }
    }
    card.append(&options);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("clarify-answer");
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("or type an answer..."));
    entry.set_hexpand(true);
    row.append(&entry);

    let send = gtk::Button::with_label("send");
    send.add_css_class("clarify-send");
    row.append(&send);
    card.append(&row);

    let submit: Rc<dyn Fn()> = Rc::new({
        let entry = entry.clone();
        let toggles = toggles.clone();
        let finish = finish.clone();
        move || {
            let typed = entry.text().trim().to_string();
            if !typed.is_empty() {
                finish(typed);
                return;
            }
            let picked: Vec<String> = toggles
                .borrow()
                .iter()
                .filter(|(_, button)| button.is_active())
                .map(|(label, _)| label.clone())
                .collect();
            if !picked.is_empty() {
                finish(picked.join(", "));
            }
        }
    });
    {
        let submit = submit.clone();
        send.connect_clicked(move |_| submit());
    }
    {
        let submit = submit.clone();
        entry.connect_activate(move |_| submit());
    }
    if clarify.multiselect {
        let send = gtk::Button::with_label("send selected");
        send.add_css_class("clarify-send");
        send.set_halign(gtk::Align::End);
        let submit = submit.clone();
        send.connect_clicked(move |_| submit());
        card.append(&send);
    }

    card
}

fn message_actions(text: &str) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bar.add_css_class("msg-actions");
    bar.set_visible(std::env::var("PI_DESKTOP_FORCE_ACTIONS").is_ok());

    let copy = gtk::Button::new();
    copy.add_css_class("msg-action");
    copy.set_tooltip_text(Some("copy"));
    copy.set_child(Some(&crate::icons::icon("copy", crate::icons::Tone::Muted)));
    let payload = text.to_string();
    copy.connect_clicked(move |_| {
        if let Some(display) = gtk::gdk::Display::default() {
            display.clipboard().set_text(&payload);
        }
    });
    bar.append(&copy);
    bar
}

fn user_block(text: &str, mark: Option<&str>, width: i32, images: &[ImageBlock]) -> gtk::Box {
    user_block_full(text, mark, width, images, &[])
}

fn user_block_full(
    text: &str,
    mark: Option<&str>,
    width: i32,
    images: &[ImageBlock],
    files: &[FileBlock],
) -> gtk::Box {
    let block = gtk::Box::new(gtk::Orientation::Vertical, 0);
    block.set_halign(gtk::Align::End);
    block.add_css_class("user-msg");

    if let Some(mark) = mark {
        let badge = gtk::Label::new(Some(mark));
        badge.add_css_class("user-mark");
        if mark != "STEER" {
            badge.add_css_class("queue");
        }
        badge.set_xalign(0.0);
        badge.set_halign(gtk::Align::Start);
        badge.set_margin_bottom(4);
        block.append(&badge);
    }

    if !text.trim().is_empty() {
        let label = gtk::Label::new(None);
        label.set_text(text);
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_xalign(0.0);
        label.set_selectable(true);
        label.set_max_width_chars(width);
        block.append(&label);
    }

    for image in images {
        if let Some(widget) = thumb::from_base64(&image.data, 220, "user-image") {
            widget.set_tooltip_text(Some(&image.mime));
            block.append(&widget);
        }
    }

    for file in files {
        block.append(&file_card(file));
    }

    block
}

fn file_card(file: &FileBlock) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    card.add_css_class("user-file");
    card.set_halign(gtk::Align::Start);
    card.set_tooltip_text(Some(&file.path));

    let icon = icons::icon("file", Tone::Muted);
    icon.set_pixel_size(22);
    icon.set_valign(gtk::Align::Center);
    card.append(&icon);

    let info = gtk::Box::new(gtk::Orientation::Vertical, 2);
    info.set_valign(gtk::Align::Center);
    let name = gtk::Label::new(Some(&file.name));
    name.add_css_class("user-file-name");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    name.set_max_width_chars(26);
    let meta = gtk::Label::new(Some(&format_size_label(file.bytes)));
    meta.add_css_class("user-file-meta");
    meta.set_xalign(0.0);
    info.append(&name);
    info.append(&meta);
    card.append(&info);
    card
}

fn format_size_label(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} kB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn user_message_with_files(
    text: &str,
    mark: Option<&str>,
    images: &[ImageBlock],
    files: &[FileBlock],
) -> Value {
    let mut message = user_message(text, mark, images);
    if !files.is_empty() {
        if let Some(content) = message.get_mut("content").and_then(Value::as_array_mut) {
            for file in files {
                content.push(json!({
                    "type": "file",
                    "name": file.name,
                    "path": file.path,
                    "bytes": file.bytes,
                }));
            }
        }
    }
    message
}

fn file_blocks_from_message(message: &Value) -> Vec<FileBlock> {
    let Some(Value::Array(blocks)) = message.get("content") else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("file"))
        .filter_map(|block| {
            Some(FileBlock {
                name: block.get("name").and_then(Value::as_str)?.to_string(),
                path: block.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                bytes: block.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize,
            })
        })
        .collect()
}

fn user_message(text: &str, mark: Option<&str>, images: &[ImageBlock]) -> Value {
    let mut content = Vec::new();
    if !text.is_empty() {
        content.push(json!({"type": "text", "text": text}));
    }
    for image in images {
        content.push(json!({
            "type": "image",
            "data": image.data,
            "mimeType": image.mime,
        }));
    }
    let mut message = json!({"role": "user", "content": content});
    if let Some(mark) = mark {
        message["mark"] = json!(mark);
    }
    message
}

fn same_user_content(left: &Value, right: &Value) -> bool {
    message_text(left).trim() == message_text(right).trim()
        && images::blocks_from_message(left) == images::blocks_from_message(right)
}

enum HistBlock {
    Text(String),
    Thinking(String),
    Images(Vec<gallery::Source>),
}

fn assistant_blocks(message: &Value, show_images: bool) -> Vec<(usize, HistBlock)> {
    let Some(Value::Array(blocks)) = message.get("content") else {
        return message.get("content").and_then(Value::as_str)
            .map(|text| vec![(0, HistBlock::Text(text.into()))]).unwrap_or_default();
    };
    let mut output = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let item = match block.get("type").and_then(Value::as_str) {
            Some("text") => block.get("text").and_then(Value::as_str)
                .map(|text| HistBlock::Text(text.into())),
            Some("thinking") => block.get("thinking").and_then(Value::as_str)
                .map(|text| HistBlock::Thinking(text.into())),
            Some("image") if show_images => {
                let Some(image) = images::image_from_block(block) else { continue };
                if let Some((_, HistBlock::Images(group))) = output.last_mut() {
                    group.push(image.into());
                    continue;
                }
                Some(HistBlock::Images(vec![image.into()]))
            }
            _ => None,
        };
        if let Some(item) = item { output.push((index, item)); }
    }
    output
}

fn tool_images(message: &Value) -> Vec<ImageBlock> {
    message.get("content").and_then(Value::as_array).into_iter().flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(images::image_from_block).collect()
}

fn message_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

const MAX_TOOL_OUTPUT: usize = 20_000;

fn truncate_on_char_boundary(mut text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut cut = max;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    text
}

pub(crate) fn text_of_result(result: &Value) -> String {
    let mut out = String::new();
    match result.get("content") {
        Some(Value::Array(blocks)) => {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        out.push_str(text);
                    }
                }
            }
        }
        Some(Value::String(text)) => out.push_str(text),
        _ => {
            if let Some(text) = result.get("output").and_then(Value::as_str) {
                out.push_str(text);
            } else if let Some(text) = result.as_str() {
                out.push_str(text);
            }
        }
    }
    if out.len() > MAX_TOOL_OUTPUT {
        out = truncate_on_char_boundary(out, MAX_TOOL_OUTPUT);
        out.push_str("\n... (output truncated into IU)");
    }
    out
}

fn tool_result_name(message: &Value) -> String {
    for key in ["tool", "toolName", "name"] {
        if let Some(name) = message.get(key).and_then(Value::as_str) {
            if !name.trim().is_empty() {
                return name.to_string();
            }
        }
    }
    if let Some(id) = message.get("toolCallId").and_then(Value::as_str) {
        if !id.trim().is_empty() {
            return id.to_string();
        }
    }
    "tool".to_string()
}

fn tool_result_text(message: &Value) -> String {
    text_of_result(message)
}

fn tool_result_is_error(message: &Value) -> bool {
    message
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}


const DIFF_COLLAPSED_LINES: usize = 8;
/// A single generated patch can contain tens of thousands of lines. Building a
/// widget per line froze the UI and ballooned memory; render a bounded prefix.
pub const MAX_DIFF_RENDER_LINES: usize = 2000;

struct DiffState {
    rows: Vec<gtk::Widget>,
    button: gtk::Button,
    chevron: gtk::Image,
    anchor: gtk::Widget,
    expanded: Cell<bool>,
}

impl DiffState {
    fn apply(&self, expanded: bool) {
        self.expanded.set(expanded);
        for (index, row) in self.rows.iter().enumerate() {
            row.set_visible(expanded || index < DIFF_COLLAPSED_LINES);
        }
        icons::set_icon(
            &self.chevron,
            if expanded { "chevron-down" } else { "chevron-right" },
            Tone::Muted,
        );
    }
}

#[derive(Clone)]
struct ToolRow {
    card: gtk::Box,
    output: gtk::Label,
    meta: gtk::Label,
    title: gtk::Label,
    adds: gtk::Label,
    dels: gtk::Label,
    status: gtk::Label,
    status_icon: gtk::Image,
    running: gtk::Box,
    head_button: gtk::Button,
    chevron: gtk::Image,
    file_icon: gtk::Image,
    diff_body: gtk::Box,
    diff_state: Rc<RefCell<Option<Rc<DiffState>>>>,
    name: String,
    text: RefCell<String>,
    rendered: Cell<usize>,
    expanded: Rc<Cell<bool>>,
    chat_mode: Rc<Cell<bool>>,
    expand_cards: Rc<Cell<bool>>,
}

impl ToolRow {
    fn new(
        name: &str,
        args: &Value,
        width: i32,
        expand_cards: Rc<Cell<bool>>,
    ) -> Self {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("tool-card");
        card.set_halign(gtk::Align::Fill);

        let chevron = icons::icon("chevron-down", Tone::Muted);
        chevron.add_css_class("tool-chevron");

        let file_icon = icons::icon(tool_icon(name), Tone::Muted);
        file_icon.add_css_class("tool-file-icon");
        file_icon.set_visible(true);

        let title = gtk::Label::new(None);
        title.add_css_class("tool-title");
        title.set_text(name);
        title.set_xalign(0.0);

        let meta = gtk::Label::new(None);
        meta.add_css_class("tool-meta");
        meta.set_xalign(0.0);
        meta.set_hexpand(true);
        meta.set_ellipsize(gtk::pango::EllipsizeMode::End);
        meta.set_text(&args_preview(args));

        let adds = gtk::Label::new(None);
        adds.add_css_class("tool-adds");
        adds.set_visible(false);
        let dels = gtk::Label::new(None);
        dels.add_css_class("tool-dels");
        dels.set_visible(false);

        let status = gtk::Label::new(None);
        status.add_css_class("tool-status");
        status.set_xalign(1.0);

        let status_icon = icons::icon("check", Tone::Accent);
        status_icon.add_css_class("tool-status-icon");
        status_icon.set_visible(false);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let running = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        running.add_css_class("tool-running");
        for index in 0..3 {
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("tool-running-dot");
            dot.add_css_class(&format!("dot-{index}"));
            running.append(&dot);
        }
        running.set_valign(gtk::Align::Center);
        header.append(&running);
        header.append(&chevron);
        header.append(&file_icon);
        header.append(&title);
        header.append(&meta);
        header.append(&adds);
        header.append(&dels);
        header.append(&status_icon);
        header.append(&status);

        let head_button = gtk::Button::new();
        head_button.add_css_class("tool-head");
        head_button.set_child(Some(&header));

        let output = gtk::Label::new(None);
        output.add_css_class("tool-output");
        output.set_xalign(0.0);
        output.set_wrap(true);
        output.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        output.set_selectable(true);
        output.set_max_width_chars(width);

        let diff_body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        diff_body.add_css_class("diff-body");
        diff_body.set_visible(false);

        card.append(&head_button);
        card.append(&output);
        card.append(&diff_body);

        let expanded = Rc::new(Cell::new(false));
        let expanded_c = expanded.clone();
        let chat_mode = Rc::new(Cell::new(false));
        let chat_mode_c = chat_mode.clone();
        let diff_body_c = diff_body.clone();

        let diff_state: Rc<RefCell<Option<Rc<DiffState>>>> = Rc::new(RefCell::new(None));
        let chevron_c = chevron.clone();
        let output_c = output.clone();
        let diff_state_c = diff_state.clone();
        head_button.connect_clicked(move |_| {
            if let Some(state) = diff_state_c.borrow().as_ref() {
                let next = !state.expanded.get();
                state.apply(next);
                if chat_mode_c.get() {
                    diff_body_c.set_visible(next);
                }
                return;
            }
            let next = !expanded_c.get();
            expanded_c.set(next);
            icons::set_icon(
                &chevron_c,
                if next { "chevron-down" } else { "chevron-right" },
                Tone::Muted,
            );
            output_c.set_visible(next);
        });

        let row = Self {
            card,
            output,
            meta,
            title,
            adds,
            dels,
            status,
            status_icon,
            running,
            head_button,
            chevron,
            file_icon,
            diff_body,
            diff_state,
            name: name.to_string(),
            text: RefCell::new(String::new()),
            rendered: Cell::new(0),
            expanded,
            chat_mode,
            expand_cards,
        };
        row.apply_default(row.expand_cards.get());
        row
    }

    fn apply_expanded(&self, next: bool) {
        self.expanded.set(next);
        icons::set_icon(
            &self.chevron,
            if next { "chevron-down" } else { "chevron-right" },
            Tone::Muted,
        );
        if let Some(state) = self.diff_state.borrow().as_ref() {
            state.apply(next);
            return;
        }
        self.diff_body.set_visible(false);
        self.output.set_visible(next);
    }

    fn set_chat_mode(&self, chat: bool) {
        self.chat_mode.set(chat);
        self.card.remove_css_class("tool-compact");
        if chat {
            self.card.add_css_class("tool-compact");
        }
        self.apply_default(self.expand_cards.get());
    }

    fn apply_default(&self, expanded: bool) {
        if self.card.has_css_class("error") {
            self.apply_expanded(true);
            self.diff_body
                .set_visible(self.diff_state.borrow().is_some());
            return;
        }
        self.apply_expanded(expanded);
        if self.chat_mode.get() && !expanded {
            self.diff_body.set_visible(false);
        } else {
            self.diff_body
                .set_visible(self.diff_state.borrow().is_some());
        }
    }

    fn from_history(message: &Value, width: i32, expand_cards: Rc<Cell<bool>>) -> Self {
        let row = Self::new(
            &tool_result_name(message),
            &Value::Null,
            width,
            expand_cards,
        );
        let text = tool_result_text(message);
        if !text.is_empty() {
            row.set_output(&text);
        }
        if let Some(patch) = message
            .get("details")
            .and_then(|details| details.get("patch"))
            .and_then(Value::as_str)
        {
            row.set_diff(&diff::parse(patch));
        }
        row.set_state(if tool_result_is_error(message) {
            "error"
        } else {
            "success"
        });
        row
    }

    fn set_diff(&self, diff: &diff::Diff) -> bool {
        if diff.is_empty() {
            return false;
        }

        while let Some(child) = self.diff_body.first_child() {
            self.diff_body.remove(&child);
        }
        let rows = append_diff_rows(&self.diff_body, diff, true);
        let first_path = diff.files[0].path.clone();

        let file = &diff.files[0];
        self.file_icon.set_visible(true);
        self.title.set_text(file.name());
        self.title.set_tooltip_text(Some(&first_path));
        self.meta.set_text("");

        let adds = diff.adds();
        if adds > 0 {
            self.adds.set_text(&format!("+{adds}"));
            self.adds.set_visible(true);
        } else {
            self.adds.set_visible(false);
        }
        let dels = diff.dels();
        if dels > 0 {
            self.dels.set_text(&format!("-{dels}"));
            self.dels.set_visible(true);
        } else {
            self.dels.set_visible(false);
        }

        let state = Rc::new(DiffState {
            rows,
            button: self.head_button.clone(),
            chevron: self.chevron.clone(),
            anchor: self.diff_body.clone().upcast(),
            expanded: Cell::new(false),
        });
        state.apply(self.expand_cards.get() && state.rows.len() > DIFF_COLLAPSED_LINES);
        *self.diff_state.borrow_mut() = Some(state);

        self.diff_body.set_visible(true);
        self.output.set_visible(false);
        true
    }

    fn diff_state(&self) -> Option<Rc<DiffState>> {
        self.diff_state.borrow().clone()
    }

    fn set_state(&self, state: &str) {
        for class in ["pending", "success", "error", "ok"] {
            self.card.remove_css_class(class);
            self.status.remove_css_class(class);
        }
        self.card.add_css_class(state);
        let (label, class) = match state {
            "success" => ("ok", "ok"),
            "error" => ("error", "error"),
            _ => ("", "pending"),
        };
        match state {
            "success" => {
                icons::set_icon(&self.status_icon, "check", Tone::Accent);
                self.status_icon.set_visible(true);
            }
            "error" => {
                icons::set_icon(&self.status_icon, "cross", Tone::Accent);
                self.status_icon.set_visible(true);
            }
            _ => {
                self.status_icon.set_visible(false);
            }
        }
        self.status.add_css_class(class);
        self.running.set_visible(state == "pending");
        self.status.set_text(label);
        if state == "error" {
            self.apply_expanded(true);
        }
    }

    fn set_output(&self, text: &str) {
        *self.text.borrow_mut() = text.to_string();
        self.rendered.set(text.len());
        self.output.set_text(&tool_display(text));
    }

    fn append_output(&self, delta: &str) {
        let mut text = self.text.borrow_mut();
        text.push_str(delta);
        if text.len() > TOOL_STORE_CHARS * 2 {
            let mut keep_from = text.len() - TOOL_STORE_CHARS;
            while !text.is_char_boundary(keep_from) { keep_from += 1; }
            text.drain(..keep_from);
            self.rendered.set(0);
        }
        if text.len().saturating_sub(self.rendered.get()) >= TOOL_RENDER_STEP
            || delta.contains('\n')
        {
            self.rendered.set(text.len());
            self.output.set_text(&tool_display(&text));
        }
    }

    fn output_text(&self) -> String {
        self.text.borrow().clone()
    }

    fn set_meta(&self, text: &str) {
        self.meta.set_text(text);
    }
}

pub fn append_diff_rows(body: &gtk::Box, diff: &diff::Diff, ellipsize: bool) -> Vec<gtk::Widget> {
    let mut rows = Vec::new();
    for file in &diff.files {
        let mut budget = MAX_DIFF_RENDER_LINES;
        let total: usize = file.hunks.iter().map(|hunk| hunk.lines.len() + 1).sum();
        for hunk in &file.hunks {
            let header = diff::Line { kind: diff::LineKind::Meta, old_no: None, new_no: None, text: hunk.header.clone() };
            let split = hunk.lines.iter().take_while(|line| line.kind == diff::LineKind::Meta).count();
            for line in hunk.lines[..split].iter().chain(std::iter::once(&header)).chain(hunk.lines[split..].iter()) {
                if budget == 0 { break; }
                let row = diff_line_widget(line, ellipsize);
                body.append(&row);
                rows.push(row.upcast());
                budget -= 1;
            }
            if budget == 0 { break; }
        }
        if total > MAX_DIFF_RENDER_LINES {
            let note = gtk::Label::new(Some("Diff truncated in the interface (2,000 lines per file)"));
            note.add_css_class("diff-truncated");
            note.set_xalign(0.0);
            body.append(&note);
            rows.push(note.upcast());
        }
    }
    rows
}

fn diff_line_widget(line: &diff::Line, ellipsize: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("diff-line");
    match line.kind {
        diff::LineKind::Add => row.add_css_class("add"),
        diff::LineKind::Del => row.add_css_class("del"),
        diff::LineKind::Meta => row.add_css_class("meta"),
        diff::LineKind::Context => row.add_css_class("context"),
    }

    if line.kind != diff::LineKind::Meta {
        row.append(&diff_number(line.old_no));
        row.append(&diff_number(line.new_no));
    }

    let text = gtk::Label::new(Some(&line.text));
    text.add_css_class("diff-text");
    text.set_xalign(0.0);
    text.set_halign(gtk::Align::Fill);
    text.set_hexpand(true);
    text.set_selectable(true);
    if ellipsize { text.set_ellipsize(gtk::pango::EllipsizeMode::End); }
    row.append(&text);
    row
}

fn diff_number(number: Option<u32>) -> gtk::Label {
    let text = number.map(|value| value.to_string()).unwrap_or_default();
    let label = gtk::Label::new(Some(&text));
    label.add_css_class("diff-no");
    label.set_width_chars(4);
    label.set_xalign(1.0);
    label.set_halign(gtk::Align::Start);
    label
}

fn tool_icon(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    if name.starts_with("mcp") || name.contains("__") { return "plug"; }
    match name.as_str() {
        "read" => "file",
        "edit" | "patch" | "apply_patch" => "pencil",
        "write" => "file-plus",
        "bash" | "shell" => "terminal",
        "grep" | "find" | "glob" | "search" => "search",
        "web_search" | "websearch" | "fetch" | "webfetch" => "globe",
        "thinking" => "brain",
        "subagent" | "agent" | "task" => "robot",
        "todo" | "todowrite" | "todoread" => "list",
        _ => "plug",
    }
}

fn args_preview(args: &Value) -> String {
    let Some(map) = args.as_object() else {
        return String::new();
    };
    let keys = [
        "command", "path", "pattern", "query", "url", "file", "description", "prompt",
    ];
    for key in keys {
        if let Some(value) = map.get(key).and_then(Value::as_str) {
            return truncate_line(value);
        }
    }
    if let Some((key, value)) = map.iter().next() {
        let rendered = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        return truncate_line(&format!("{key}: {rendered}"));
    }
    String::new()
}

fn truncate_line(text: &str) -> String {
    let single = text.lines().next().unwrap_or("");
    if single.chars().count() > 64 {
        let mut out: String = single.chars().take(64).collect();
        out.push('…');
        out
    } else {
        single.to_string()
    }
}

fn jump(adj: &gtk::Adjustment, guard: &Cell<bool>) {
    guard.set(true);
    adj.set_value((adj.upper() - adj.page_size()).max(0.0));
    guard.set(false);
}


const THINK_LINES: i32 = 4;
const THINK_LINE_HEIGHT: i32 = 18;
const THINK_MAX_HEIGHT: i32 = THINK_LINES * THINK_LINE_HEIGHT;

const THINK_RENDER_MS: u64 = 90;
const THINK_TAIL_CHARS: usize = 1_200;
const THINK_FULL_CHARS: usize = 40_000;
const THINK_STORE_CHARS: usize = 400_000;
const THINK_EXPANDED_HEIGHT: i32 = 360;

const TOOL_RENDER_STEP: usize = 800;
const TOOL_DISPLAY_CHARS: usize = 60_000;
const TOOL_STORE_CHARS: usize = 400_000;

fn tool_display(text: &str) -> String {
    let count = text.chars().count();
    if count <= TOOL_DISPLAY_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(TOOL_DISPLAY_CHARS / 2).collect();
    let tail: String = text
        .chars()
        .rev()
        .take(TOOL_DISPLAY_CHARS / 2)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!(
        "{head}\n… [{} characters hidden in display] …\n{tail}",
        count - TOOL_DISPLAY_CHARS
    )
}

fn think_tail(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let start = text
        .char_indices()
        .rev()
        .nth(max)
        .map(|(index, _)| index)
        .unwrap_or(0);
    format!("…{}", &text[start..])
}

fn think_clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let end = text
        .char_indices()
        .nth(max)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    format!("{}…\n[thinking truncated in display]", &text[..end])
}

fn thinking_height(expanded: bool) -> i32 {
    if expanded {
        THINK_EXPANDED_HEIGHT
    } else {
        THINK_MAX_HEIGHT
    }
}

fn size_thinking_viewport(body: &gtk::ScrolledWindow, content: &gtk::Label, expanded: bool) {
    let available = body.root().and_then(|root| root.downcast::<gtk::Window>().ok())
        .map_or(THINK_EXPANDED_HEIGHT, |window| (window.height() * 3 / 5).max(THINK_MAX_HEIGHT));
    let cap = if expanded { available.min(THINK_EXPANDED_HEIGHT) } else { THINK_MAX_HEIGHT };
    // A maximum alone can still be squeezed to the folded height by an outer
    // scroller. Reserve measured content, never empty space for a short thought.
    body.set_min_content_height(0);
    body.set_max_content_height(cap);
    if expanded {
        let context = body.style_context();
        let padding = context.padding();
        let border = context.border();
        let width = body.parent().map_or(body.width(), |parent| parent.width())
            - i32::from(padding.left() + padding.right() + border.left() + border.right());
        let minimum = content.measure(gtk::Orientation::Horizontal, -1).0;
        let natural = content.measure(gtk::Orientation::Vertical, width.max(minimum).max(1)).1;
        body.set_min_content_height(natural.min(cap));
    }
}

fn apply_thinking_state(
    expanded: &Rc<Cell<bool>>,
    chat_mode: &Cell<bool>,
    chevron: &gtk::Image,
    body: &gtk::ScrolledWindow,
    content: &gtk::Label,
    text: &Rc<RefCell<String>>,
    shown: &Cell<usize>,
    next: bool,
) {
    expanded.set(next);
    icons::set_icon(
        chevron,
        if next { "chevron-down" } else { "chevron-right" },
        Tone::Muted,
    );
    body.set_visible(!chat_mode.get() || next);
    let borrowed = text.borrow();
    let borrowed = &borrowed[..shown.get().min(borrowed.len())];
    let display = if next {
        think_clip(borrowed, THINK_FULL_CHARS)
    } else {
        think_tail(borrowed, THINK_TAIL_CHARS)
    };
    content.set_text(&display);
    size_thinking_viewport(body, content, next);
    if let Some(root) = body.parent() {
        if let Some(header) = root.first_child() {
            header.update_state(&[gtk::accessible::State::Expanded(Some(next))]);
            header.set_tooltip_text(Some(if next { "Collapse thought" } else { "Expand thought" }));
        }
        root.queue_resize();
    }
}

fn wire_thought_body_click(
    body: &gtk::ScrolledWindow,
    content: &gtk::Label,
    generation: Rc<Cell<u64>>,
    toggle: Rc<dyn Fn()>,
) {
    use gtk::gdk::EventType;
    // Observe raw events without claiming the label's selection/drag gestures.
    let events = gtk::EventControllerLegacy::new();
    events.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak_body = body.downgrade();
    let weak_content = content.downgrade();
    let pressed = Cell::new(None::<(f64, f64, bool)>);
    let last_press = Cell::new(None::<(u32, f64, f64)>);
    events.connect_event(move |_, event| {
        let settings = gtk::Settings::default();
        let delay = settings.as_ref().map_or(0, |s| s.gtk_double_click_time().max(0) as u64);
        let threshold = settings.as_ref().map_or(0.0, |s| f64::from(s.gtk_dnd_drag_threshold()));
        let distance = settings.as_ref().map_or(0.0, |s| f64::from(s.gtk_double_click_distance()));
        let primary = event.downcast_ref::<gtk::gdk::ButtonEvent>()
            .is_none_or(|button| button.button() == gtk::gdk::BUTTON_PRIMARY);
        if matches!(event.event_type(), EventType::TouchCancel | EventType::Scroll) {
            pressed.set(None);
            generation.set(generation.get().wrapping_add(1));
            return glib::Propagation::Proceed;
        }
        if let Some((x, y)) = event.position() {
            match event.event_type() {
                EventType::ButtonPress | EventType::TouchBegin => {
                    generation.set(generation.get().wrapping_add(1));
                    let multiple = last_press.get().is_some_and(|(time, px, py)|
                        u64::from(event.time().wrapping_sub(time)) <= delay
                            && (px - x).abs() <= distance && (py - y).abs() <= distance);
                    last_press.set(Some((event.time(), x, y)));
                    pressed.set(primary.then_some((x, y, !multiple)));
                }
                EventType::MotionNotify | EventType::TouchUpdate => {
                    if pressed.get().is_some_and(|(px, py, _)| (px - x).abs() > threshold || (py - y).abs() > threshold) {
                        pressed.set(None);
                        last_press.set(None);
                    }
                }
                EventType::ButtonRelease | EventType::TouchEnd if primary => {
                    if let Some((px, py, true)) = pressed.take() {
                        if (px - x).abs() <= threshold && (py - y).abs() <= threshold {
                            if let Some(body) = weak_body.upgrade() {
                                let scrollbar = body.root().and_then(|root| root.downcast::<gtk::Window>().ok())
                                    .and_then(|window| body.compute_bounds(&window))
                                    .and_then(|rect| body.pick(x - f64::from(rect.x()), y - f64::from(rect.y()), gtk::PickFlags::DEFAULT))
                                    .is_some_and(|hit| hit.is::<gtk::Scrollbar>()
                                        || hit.ancestor(gtk::Scrollbar::static_type()).is_some());
                                if !scrollbar {
                                    let ticket = generation.get();
                                    let generation = generation.clone();
                                    let toggle = toggle.clone();
                                    let weak_body = weak_body.clone();
                                    let weak_content = weak_content.clone();
                                    // Wait out double/triple clicks: selecting a word or
                                    // dragging text must never collapse the card.
                                    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                                        if generation.get() == ticket
                                            && weak_body.upgrade().is_some_and(|body| body.is_mapped())
                                            && weak_content.upgrade().is_some_and(|content| content.selection_bounds().is_none()) {
                                            toggle();
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        glib::Propagation::Proceed
    });
    body.add_controller(events);
}

#[derive(Clone)]
struct ThinkingRow {
    root: gtk::Box,
    title: gtk::Label,
    chevron: gtk::Image,
    body: gtk::ScrolledWindow,
    content: gtk::Label,
    text: Rc<RefCell<String>>,
    expanded: Rc<Cell<bool>>,
    render_scheduled: Rc<Cell<bool>>,
    chat_mode: Rc<Cell<bool>>,
    smooth: Rc<Cell<bool>>,
    shown: Rc<Cell<usize>>,
    updated: Rc<Cell<std::time::Instant>>,
    pacer: Rc<RefCell<crate::streaming::Pacer>>,
    done: Rc<Cell<bool>>,
    subject: Rc<RefCell<Option<String>>>,
    follow: Rc<Cell<bool>>,
}

impl ThinkingRow {
    fn new(level: &str, width: i32) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);

        let chevron = icons::icon("chevron-right", Tone::Muted);
        chevron.add_css_class("tool-chevron");

        let title = gtk::Label::new(Some("Working..."));
        title.add_css_class("thinking-title");
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_hexpand(true);
        set_thinking_level(&title, level);

        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        head.append(&chevron);
        head.append(&icons::icon("brain", Tone::Muted));
        head.append(&title);

        let head_button = gtk::Button::new();
        head_button.add_css_class("thinking-head");
        head_button.set_halign(gtk::Align::Fill);
        head_button.set_tooltip_text(Some("Expand thought"));
        head_button.update_state(&[gtk::accessible::State::Expanded(Some(false))]);
        head_button.set_cursor_from_name(Some("pointer"));
        head.set_hexpand(true);
        head_button.set_child(Some(&head));

        let content = gtk::Label::new(None);
        content.add_css_class("thinking-text");
        content.set_xalign(0.0);
        content.set_yalign(0.0);
        content.set_valign(gtk::Align::Start);
        content.set_wrap(true);
        content.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        content.set_selectable(true);
        content.set_max_width_chars(width);
        content.set_hexpand(true);

        let body = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .max_content_height(thinking_height(false))
            .build();
        body.add_css_class("thinking-body");
        body.set_hexpand(true);
        body.set_valign(gtk::Align::Start);
        body.set_child(Some(&content));

        root.append(&head_button);
        root.append(&body);

        let expanded = Rc::new(Cell::new(false));
        let chat_mode = Rc::new(Cell::new(false));
        let text = Rc::new(RefCell::new(String::new()));
        let render_scheduled = Rc::new(Cell::new(false));
        let shown = Rc::new(Cell::new(0));
        let follow = Rc::new(Cell::new(true));
        let follow_c = follow.clone();
        let weak_body = body.downgrade();
        body.vadjustment().connect_changed(move |_| {
            if follow_c.get() {
                if let Some(body) = weak_body.upgrade() { scroll_thinking_to_end(&body); }
            }
        });
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let follow_c = follow.clone();
        let weak_body = body.downgrade();
        wheel.connect_scroll(move |_, _, dy| {
            if dy < 0.0 {
                follow_c.set(false);
                if let Some(body) = weak_body.upgrade() { body.remove_css_class("following-thought"); }
            }
            glib::Propagation::Proceed
        });
        body.add_controller(wheel);
        {
            let expanded_c = expanded.clone();
            let body_c = body.downgrade();
            let chevron_c = chevron.downgrade();
            let content_c = content.downgrade();
            let text_c = text.clone();
            let chat_mode_c = chat_mode.clone();
            let shown_c = shown.clone();
            let generation = Rc::new(Cell::new(0_u64));
            let generation_c = generation.clone();
            let toggle: Rc<dyn Fn()> = Rc::new(move || {
                generation_c.set(generation_c.get().wrapping_add(1));
                let (Some(body), Some(chevron), Some(content)) =
                    (body_c.upgrade(), chevron_c.upgrade(), content_c.upgrade()) else { return; };
                let next = !expanded_c.get();
                apply_thinking_state(
                    &expanded_c,
                    &chat_mode_c,
                    &chevron,
                    &body,
                    &content,
                    &text_c,
                    &shown_c,
                    next,
                );
            });
            let toggle_c = toggle.clone();
            head_button.connect_clicked(move |_| toggle_c());
            wire_thought_body_click(&body, &content, generation, toggle);
        }
        Self {
            root,
            title,
            chevron,
            body,
            content,
            text,
            expanded,
            render_scheduled,
            chat_mode,
            smooth: Rc::new(Cell::new(false)),
            shown,
            updated: Rc::new(Cell::new(std::time::Instant::now())),
            pacer: Rc::new(RefCell::new(crate::streaming::Pacer::default())),
            done: Rc::new(Cell::new(false)),
            subject: Rc::new(RefCell::new(None)),
            follow,
        }
    }

    fn set_expanded(&self, expanded: bool) {
        apply_thinking_state(
            &self.expanded,
            &self.chat_mode,
            &self.chevron,
            &self.body,
            &self.content,
            &self.text,
            &self.shown,
            expanded,
        );
        self.root.queue_resize();
    }

    fn show_running(&self) {
        self.done.set(false);
        self.update_title();
    }

    fn show_done(&self) {
        self.smooth.set(false);
        self.done.set(true);
        self.render_now();
    }

    fn set_chat_mode(&self, chat: bool) {
        self.chat_mode.set(chat);
        self.body.set_visible(!chat || self.expanded.get());
    }

    fn push(&self, delta: &str) {
        self.updated.set(std::time::Instant::now());
        {
            let mut text = self.text.borrow_mut();
            text.push_str(delta);
            if text.len() > THINK_STORE_CHARS * 2 {
                let mut keep_from = text.len() - THINK_STORE_CHARS;
                while !text.is_char_boundary(keep_from) { keep_from += 1; }
                text.drain(..keep_from);
                self.shown.set(0);
            }
        }
        self.schedule_render();
    }

    fn schedule_render(&self) {
        if self.render_scheduled.replace(true) {
            return;
        }
        let row = self.clone();
        let delay = if self.smooth.get() { crate::streaming::FRAME_MS } else { THINK_RENDER_MS };
        glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
            row.render_scheduled.set(false);
            row.render_now();
        });
    }

    fn render_now(&self) {
        let text = self.text.borrow();
        if let Some(subject) = crate::streaming::thought_subject(&text) {
            *self.subject.borrow_mut() = Some(subject);
        }
        self.update_title();
        let end = self.pacer.borrow_mut().reveal_end(&text, self.shown.get().min(text.len()),
            self.updated.get().elapsed(), self.smooth.get());
        self.shown.set(end);
        let pending = end < text.len();
        let text = &text[..end];
        let display = if self.expanded.get() {
            think_clip(&text, THINK_FULL_CHARS)
        } else {
            think_tail(&text, THINK_TAIL_CHARS)
        };
        let follow = self.body.vadjustment();
        let at_end = follow.upper() - follow.page_size() - follow.value() < 24.0;
        self.follow.set(!self.expanded.get() || at_end);
        self.content.set_text(&display);
        size_thinking_viewport(&self.body, &self.content, self.expanded.get());
        if !self.expanded.get() || at_end {
            scroll_thinking_to_end(&self.body);
        }
        if pending { self.schedule_render(); }
    }

    fn set_text(&self, text: &str) {
        self.shown.set(0);
        *self.pacer.borrow_mut() = crate::streaming::Pacer::default();
        *self.text.borrow_mut() = text.to_string();
        self.render_now();
    }

    fn update_title(&self) {
        if let Some(subject) = self.subject.borrow().as_ref() {
            let subject = glib::markup_escape_text(subject);
            self.title.set_markup(&format!("{}<b>{subject}</b>", if self.done.get() { "Thought on " } else { "" }));
        } else {
            self.title.set_text(if self.done.get() { "Thought" } else { "Working..." });
        }
    }
}

fn set_thinking_level(label: &gtk::Label, level: &str) {
    for class in ["off", "minimal", "low", "medium", "high", "xhigh", "max"] {
        label.remove_css_class(class);
    }
    let class = match level {
        "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" => level,
        _ => "medium",
    };
    label.add_css_class(class);
}

fn scroll_thinking_to_end(body: &gtk::ScrolledWindow) {
    if body.has_css_class("following-thought") { return; }
    body.add_css_class("following-thought");
    let weak = body.downgrade();
    let started = std::time::Instant::now();
    body.add_tick_callback(move |_, _| {
        let Some(body) = weak.upgrade() else { return glib::ControlFlow::Break };
        if !body.has_css_class("following-thought") { return glib::ControlFlow::Break; }
        let adjustment = body.vadjustment();
        let bottom = (adjustment.upper() - adjustment.page_size()).max(0.0);
        let distance = bottom - adjustment.value();
        let animate = gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations());
        if !animate || distance.abs() < 0.5 || started.elapsed() > Duration::from_millis(400) {
            adjustment.set_value(bottom);
            body.remove_css_class("following-thought");
            return glib::ControlFlow::Break;
        }
        adjustment.set_value(adjustment.value() + distance * 0.22);
        glib::ControlFlow::Continue
    });
}
