// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT
//! How far a job has got, as a pie in the accent filling clockwise from the
//! top with the whole percent over it: the face of a running file operation on
//! a header button, and on the program's taskbar button.
//!
//! The part done is the solid accent, and the digits over it turn the accent's
//! text color, so the number reads over both parts. The digits are sized from
//! the pie, or by the host to match text beside it, and centered by their ink,
//! not by the font's line box, so one digit and two sit on the same middle.
//! The size, the weight and a disc behind the pie come from the host and its
//! stylesheet (`progresspie`); nothing is drawn without a percent.

use std::cell::{Cell, RefCell};
use std::f32::consts::{FRAC_PI_2, TAU};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};

/// The pie's part not yet done, in the text color.
const TRACK_ALPHA: f32 = 0.14;
/// The digits' size, as a share of the pie's diameter, unless the host sets it.
const DIGITS_OF_DIAMETER: f32 = 0.4;
/// The largest share two heavy digits take and still fit inside the disc;
/// three take two thirds of it.
const MOST_DIGITS_OF_DIAMETER: f32 = 0.7;
/// libadwaita writes on its accent backgrounds in white (`--accent-fg-color`),
/// and picks every accent to be read under it.
const ON_ACCENT: gtk::gdk::RGBA = gtk::gdk::RGBA::WHITE;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ProgressPie {
        pub(super) percent: Cell<Option<u8>>,
        /// The digits' size the host asked for, in pixels.
        pub(super) digits_px: Cell<Option<f32>>,
        /// Redraws in a new accent; taken off when the pie goes.
        pub(super) accent: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ProgressPie {
        const NAME: &'static str = "BigProgressPie";
        type Type = super::ProgressPie;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("progresspie");
            // What it shows is in the description of the control it sits on.
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for ProgressPie {
        fn constructed(&self) {
            self.parent_constructed();
            let pie = self.obj().downgrade();
            let handler =
                adw::StyleManager::default().connect_accent_color_rgba_notify(move |_| {
                    if let Some(pie) = pie.upgrade() {
                        pie.queue_draw();
                    }
                });
            self.accent.replace(Some(handler));
        }

        fn dispose(&self) {
            if let Some(handler) = self.accent.take() {
                adw::StyleManager::default().disconnect(handler);
            }
        }
    }

    impl WidgetImpl for ProgressPie {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(percent) = self.percent.get() else {
                return;
            };
            let pie = self.obj();
            let (width, height) = (pie.width() as f32, pie.height() as f32);
            let radius = width.min(height) / 2.0;
            if radius <= 0.0 {
                return;
            }
            let center = graphene::Point::new(width / 2.0, height / 2.0);
            let ink = pie.color();
            let disc = gsk::PathBuilder::new();
            disc.add_circle(&center, radius);
            snapshot.append_fill(
                &disc.to_path(),
                gsk::FillRule::Winding,
                &ink.with_alpha(ink.alpha() * TRACK_ALPHA),
            );
            let done = f32::from(percent.min(100)) / 100.0;
            let wedge = (done > 0.0).then(|| wedge(center, radius, done));
            if let Some(wedge) = &wedge {
                snapshot.append_fill(
                    wedge,
                    gsk::FillRule::Winding,
                    &adw::StyleManager::default().accent_color_rgba(),
                );
            }
            let text = percent.to_string();
            let layout = pie.create_pango_layout(Some(&text));
            let mut font = layout.context().font_description().unwrap_or_default();
            let most = 2.0 * radius * MOST_DIGITS_OF_DIAMETER * 2.0 / text.len().max(2) as f32;
            let size = self
                .digits_px
                .get()
                .filter(|px| px.is_finite() && *px > 0.0)
                .map_or(2.0 * radius * DIGITS_OF_DIAMETER, |px| px.min(most));
            font.set_absolute_size(f64::from(size) * f64::from(gtk::pango::SCALE));
            layout.set_font_description(Some(&font));
            let (digits, _) = layout.pixel_extents();
            let origin = graphene::Point::new(
                (width - digits.width() as f32) / 2.0 - digits.x() as f32,
                (height - digits.height() as f32) / 2.0 - digits.y() as f32,
            );
            // Each part of the number in the color that reads over the part of
            // the pie under it: the bounds and the wedge, even-odd, are all
            // but the wedge.
            let off_wedge = gsk::PathBuilder::new();
            off_wedge.add_rect(&graphene::Rect::new(0.0, 0.0, width, height));
            if let Some(wedge) = &wedge {
                off_wedge.add_path(wedge);
            }
            for (clip, rule, color) in [
                (Some(off_wedge.to_path()), gsk::FillRule::EvenOdd, ink),
                (wedge, gsk::FillRule::Winding, ON_ACCENT),
            ] {
                let Some(clip) = clip else {
                    continue;
                };
                snapshot.push_fill(&clip, rule);
                snapshot.save();
                snapshot.translate(&origin);
                snapshot.append_layout(&layout, &color);
                snapshot.restore();
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    /// See the module documentation.
    pub struct ProgressPie(ObjectSubclass<imp::ProgressPie>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ProgressPie {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ProgressPie {
    /// A pie that shows nothing until it is given a percent.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Show `percent` (clamped to 100), or nothing for `None`. Draws again
    /// only when it changes.
    pub fn set_percent(&self, percent: Option<u8>) {
        let percent = percent.map(|percent| percent.min(100));
        if self.imp().percent.replace(percent) != percent {
            self.queue_draw();
        }
    }

    /// Draw the digits `px` tall (the font's size), to match text beside the
    /// pie, or from the diameter for `None` or a size that is not a positive
    /// number. They never outgrow the disc.
    pub fn set_digits_px(&self, px: Option<f32>) {
        if self.imp().digits_px.replace(px) != px {
            self.queue_draw();
        }
    }

    /// The percent shown, if any.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        self.imp().percent.get()
    }
}

/// The part `done` (0 to 1, above 0) of the disc at `center`, clockwise from
/// the top.
fn wedge(center: graphene::Point, radius: f32, done: f32) -> gsk::Path {
    let builder = gsk::PathBuilder::new();
    if done >= 1.0 {
        builder.add_circle(&center, radius);
        return builder.to_path();
    }
    let end = -FRAC_PI_2 + TAU * done;
    builder.move_to(center.x(), center.y());
    builder.line_to(center.x(), center.y() - radius);
    builder.svg_arc_to(
        radius,
        radius,
        0.0,
        done > 0.5,
        true,
        center.x() + radius * end.cos(),
        center.y() + radius * end.sin(),
    );
    builder.close();
    builder.to_path()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wedge covers the share done, clockwise from the top: a quarter
    /// holds the upper right of the disc only, a half its right side.
    #[test]
    fn wedge_covers_its_share() {
        let center = graphene::Point::new(10.0, 10.0);
        let inside = |path: &gsk::Path, x: f32, y: f32| {
            path.in_fill(&graphene::Point::new(x, y), gsk::FillRule::Winding)
        };
        let quarter = wedge(center, 10.0, 0.25);
        assert!(inside(&quarter, 15.0, 5.0));
        assert!(!inside(&quarter, 5.0, 5.0));
        assert!(!inside(&quarter, 15.0, 15.0));
        let half = wedge(center, 10.0, 0.5);
        assert!(inside(&half, 15.0, 15.0));
        assert!(!inside(&half, 5.0, 15.0));
        let most = wedge(center, 10.0, 0.9);
        assert!(inside(&most, 5.0, 15.0));
        assert!(!inside(&most, 9.0, 2.0));
    }
}
