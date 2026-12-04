use gtk::prelude::*;
use adw::prelude::AdwApplicationWindowExt;

const FADE_DURATION: std::time::Duration = std::time::Duration::from_millis(800);

/// Freeze the old pixels, not the widget tree: typing and streaming continue
/// below a non-interactive overlay while the new palette fades in.
pub fn capture() -> Vec<(gtk::Overlay, gtk::Picture)> {
    if !gtk::Settings::default().is_some_and(|settings| settings.is_gtk_enable_animations()) {
        return Vec::new();
    }
    let mut layers = Vec::new();
    let windows = gtk::Window::toplevels();
    for index in 0..windows.n_items() {
        let Some(window) = windows.item(index).and_then(|item| item.downcast::<gtk::Window>().ok()) else { continue };
        if !window.is_mapped() { continue; }
        // Adwaita keeps private layout widgets under GtkWindow::child.
        let content = window.downcast_ref::<adw::ApplicationWindow>()
            .and_then(|window| window.content()).or_else(|| window.child());
        let Some(overlay) = content.and_then(|child| child.downcast::<gtk::Overlay>().ok()) else { continue };
        let mut stale = Vec::new();
        let mut child = overlay.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.has_css_class("theme-fade") { stale.push(widget); }
        }
        let snapshot = gtk::Snapshot::new();
        let paintable = gtk::WidgetPaintable::new(Some(&overlay));
        paintable.snapshot(&snapshot, overlay.width() as f64, overlay.height() as f64);
        let node = snapshot.to_node().or_else(|| {
            let snapshot = gtk::Snapshot::new();
            overlay.parent()?.snapshot_child(&overlay, &snapshot);
            snapshot.to_node()
        });
        let Some(node) = node else { continue };
        let Some(renderer) = window.renderer() else { continue };
        let texture = renderer.render_texture(&node, None);
        for widget in stale { overlay.remove_overlay(&widget); }
        let picture = gtk::Picture::for_paintable(&texture);
        picture.add_css_class("theme-fade");
        picture.set_can_target(false);
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Fill);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        layers.push((overlay, picture));
    }
    layers
}

pub fn fade(layers: Vec<(gtk::Overlay, gtk::Picture)>) {
    for (overlay, picture) in layers {
        overlay.add_overlay(&picture);
        let started = std::time::Instant::now();
        let weak = overlay.downgrade();
        picture.add_tick_callback(move |picture, _| {
            let progress = (started.elapsed().as_secs_f64() / FADE_DURATION.as_secs_f64()).min(1.0);
            picture.set_opacity(1.0 - progress * progress * (3.0 - 2.0 * progress));
            if progress >= 1.0 {
                if let Some(overlay) = weak.upgrade() {
                    // Removing during a frame callback can invalidate the
                    // traversal; defer just the unparenting, not the fade.
                    let picture = picture.clone();
                    glib::idle_add_local_once(move || {
                        if picture.parent().as_ref() == Some(overlay.upcast_ref()) {
                            overlay.remove_overlay(&picture);
                        }
                    });
                }
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
}
