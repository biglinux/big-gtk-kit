// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Icons drawn at the size they are shown, shared by every item that shows them.
//!
//! One texture per distinct icon: a folder of a thousand files has a few dozen
//! types, and GSK uploads a texture to the GPU once however many items draw it.
//! Colored icons come from the view's [`crate::IconLoader`] when it has one;
//! symbolic icons, and every icon without a loader, stay GTK's own
//! `IconPaintable`, recoloured as they are drawn.

use std::collections::HashMap;

use gtk::prelude::*;
use gtk::{gdk, gio};

/// What an icon is drawn as.
#[derive(Clone)]
pub(crate) enum IconPicture {
    /// A picture of the icon at the size asked.
    Texture(gdk::Texture),
    /// A symbolic icon, or the icon the loader names in its place: drawn by GTK.
    Paintable(gtk::IconPaintable),
}

/// Which time an icon was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Asked(u64);

/// An icon's name at one size and scale.
pub(crate) type IconKey = (String, i32, i32);

/// Past this many remembered icons the map starts over; the textures still on
/// screen are kept alive by the nodes that draw them and come back at once from
/// the loader's own caches.
const MAX_ICONS: usize = 2048;

struct Icon {
    /// The last request; `None` once the icon theme changed.
    asked: Option<Asked>,
    /// What the last answer brought, drawn while a newer one is waited for.
    picture: Option<IconPicture>,
}

#[derive(Default)]
pub(crate) struct Icons {
    icons: HashMap<IconKey, Icon>,
    asked: u64,
}

impl Icons {
    pub(crate) fn key(gicon: &gio::Icon, size: i32, scale: i32) -> IconKey {
        let name = IconExt::to_string(gicon).map_or_else(String::new, |name| name.to_string());
        (name, size, scale)
    }

    pub(crate) fn picture(&self, key: &IconKey) -> Option<IconPicture> {
        self.icons.get(key)?.picture.clone()
    }

    /// Note that `key` has been asked for, unless it already was.
    pub(crate) fn begin(&mut self, key: &IconKey) -> Option<Asked> {
        let asked = Asked(self.asked + 1);
        if let Some(icon) = self.icons.get_mut(key) {
            if icon.asked.is_some() {
                return None;
            }
            icon.asked = Some(asked);
        } else {
            if self.icons.len() >= MAX_ICONS {
                self.icons.clear();
            }
            let icon = Icon {
                asked: Some(asked),
                picture: None,
            };
            self.icons.insert(key.clone(), icon);
        }
        self.asked += 1;
        Some(asked)
    }

    /// Keep the `picture` that `asked` brought for `key`, unless the icon was forgotten
    /// or asked for again meanwhile. Whether the items showing it are to be drawn again:
    /// with a newer request, its own answer does that.
    pub(crate) fn settle(&mut self, key: &IconKey, asked: Asked, picture: IconPicture) -> bool {
        let Some(icon) = self.icons.get_mut(key) else {
            return true;
        };
        if icon.asked != Some(asked) {
            return icon.asked.is_none();
        }
        icon.picture = Some(picture);
        true
    }

    /// Have every icon asked for again, and drawn as it was until the answer.
    pub(crate) fn renew(&mut self) {
        self.icons.values_mut().for_each(|icon| icon.asked = None);
    }

    pub(crate) fn clear(&mut self) {
        self.icons.clear();
    }
}

/// GTK's own drawing of `gicon`, for the icons the sandbox does not draw.
pub(crate) fn paintable(
    display: &gdk::Display,
    gicon: &gio::Icon,
    size: i32,
    scale: i32,
    rtl: bool,
) -> gtk::IconPaintable {
    gtk::IconTheme::for_display(display).lookup_by_gicon(
        gicon,
        size,
        scale,
        if rtl {
            gtk::TextDirection::Rtl
        } else {
            gtk::TextDirection::Ltr
        },
        gtk::IconLookupFlags::empty(),
    )
}

/// A symbolic icon by name, for badges and the tick.
pub(crate) fn symbolic(
    display: &gdk::Display,
    name: &str,
    size: i32,
    scale: i32,
) -> gtk::IconPaintable {
    gtk::IconTheme::for_display(display).lookup_icon(
        name,
        &[],
        size,
        scale,
        gtk::TextDirection::None,
        gtk::IconLookupFlags::FORCE_SYMBOLIC,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_to_an_older_request_refused() {
        let picture = |width| {
            let pixels = gtk::glib::Bytes::from_static(&[0; 8]);
            let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
            IconPicture::Texture(gdk::MemoryTexture::new(width, 1, format, &pixels, 8).upcast())
        };
        let shown = |icons: &Icons, key| match icons.picture(key) {
            Some(IconPicture::Texture(texture)) => texture.width(),
            _ => 0,
        };
        let key = ("folder".to_owned(), 32, 1);
        let mut icons = Icons::default();
        let first = icons.begin(&key).expect("not asked for yet");
        assert_eq!(icons.begin(&key), None);
        icons.clear();
        assert!(
            icons.settle(&key, first, picture(1)),
            "asked for by a frame"
        );
        assert_eq!(shown(&icons, &key), 0);

        let second = icons.begin(&key).expect("forgotten");
        assert!(!icons.settle(&key, first, picture(1)));
        assert!(icons.settle(&key, second, picture(2)));
        icons.renew();
        let third = icons.begin(&key).expect("of the new theme");
        assert_eq!(
            shown(&icons, &key),
            2,
            "blank while the new one is waited for"
        );
        assert!(icons.settle(&key, third, picture(1)));
        assert_eq!(shown(&icons, &key), 1);
    }
}
