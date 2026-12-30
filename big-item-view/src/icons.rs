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

/// Where one icon is at.
#[derive(Clone)]
pub(crate) enum IconState {
    /// Asked for; a texture or a paintable arrives later, with this [`Asked`].
    Pending(Asked),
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

#[derive(Default)]
pub(crate) struct Icons {
    states: HashMap<IconKey, IconState>,
    asked: u64,
}

impl Icons {
    pub(crate) fn key(gicon: &gio::Icon, size: i32, scale: i32) -> IconKey {
        let name = IconExt::to_string(gicon).map_or_else(String::new, |name| name.to_string());
        (name, size, scale)
    }

    pub(crate) fn get(&self, key: &IconKey) -> Option<IconState> {
        self.states.get(key).cloned()
    }

    /// Note that `key` has been asked for, unless it already was.
    pub(crate) fn begin(&mut self, key: IconKey) -> Option<Asked> {
        if self.states.contains_key(&key) {
            return None;
        }
        if self.states.len() >= MAX_ICONS {
            self.states.clear();
        }
        self.asked += 1;
        let asked = Asked(self.asked);
        self.states.insert(key, IconState::Pending(asked));
        Some(asked)
    }

    /// Keep what `asked` brought for `key`, unless the icon was forgotten meanwhile, and
    /// maybe asked for again.
    pub(crate) fn settle(&mut self, key: &IconKey, asked: Asked, answer: IconState) {
        if let Some(state) = self.states.get_mut(key)
            && matches!(state, IconState::Pending(awaited) if *awaited == asked)
        {
            *state = answer;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.states.clear();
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
    fn answer_from_before_a_clear_is_refused() {
        let texture = |width| {
            let pixels = gtk::glib::Bytes::from_static(&[0; 8]);
            let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
            IconState::Texture(gdk::MemoryTexture::new(width, 1, format, &pixels, 8).upcast())
        };
        let key = ("folder".to_owned(), 32, 1);
        let mut icons = Icons::default();
        let old = icons.begin(key.clone()).expect("not asked for yet");
        assert_eq!(icons.begin(key.clone()), None);
        icons.clear();
        let new = icons.begin(key.clone()).expect("forgotten");
        icons.settle(&key, old, texture(1));
        assert!(matches!(icons.get(&key), Some(IconState::Pending(asked)) if asked == new));
        icons.settle(&key, new, texture(2));
        icons.settle(&key, old, texture(1));
        assert!(matches!(icons.get(&key), Some(IconState::Texture(shown)) if shown.width() == 2));
    }
}
