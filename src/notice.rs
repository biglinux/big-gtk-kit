// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The BigLinux inline alert: one look for a notice inside a page, in every
//! program, light, dark and high contrast.

use gtk::prelude::*;

use crate::accessible::relate;

/// What a notice reports, which picks its color, icon and accessible role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Information, in the accent color.
    Accent,
    /// Something finished well.
    Good,
    /// Something needs attention soon.
    Warn,
    /// Something failed; announced as an alert.
    Bad,
}

impl Kind {
    const fn style_class(self) -> &'static str {
        match self {
            Self::Accent => "big-inline-alert-accent",
            Self::Good => "big-inline-alert-good",
            Self::Warn => "big-inline-alert-warn",
            Self::Bad => "big-inline-alert-bad",
        }
    }

    const fn icon_name(self) -> &'static str {
        match self {
            Self::Accent => "dialog-information-symbolic",
            Self::Good => "object-select-symbolic",
            Self::Warn => "dialog-warning-symbolic",
            Self::Bad => "dialog-error-symbolic",
        }
    }
}

/// An inline alert of `kind`: its icon on a disc, `title` over an optional
/// `text`, and an optional `action` button at the end.
///
/// The box is a status for assistive technology, an alert for [`Kind::Bad`],
/// labeled by the title and described by the text. Its stylesheet joins the
/// default display the first time one is built.
#[must_use]
pub fn build(
    kind: Kind,
    title: &str,
    text: Option<&str>,
    action: Option<&gtk::Button>,
) -> gtk::Box {
    install_sheet();
    let role = match kind {
        Kind::Bad => gtk::AccessibleRole::Alert,
        Kind::Accent | Kind::Good | Kind::Warn => gtk::AccessibleRole::Status,
    };
    let notice = gtk::Box::builder()
        .css_classes(["big-inline-alert", kind.style_class()])
        .accessible_role(role)
        .build();
    let icon = gtk::Image::builder()
        .icon_name(kind.icon_name())
        .valign(gtk::Align::Center)
        .css_classes(["big-inline-alert-icon"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    notice.append(&icon);

    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .css_classes(["big-inline-alert-words"])
        .build();
    let heading = wrapped_label(title);
    heading.add_css_class("heading");
    words.append(&heading);
    relate(
        &notice,
        gtk::AccessibleRelation::LabelledBy,
        &[heading.upcast_ref()],
    );
    if let Some(text) = text {
        let body = wrapped_label(text);
        words.append(&body);
        relate(
            &notice,
            gtk::AccessibleRelation::DescribedBy,
            &[body.upcast_ref()],
        );
    }
    notice.append(&words);

    if let Some(action) = action {
        action.set_valign(gtk::Align::Center);
        notice.append(action);
    }
    notice
}

/// Show `page`'s icon on a disc of `kind`'s color, as a failure's page does
/// with [`Kind::Warn`] or [`Kind::Bad`]; `None` gives it back libadwaita's
/// dimmed icon. The disc colors a symbolic icon only.
pub fn set_status_disc(page: &adw::StatusPage, kind: Option<Kind>) {
    install_sheet();
    for other in [Kind::Accent, Kind::Good, Kind::Warn, Kind::Bad] {
        page.remove_css_class(other.style_class());
    }
    if let Some(kind) = kind {
        page.add_css_class(kind.style_class());
    }
}

fn wrapped_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .build()
}

fn install_sheet() {
    // As the tooltip card's: the same in every program, above the program's own CSS.
    crate::css::install(
        include_str!("notice.css"),
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 100,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget_tree::children;

    const KINDS: [Kind; 4] = [Kind::Accent, Kind::Good, Kind::Warn, Kind::Bad];

    /// The sheet styles the inline alert alone: big-relm4-components'
    /// `BigNotice` strip, a banner classed `big-notice`, keeps no height while
    /// hidden.
    #[test]
    fn sheet_leaves_notice_strips() {
        big_testkit::harness::require_gtk_test(|| {
            install_sheet();
            let strip = adw::Banner::new("Hidden");
            strip.add_css_class("big-notice");
            let window = gtk::Window::builder().child(&strip).build();
            window.present();
            let (_, natural, _, _) = strip.measure(gtk::Orientation::Vertical, -1);
            assert_eq!(natural, 0);
            window.destroy();
        });
    }

    #[test]
    fn sheet_parses_cleanly() {
        big_testkit::harness::require_gtk_test(|| {
            big_testkit::harness::assert_css_parses(include_str!("notice.css"));
        });
    }

    /// Icon, words and action in that order; a failure is an alert, the
    /// others a status, named by the title and described by the text.
    #[test]
    fn notice_structure_and_role() {
        big_testkit::harness::require_gtk_test(|| {
            for kind in KINDS {
                let action = gtk::Button::with_label("Choose what to keep");
                let notice = build(
                    kind,
                    "Disk almost full",
                    Some("Older backups go."),
                    Some(&action),
                );
                let parts: Vec<gtk::Widget> = children(&notice).collect();
                assert_eq!(parts.len(), 3, "{kind:?}");
                assert!(parts[0].has_css_class("big-inline-alert-icon"), "{kind:?}");
                assert_eq!(parts[2], action.upcast::<gtk::Widget>(), "{kind:?}");
                let labels: Vec<String> = children(&parts[1])
                    .filter_map(|label| label.downcast::<gtk::Label>().ok())
                    .map(|label| label.label().into())
                    .collect();
                assert_eq!(
                    labels,
                    ["Disk almost full", "Older backups go."],
                    "{kind:?}"
                );
                assert!(notice.has_css_class(kind.style_class()), "{kind:?}");
                let role = if kind == Kind::Bad {
                    gtk::AccessibleRole::Alert
                } else {
                    gtk::AccessibleRole::Status
                };
                assert_eq!(notice.accessible_role(), role, "{kind:?}");
                for relation in [
                    gtk::AccessibleRelation::LabelledBy,
                    gtk::AccessibleRelation::DescribedBy,
                ] {
                    assert!(
                        gtk::test_accessible_has_relation(&notice, relation),
                        "{kind:?}"
                    );
                }
            }
            let bare = build(Kind::Good, "Backup finished", None, None);
            let parts: Vec<gtk::Widget> = children(&bare).collect();
            assert_eq!(parts.len(), 2);
            assert_eq!(children(&parts[1]).count(), 1);
            assert!(!gtk::test_accessible_has_relation(
                &bare,
                gtk::AccessibleRelation::DescribedBy
            ));
        });
    }

    fn near(actual: [u8; 4], expected: [u8; 3]) -> bool {
        actual[3] == 255
            && actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| actual.abs_diff(expected) <= 2)
    }

    /// The pixel at `x`, `y` of `widget`'s border box, where its padding starts.
    fn border_box_pixel(widget: &impl IsA<gtk::Widget>, x: i32, y: i32) -> [u8; 4] {
        let bounds = widget.compute_bounds(widget).expect("bounds");
        big_testkit::harness::painted_pixel_at(widget, x + bounds.x() as i32, y + bounds.y() as i32)
    }

    /// `widget` alone in a window, after its first frame.
    fn shown(widget: &impl IsA<gtk::Widget>) -> gtk::Window {
        adw::init().expect("libadwaita");
        let window = gtk::Window::builder()
            .default_width(400)
            .child(widget)
            .build();
        window.present();
        assert!(big_testkit::harness::pump_frame(&window));
        window
    }

    /// Each kind paints its tint and its disc. Expected colors: libadwaita
    /// 1.10's light palette (blue 3 accent, green 4, yellow 5, red 3 on a white
    /// card) mixed at the design's 8 % (warning 10 %).
    #[test]
    fn notices_paint_their_kind() {
        big_testkit::harness::require_gtk_test(|| {
            let expected = [
                (Kind::Accent, [239, 245, 253], [53, 132, 228]),
                (Kind::Good, [238, 250, 245], [46, 194, 126]),
                (Kind::Warn, [252, 246, 230], [229, 165, 10]),
                (Kind::Bad, [253, 237, 237], [224, 27, 36]),
            ];
            let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let notices: Vec<gtk::Box> = expected
                .iter()
                .map(|(kind, _, _)| {
                    let notice = build(*kind, "Disk almost full", None, None);
                    column.append(&notice);
                    notice
                })
                .collect();
            let window = shown(&column);
            for (notice, (kind, tint, disc)) in notices.iter().zip(expected) {
                let painted = border_box_pixel(notice, notice.width() / 2, 4);
                assert!(
                    near(painted, tint),
                    "{kind:?} tint {painted:?}, not {tint:?}"
                );
                // In the disc's padding, clear of the glyph.
                let icon = notice.first_child().expect("the icon");
                let painted = border_box_pixel(&icon, 4, icon.height() / 2 + 8);
                assert!(
                    near(painted, disc),
                    "{kind:?} disc {painted:?}, not {disc:?}"
                );
            }
            window.destroy();
        });
    }

    /// The edge takes the text color under high contrast. Expected: red 3 at
    /// 30 % over the failure's tint, then the text color over it.
    #[test]
    fn high_contrast_edge_takes_text_color() {
        big_testkit::harness::require_gtk_test(|| {
            let tint = [253_u8, 237, 237];
            let notice = build(Kind::Bad, "The backup disk is not connected", None, None);
            let window = shown(&notice);
            let edge = || border_box_pixel(&notice, notice.width() / 2, 0);
            let painted = edge();
            assert!(near(painted, [244, 174, 177]), "failure edge {painted:?}");

            let settings = gtk::Settings::default().expect("a display");
            settings.set_gtk_interface_contrast(gtk::InterfaceContrast::More);
            assert!(big_testkit::harness::pump_frame(&window));
            let text = notice.color();
            let over_tint = |channel: f32, tint: u8| {
                let alpha = text.alpha();
                (channel * alpha * 255.0 + f32::from(tint) * (1.0 - alpha)).round() as u8
            };
            let text_edge = [
                over_tint(text.red(), tint[0]),
                over_tint(text.green(), tint[1]),
                over_tint(text.blue(), tint[2]),
            ];
            let painted = edge();
            assert!(
                near(painted, text_edge),
                "high-contrast edge {painted:?}, not {text_edge:?}"
            );
            settings.set_gtk_interface_contrast(gtk::InterfaceContrast::NoPreference);
            window.destroy();
        });
    }

    /// The disc reaches the icon inside libadwaita's status page, and `None`
    /// gives back its 128 px icon. Expected colors: yellow 5 and red 3.
    #[test]
    fn status_page_icon_on_disc() {
        big_testkit::harness::require_gtk_test(|| {
            adw::init().expect("libadwaita");
            let page = adw::StatusPage::builder()
                .icon_name("dialog-error-symbolic")
                .title("The backup failed")
                .build();
            let window = gtk::Window::builder()
                .default_width(600)
                .default_height(600)
                .child(&page)
                .build();
            window.present();
            let icon = crate::widget_tree::descendants(&page)
                .find(|widget| widget.has_css_class("icon"))
                .expect("the page's icon");
            for (kind, disc) in [(Kind::Warn, [229, 165, 10]), (Kind::Bad, [224, 27, 36])] {
                set_status_disc(&page, Some(kind));
                assert!(big_testkit::harness::pump_frame(&window));
                assert_eq!(icon.width(), 48, "{kind:?}");
                // In the disc's padding, clear of the glyph.
                let painted = border_box_pixel(&icon, 8, 48);
                assert!(
                    near(painted, disc),
                    "{kind:?} disc {painted:?}, not {disc:?}"
                );
            }
            set_status_disc(&page, None);
            assert!(big_testkit::harness::pump_frame(&window));
            assert_eq!(icon.width(), 128);
            window.destroy();
        });
    }

    /// A glyph drawn in the `error` tone, as BigLinux's `dialog-error-symbolic`
    /// is, paints in the disc's foreground: libadwaita 1.10's white on red 3.
    #[test]
    fn two_tone_glyph_takes_disc_color() {
        big_testkit::harness::require_gtk_test(|| {
            let icons =
                std::env::temp_dir().join(format!("big-notice-icons-{}", std::process::id()));
            std::fs::create_dir_all(&icons).expect("an icon folder");
            std::fs::write(
                icons.join("big-notice-two-tone-symbolic.svg"),
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect class="error" width="16" height="16"/></svg>"#,
            )
            .expect("the icon");
            let display = gtk::gdk::Display::default().expect("a display");
            gtk::IconTheme::for_display(&display).add_search_path(&icons);

            let notice = build(Kind::Bad, "The backup disk is not connected", None, None);
            let icon = notice
                .first_child()
                .and_downcast::<gtk::Image>()
                .expect("the icon");
            icon.set_icon_name(Some("big-notice-two-tone-symbolic"));
            let window = shown(&notice);
            let painted =
                big_testkit::harness::painted_pixel_at(&icon, icon.width() / 2, icon.height() / 2);
            window.destroy();
            std::fs::remove_dir_all(&icons).expect("the icon folder goes");
            assert!(near(painted, [255, 255, 255]), "glyph {painted:?}");
        });
    }
}
