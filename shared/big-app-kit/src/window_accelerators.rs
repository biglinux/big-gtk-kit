// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The window in use, and the accelerators of products that share one process.

use gtk::prelude::*;

/// Call `activated` each time `window` becomes the window in use.
///
/// GTK's `is-active` follows the keyboard, which a window's own popover takes
/// as it opens: the window goes inactive and active again twice for one F10,
/// the keyboard still inside the menu. Those changes are left out. The
/// toplevel's `FOCUSED` state cannot stand in: GDK applies it on the window's
/// next frame, so a window covered by another one does not see it go and come
/// back.
pub fn connect_activated(
    window: &impl IsA<gtk::Window>,
    activated: impl Fn(&gtk::Window) + 'static,
) {
    window.connect_is_active_notify(move |window| {
        let window = window.upcast_ref::<gtk::Window>();
        let in_popover = GtkWindowExt::focus(window)
            .is_some_and(|focus| focus.ancestor(gtk::Popover::static_type()).is_some());
        if window.is_active() && !in_popover {
            activated(window);
        }
    });
}

/// Publish a product's accelerators each time `window` becomes the window in use
/// ([`connect_activated`]), and now unless another window of `app` is in use.
///
/// An accelerator belongs to an action name for the whole application, and the
/// products in a shared host spell several `win.` names alike (`win.preferences`,
/// `win.quit`) with keys of their own. The last product to publish would take the
/// keys of every other one; republishing when its window is focused gives the
/// focused window its own product's keys.
///
/// While the window is in use, the `win.` accelerators are the ones `publish`
/// sets and no other: a name only another product gives a key to loses it, since
/// this window may have an action of that name.
pub fn publish_while_active(
    window: &impl IsA<gtk::Window>,
    app: &gtk::Application,
    publish: impl Fn(&gtk::Application) + 'static,
) {
    let take_over = {
        let app = app.clone();
        move || {
            clear_window_accelerators(&app);
            publish(&app);
        }
    };
    let window = window.upcast_ref::<gtk::Window>();
    if !app
        .windows()
        .iter()
        .any(|other| other != window && other.is_active())
    {
        take_over();
    }
    connect_activated(window, move |_| take_over());
}

/// Take the accelerators from every `win.` action.
fn clear_window_accelerators(app: &gtk::Application) {
    for action in app.list_action_descriptions() {
        if action.starts_with("win.") {
            app.set_accels_for_action(&action, &[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn focused_window_takes_its_keys() {
        big_testkit::harness::require_gtk_test(|| {
            let app = gtk::Application::new(
                Some("br.com.biglinux.AcceleratorTest"),
                gtk::gio::ApplicationFlags::NON_UNIQUE,
            );
            app.register(gtk::gio::Cancellable::NONE).expect("register");
            let make = |publish: Box<dyn Fn(&gtk::Application)>| {
                let window = gtk::Window::new();
                window.set_application(Some(&app));
                publish_while_active(&window, &app, publish);
                window
            };
            app.set_accels_for_action("app.quit", &["<Primary>q"]);
            // The person can take the key from an action in the settings.
            let finds = Rc::new(Cell::new(true));
            let asked = Rc::clone(&finds);
            let files = make(Box::new(move |app| {
                app.set_accels_for_action("win.preferences", &["<Primary>comma"]);
                app.set_accels_for_action("win.split", &["F3"]);
                if asked.get() {
                    app.set_accels_for_action("win.find", &["F5"]);
                }
            }));
            let terminal = make(Box::new(|app| {
                app.set_accels_for_action("win.preferences", &["<Primary><Shift>comma"]);
                app.set_accels_for_action("win.find", &["F4"]);
            }));
            let keys = || app.accels_for_action("win.preferences");
            let split = || app.accels_for_action("win.split");

            files.present();
            assert!(big_testkit::harness::pump_until(
                || files.is_active() && keys() == ["<Control>comma"]
            ));
            assert_eq!(split(), ["F3"]);
            let _unseen = make(Box::new(|app| {
                app.set_accels_for_action("win.preferences", &["F2"]);
            }));
            assert_eq!(
                keys(),
                ["<Control>comma"],
                "the window in use keeps its key"
            );
            assert_eq!(split(), ["F3"]);
            terminal.present();
            assert!(big_testkit::harness::pump_until(
                || terminal.is_active() && keys() == ["<Shift><Control>comma"]
            ));
            assert!(split().is_empty(), "a key only the other product has");
            assert_eq!(app.accels_for_action("app.quit"), ["<Control>q"]);
            finds.set(false);
            files.present();
            assert!(big_testkit::harness::pump_until(
                || files.is_active() && keys() == ["<Control>comma"]
            ));
            assert_eq!(split(), ["F3"]);
            assert!(
                app.accels_for_action("win.find").is_empty(),
                "the other product's key for an action of both"
            );
        });
    }

    #[test]
    fn own_popover_is_no_activation() {
        big_testkit::harness::require_gtk_test(|| {
            let window = gtk::Window::new();
            let button = gtk::MenuButton::new();
            let popover = gtk::Popover::new();
            popover.set_child(Some(&gtk::Button::with_label("Row")));
            button.set_popover(Some(&popover));
            window.set_child(Some(&button));
            let activations = Rc::new(Cell::new(0));
            let counted = Rc::clone(&activations);
            connect_activated(&window, move |_| counted.set(counted.get() + 1));
            let changes = Rc::new(Cell::new(0));
            let changed = Rc::clone(&changes);
            window.connect_is_active_notify(move |_| changed.set(changed.get() + 1));

            window.present();
            assert!(big_testkit::harness::pump_until(
                || window.is_active() && activations.get() == 1
            ));
            let before = changes.get();
            button.popup();
            // The keyboard goes to the popover and the window turns active again.
            assert!(big_testkit::harness::pump_until(|| changes.get()
                >= before + 2
                && window.is_active()));
            assert_eq!(activations.get(), 1);
            button.popdown();
        });
    }
}
