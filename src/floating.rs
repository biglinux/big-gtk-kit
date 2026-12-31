// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Controls that float over a picture, a video or a camera view.
//!
//! [`install`] gives a program these style classes:
//!
//! - `big-float`: the material of anything that floats, a popover included.
//! - `big-float-island`: a short row of buttons with round ends.
//! - `big-float-dock`: the bar of main controls at the bottom.
//! - `big-float-header`, on a header bar over the picture: no plate of its
//!   own, and no relief on its `flat` buttons.
//! - `big-float-islands`, added to that header bar: its start, title and end
//!   each become an island, except an end that holds nothing.
//!
//! The colors are the theme's, the window's and for a popover the popover's,
//! so what floats follows the desktop. A program that wants others picks a
//! color scheme (`adw::StyleManager`) or gives its window another palette,
//! never this material alone. It may set `--big-float-opacity` (92%) on the
//! window or any ancestor; under high contrast the plate is opaque and its
//! edge the full text color.
//!
//! A button in an island or a dock takes the `flat` class: a desktop theme
//! that raises buttons leaves flat ones alone. A window button the program
//! draws itself adds `big-media-window-control` and keeps the theme's finish,
//! as every window's do. The header bar's buttons may sit up to three boxes
//! deep in its start or end; deeper ones keep the theme's look.

/// The distance in pixels between the window's edge and what floats in it.
pub const EDGE_PX: i32 = 12;

/// Add the floating style classes to the default display.
pub fn install() {
    crate::css::install(
        include_str!("floating.css"),
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION - 1,
    );
    crate::css::install(
        include_str!("floating_over_theme.css"),
        gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::prelude::*;

    #[test]
    fn sheets_parse_cleanly() {
        big_testkit::harness::require_gtk_test(|| {
            big_testkit::harness::assert_css_parses(include_str!("floating.css"));
            big_testkit::harness::assert_css_parses(include_str!("floating_over_theme.css"));
        });
    }

    /// A desktop theme's relief on header bars and every button in them.
    const RELIEF: &str = "
        headerbar { padding: 6px; background: red; box-shadow: inset 0 0 0 9px red; }
        headerbar button:not(.circular):not(.osd) {
          background-image: linear-gradient(red, red);
          box-shadow: inset 0 0 0 9px red;
        }
        headerbar button:not(.circular):not(.osd):focus-visible { outline: none; }
        button.big-float { background-color: transparent; box-shadow: none; color: rgb(255, 255, 0); }
        popover > arrow, popover > contents { background-color: alpha(red, 0.5); }";
    const COLORS: &str = "window.float-probe {
        --window-bg-color: rgb(0, 0, 255);
        --window-fg-color: rgb(0, 255, 0);
        --destructive-bg-color: rgb(255, 0, 0);
        --popover-bg-color: rgb(0, 0, 200);
        --big-float-opacity: 100%;
    }";

    /// The pixel at `x`, `y` from the corner of `widget`'s border box.
    fn pixel(widget: &impl IsA<gtk::Widget>, x: i32, y: i32) -> [u8; 4] {
        let bounds = widget.compute_bounds(widget).expect("a laid out widget");
        big_testkit::harness::painted_pixel_at(widget, bounds.x() as i32 + x, bounds.y() as i32 + y)
    }

    /// The middle of `inner` from the corner of `outer`.
    fn middle_of(inner: &impl IsA<gtk::Widget>, outer: &impl IsA<gtk::Widget>) -> (i32, i32) {
        let bounds = inner.compute_bounds(outer).expect("both in one window");
        let middle = bounds.center();
        (middle.x() as i32, middle.y() as i32)
    }

    fn shown(child: &impl IsA<gtk::Widget>) -> gtk::Window {
        adw::init().expect("libadwaita");
        big_testkit::harness::disable_animations();
        install();
        crate::css::install(COLORS, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        let window = gtk::Window::builder()
            .child(child)
            .css_classes(["float-probe"])
            .build();
        window.present();
        assert!(big_testkit::harness::pump_frame(child));
        window
    }

    #[test]
    fn plate_takes_window_colors_and_contrast() {
        big_testkit::harness::require_gtk_test(|| {
            let dock = gtk::Box::builder()
                .css_classes(["big-float", "big-float-dock"])
                .width_request(120)
                .height_request(80)
                .build();
            let window = shown(&dock);
            assert_eq!(pixel(&dock, 60, 40), [0, 0, 255, 255]);
            assert_eq!(pixel(&dock, 0, 0)[3], 0, "round corners");
            assert_ne!(pixel(&dock, 60, 0), [0, 0, 255, 255], "an edge");
            assert_eq!(pixel(&dock, 60, 1), [0, 0, 255, 255], "one pixel of edge");

            let settings = gtk::Settings::default().expect("a display");
            settings.set_gtk_interface_contrast(gtk::InterfaceContrast::More);
            assert!(
                big_testkit::harness::pump_until(|| pixel(&dock, 60, 1) == [0, 255, 0, 255]),
                "the full ink"
            );
            settings.set_gtk_interface_contrast(gtk::InterfaceContrast::NoPreference);
            window.destroy();
        });
    }

    #[test]
    fn button_keeps_its_plate_over_a_theme() {
        big_testkit::harness::require_gtk_test(|| {
            crate::css::install(RELIEF, gtk::STYLE_PROVIDER_PRIORITY_USER);
            let plain = gtk::ToggleButton::new();
            let destructive = gtk::ToggleButton::new();
            destructive.add_css_class("destructive-action");
            let both = gtk::Box::new(gtk::Orientation::Vertical, 0);
            for button in [&plain, &destructive] {
                button.add_css_class("big-float");
                button.set_size_request(120, 40);
                both.append(button);
            }
            let window = shown(&both);
            assert_eq!(pixel(&plain, 60, 20), [0, 0, 255, 255]);
            assert_eq!(
                plain.color(),
                gtk::gdk::RGBA::new(1.0, 1.0, 0.0, 1.0),
                "the theme's ink"
            );
            let resting = pixel(&destructive, 60, 20);
            assert_eq!(resting[3], 255, "nothing behind shows through");
            destructive.set_active(true);
            assert!(
                big_testkit::harness::pump_until(|| {
                    let checked = pixel(&destructive, 60, 20);
                    checked[3] == 255 && checked[0] > resting[0]
                }),
                "a stronger tint"
            );
            let settings = gtk::Settings::default().expect("a display");
            settings.set_gtk_interface_contrast(gtk::InterfaceContrast::More);
            for button in [&plain, &destructive] {
                assert!(
                    big_testkit::harness::pump_until(|| pixel(button, 60, 1) == [255, 255, 0, 255]),
                    "an edge in the theme's ink"
                );
            }
            settings.set_gtk_interface_contrast(gtk::InterfaceContrast::NoPreference);
            window.destroy();
        });
    }

    #[test]
    fn popover_keeps_its_opacity_over_a_theme() {
        big_testkit::harness::require_gtk_test(|| {
            crate::css::install(RELIEF, gtk::STYLE_PROVIDER_PRIORITY_USER);
            let content = gtk::Box::builder()
                .width_request(80)
                .height_request(40)
                .build();
            let popover = gtk::Popover::builder()
                .css_classes(["big-float"])
                .child(&content)
                .build();
            let button = gtk::MenuButton::builder().popover(&popover).build();
            let window = shown(&button);
            popover.popup();
            let plate = content.parent().expect("the popover's contents");
            assert!(big_testkit::harness::pump_until(
                || pixel(&plate, 20, 20) == [0, 0, 200, 255]
            ));
            window.destroy();
        });
    }

    #[test]
    fn floating_button_answers_the_pointer() {
        big_testkit::harness::require_gtk_test(|| {
            let button = gtk::Button::builder()
                .css_classes(["big-float"])
                .width_request(80)
                .height_request(40)
                .build();
            let window = shown(&button);
            let rest = pixel(&button, 40, 20);
            assert_eq!(rest, [0, 0, 255, 255]);
            button.set_state_flags(gtk::StateFlags::PRELIGHT, false);
            assert!(big_testkit::harness::pump_until(
                || pixel(&button, 40, 20) != rest
            ));
            let hovered = pixel(&button, 40, 20);
            button.set_state_flags(gtk::StateFlags::ACTIVE, false);
            assert!(big_testkit::harness::pump_until(|| pixel(&button, 40, 20)
                [1]
                > hovered[1]));
            window.destroy();
        });
    }

    #[test]
    fn header_sheds_theme_relief_and_keeps_focus() {
        big_testkit::harness::require_gtk_test(|| {
            crate::css::install(RELIEF, gtk::STYLE_PROVIDER_PRIORITY_USER);
            let button = gtk::Button::builder()
                .css_classes(["flat"])
                .width_request(40)
                .height_request(40)
                .build();
            let header = crate::window_handle::header_bar(
                adw::HeaderBar::builder()
                    .show_start_title_buttons(false)
                    .show_end_title_buttons(false)
                    .show_title(false)
                    .css_classes(["big-float-header"]),
            );
            let mut slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            slot.append(&button);
            for _ in 0..2 {
                let outer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                outer.append(&slot);
                slot = outer;
            }
            header.pack_start(&slot);
            let window = shown(&header);
            assert_eq!(pixel(&header, 60, 1)[3], 0);
            assert_eq!(pixel(&button, 20, 20)[3], 0);
            assert_eq!(pixel(&button, 1, 20)[3], 0);
            button.add_css_class("big-media-window-control");
            assert!(
                big_testkit::harness::pump_until(|| pixel(&button, 20, 20)[3] == 255),
                "a window button keeps the theme's face"
            );
            button.remove_css_class("big-media-window-control");
            button.grab_focus();
            window.set_focus_visible(true);
            assert!(
                big_testkit::harness::pump_until(|| pixel(&button, 1, 20)[3] == 255),
                "the focus ring"
            );

            header.add_css_class("big-float-islands");
            header.set_title_widget(Some(&gtk::Box::builder().width_request(80).build()));
            header.set_show_title(true);
            let title = header.title_widget().expect("a title of the program's own");
            assert!(big_testkit::harness::pump_until(
                || pixel(&title, 24, 4) == [0, 0, 255, 255]
            ));
            let island = slot.parent().expect("the start of the bar");
            assert!(big_testkit::harness::pump_until(
                || pixel(&island, 24, 2) == [0, 0, 255, 255]
            ));
            header.set_state_flags(gtk::StateFlags::BACKDROP, false);
            let (x, y) = middle_of(&title, &header);
            assert!(big_testkit::harness::pump_frame(&header));
            assert_eq!(pixel(&header, x, y), [0, 0, 255, 255], "inactive");
            window.destroy();
        });
    }

    #[test]
    fn popover_in_header_keeps_theme_buttons() {
        big_testkit::harness::require_gtk_test(|| {
            crate::css::install(RELIEF, gtk::STYLE_PROVIDER_PRIORITY_USER);
            let button = gtk::Button::builder()
                .css_classes(["flat"])
                .width_request(40)
                .height_request(40)
                .build();
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            content.append(&button);
            let popover = gtk::Popover::builder().child(&content).build();
            let menu = gtk::MenuButton::builder()
                .css_classes(["flat"])
                .popover(&popover)
                .build();
            let pills = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            pills.append(&menu);
            let header = crate::window_handle::header_bar(
                adw::HeaderBar::builder()
                    .show_title(false)
                    .css_classes(["big-float-header", "big-float-islands"]),
            );
            header.pack_end(&pills);
            let window = shown(&header);
            popover.popup();
            assert!(big_testkit::harness::pump_frame(&button));
            assert_eq!(pixel(&button, 20, 20)[3], 255, "the theme's face");
            assert_eq!(pixel(&button, 3, 3)[3], 255, "the theme's corners");
            let face = menu.first_child().expect("the menu button's face");
            let middle = face.width() / 2;
            assert_eq!(pixel(&face, middle, 1)[3], 0, "flat in the bar");
            window.destroy();
        });
    }
}
