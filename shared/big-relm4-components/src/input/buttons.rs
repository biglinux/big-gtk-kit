// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Button constructors with accessibility set by construction.
//!
//! The icon-only ones return a plain [`gtk::Button`], [`gtk::ToggleButton`], or
//! [`gtk::MenuButton`] carrying the `flat` CSS class, a tooltip, and an
//! accessible label set via [`gtk::accessible::Property::Label`], so screen
//! readers announce the icon-only control. [`labeled_button`] shows its word
//! beside the icon, which names it.
//!
//! Callers own i18n: pass an already-translated `label`.

use gtk::prelude::*;

/// Flat icon button wired to `action`, with tooltip and accessible label.
///
/// `icon` is a symbolic icon name, `label` an already-translated string used
/// for both the tooltip and the AT-SPI accessible label, and `action` the full
/// action name (for example `"win.search-files"` or `"app.quit"`).
pub fn flat_icon_button(icon: &str, label: &str, action: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .css_classes(["flat"])
        .build();
    button.set_action_name(Some(action));
    big_gtk_kit::tooltip::name_control(&button, label);
    button
}

/// Flat icon toggle button wired to `action`, with tooltip and accessible label.
///
/// Same contract as [`flat_icon_button`] but returns a [`gtk::ToggleButton`]
/// for stateful controls (for example a view mode or a panel visibility toggle).
pub fn flat_icon_toggle(icon: &str, label: &str, action: &str) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::builder()
        .icon_name(icon)
        .css_classes(["flat"])
        .build();
    button.set_action_name(Some(action));
    big_gtk_kit::tooltip::name_control(&button, label);
    button
}

/// Flat icon menu button with tooltip and accessible label.
///
/// Unlike the action variants this takes no action name: the caller attaches
/// the menu afterwards, with
/// [`set_menu_model_action_popover`](crate::layout::hamburger_menu::set_menu_model_action_popover)
/// or [`gtk::MenuButton::set_popover`].
pub fn flat_icon_menu_button(icon: &str, label: &str) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name(icon)
        .css_classes(["flat"])
        .build();
    big_gtk_kit::tooltip::name_control(&button, label);
    button
}

/// A button showing `icon` with the word `label` beside it, as libadwaita's
/// [`adw::ButtonContent`] lays them out; the word is its accessible name. Style
/// classes and a tooltip are the caller's.
pub fn labeled_button(icon: &str, label: &str) -> gtk::Button {
    gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name(icon)
                .label(label)
                .build(),
        )
        .build()
}

/// Send `input()` to `sender` each time `button` is clicked. A component that
/// is gone takes no message, so a closed receiver drops it.
pub fn send_on_click<T: 'static>(
    button: &impl IsA<gtk::Button>,
    sender: &relm4::Sender<T>,
    input: impl Fn() -> T + 'static,
) {
    let sender = sender.clone();
    button.connect_clicked(move |_| {
        let _ = sender.send(input());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labeled_button_shows_icon_and_word() {
        big_testkit::harness::require_gtk_test(|| {
            let button = labeled_button("edit-undo-symbolic", "Undo");
            let content = button
                .child()
                .and_downcast::<adw::ButtonContent>()
                .expect("an icon and a word");
            assert_eq!(content.icon_name(), "edit-undo-symbolic");
            assert_eq!(content.label(), "Undo");
        });
    }

    #[test]
    fn click_sends_input() {
        big_testkit::harness::require_gtk_test(|| {
            let (sender, receiver) = relm4::channel::<u8>();
            let button = gtk::Button::new();
            send_on_click(&button, &sender, || 7);
            button.emit_clicked();
            button.emit_clicked();
            drop(sender);
            drop(button);
            assert_eq!(receiver.recv_sync(), Some(7));
            assert_eq!(receiver.recv_sync(), Some(7));
        });
    }
}
