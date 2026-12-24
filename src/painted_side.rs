// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! The painted side of a settings window on the BigLinux desktop: a picture,
//! the window's name and what it is for, over its menu, all on one hue.
//!
//! The desktop's Settings draws one beside each of its windows, and a program
//! that a card of Settings opens wears the same side there. Where
//! `big_os_kit::compositor_session::painted_side` answers no, on another desktop or
//! by the person's choice, it keeps a plain sidebar.

use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib};

/// How large the picture is drawn, in logical pixels.
pub const PICTURE_SIDE: i32 = 144;

/// Paint `side` in `hue`, an angle of Oklch, and set the text and the lists in
/// it on that color: a `navigation-sidebar` list and an `adw::Sidebar` alike.
pub fn paint(side: &impl IsA<gtk::Widget>, hue: u16) {
    // Above BigStyle's sheet, which is the person's own and dresses the rows of a
    // sidebar for a plain surface.
    const PRIORITY: u32 = gtk::STYLE_PROVIDER_PRIORITY_USER + 1;
    crate::css::install(include_str!("painted_side.css"), PRIORITY);
    const HUE_CLASS: &str = "big-side-hue-";
    for class in side.as_ref().css_classes() {
        if class.starts_with(HUE_CLASS) {
            side.remove_css_class(&class);
        }
    }
    let class = format!("{HUE_CLASS}{hue}");
    crate::css::install(&format!(".{class} {{ --side-hue: {hue}; }}"), PRIORITY);
    side.add_css_class("big-side");
    side.add_css_class(&class);
}

/// What stands over the menu: `picture`, then `name` as the side's heading and
/// `hint`, which says what the window is for.
#[must_use]
pub fn head(picture: &impl IsA<gtk::Widget>, name: &str, hint: &str) -> gtk::Box {
    let name = gtk::Label::builder()
        .label(name)
        .css_classes(["big-side-name", "title-1"])
        .accessible_role(gtk::AccessibleRole::Heading)
        .xalign(0.0)
        .wrap(true)
        .build();
    let hint = gtk::Label::builder()
        .label(hint)
        .css_classes(["big-side-hint"])
        .xalign(0.0)
        .wrap(true)
        .build();
    let head = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["big-side-head"])
        .build();
    head.append(picture);
    head.append(&name);
    head.append(&hint);
    head
}

/// The desktop's picture `name`, read once the side is shown; its room stays
/// empty where the desktop has no such picture.
#[must_use]
pub fn picture(name: &str) -> gtk::Image {
    let picture = gtk::Image::builder()
        .pixel_size(PICTURE_SIDE)
        .halign(gtk::Align::Center)
        .can_target(false)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let file = format!("{name}.avif");
    picture.connect_realize(move |picture| {
        let (weak, file) = (picture.downgrade(), file.clone());
        let side = PICTURE_SIDE * picture.scale_factor();
        glib::spawn_future_local(async move {
            let read = read(&file, side).await;
            match (read, weak.upgrade()) {
                (Ok(texture), Some(picture)) => picture.set_paintable(Some(&texture)),
                (Err(error), _) => log::warn!("the picture {file}: {error}"),
                (Ok(_), None) => {}
            }
        });
    });
    picture
}

async fn read(file: &str, side: i32) -> Result<gdk::Texture, glib::Error> {
    let path = glib::system_data_dirs()
        .into_iter()
        .map(|base| base.join("bigshell/pieces").join(file))
        .find(|path| path.is_file())
        .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::NotFound, "not installed"))?;
    let stream = gio::File::for_path(path)
        .read_future(glib::Priority::DEFAULT)
        .await?;
    // Through glycin, in its sandbox.
    let pixels = gdk_pixbuf::Pixbuf::from_stream_at_scale_future(&stream, side, side, true).await?;
    let format = if pixels.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    let stride = usize::try_from(pixels.rowstride()).unwrap_or_default();
    let texture = gdk::MemoryTexture::new(
        pixels.width(),
        pixels.height(),
        format,
        &pixels.read_pixel_bytes(),
        stride,
    );
    Ok(texture.upcast())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_parses_cleanly() {
        big_testkit::harness::require_gtk_test(|| {
            big_testkit::harness::assert_css_parses(include_str!("painted_side.css"));
        });
    }

    #[test]
    fn missing_picture_keeps_its_room() {
        big_testkit::harness::require_gtk_test(|| {
            let picture = picture("no-such-piece");
            let head = head(&picture, "Sound", "Volume and devices");
            paint(&head, 30);
            paint(&head, 210);
            assert!(head.has_css_class("big-side-hue-210"));
            assert!(!head.has_css_class("big-side-hue-30"), "one hue at a time");
            let window = gtk::Window::builder().child(&head).build();
            window.present();
            let read = glib::MainContext::default().block_on(read("no-such-piece.avif", 144));
            assert!(read.is_err());
            assert!(picture.paintable().is_none());
            assert!(picture.measure(gtk::Orientation::Vertical, -1).0 >= PICTURE_SIDE);
            window.destroy();
        });
    }
}
