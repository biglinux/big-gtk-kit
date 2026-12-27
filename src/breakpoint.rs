// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Breakpoints that go when their window or dialog goes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

/// Set on an owner whose focus is already kept across its breakpoints.
const FOCUS_KEPT_KEY: &str = "big-gtk-kit-breakpoint-focus-kept";

/// Add `breakpoint` to `owner` (an `AdwWindow`, `AdwApplicationWindow`,
/// `AdwDialog` or `AdwBreakpointBin`) and let go of it when `owner` is
/// destroyed.
///
/// libadwaita up to 1.10 keeps a window's breakpoints in a `GPtrArray` made
/// without a free function (`adw_breakpoint_bin_init`), so the reference
/// `add_breakpoint` takes is never dropped, and leaves each breakpoint's
/// `notify::condition` handler aimed at the freed bin. Under such a libadwaita,
/// once `owner` has gone the breakpoint loses that handler, and the orphaned
/// reference too if it is the only one left: one the program still holds is
/// left alone.
///
/// The focus stays where it was when the breakpoint applies or stops applying.
/// A length in `sp` grows with the desktop's interface font too, which makes
/// text larger without the text scale libadwaita converts `sp` by; one in a
/// condition set later does not.
///
/// Breakpoints in a `.ui` file, and the three an adaptive `AdwDialog` makes
/// for itself, cannot be reached from here.
pub fn add(owner: &impl IsA<gtk::Widget>, breakpoint: adw::Breakpoint) {
    let owner = owner.as_ref();
    follow_font_size(owner, &breakpoint);
    let weak = breakpoint.downgrade();
    let leaks = BINS_LEAK_BREAKPOINTS.with(|leak| *leak);
    // The handler libadwaita connects is the one `notify::condition` handler
    // left unblocked once those already there are blocked: the bin it goes to
    // may not be in `owner`'s tree yet (an `AdwDialog` not presented).
    let earlier = if leaks {
        block_condition_handlers(&breakpoint)
    } else {
        Vec::new()
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place allowed to add them"
    )]
    let added = if let Some(window) = owner.downcast_ref::<adw::ApplicationWindow>() {
        window.add_breakpoint(breakpoint.clone());
        true
    } else if let Some(window) = owner.downcast_ref::<adw::Window>() {
        window.add_breakpoint(breakpoint.clone());
        true
    } else if let Some(dialog) = owner.downcast_ref::<adw::Dialog>() {
        dialog.add_breakpoint(breakpoint.clone());
        true
    } else if let Some(bin) = owner.downcast_ref::<adw::BreakpointBin>() {
        bin.add_breakpoint(breakpoint.clone());
        true
    } else {
        false
    };
    if added {
        keep_focus(owner);
    }
    let bins_handler = if added && leaks {
        condition_handler(&breakpoint)
    } else {
        0
    };
    for handler in earlier {
        // SAFETY: `breakpoint` is alive and `handler` one of its handlers this
        // function blocked.
        unsafe { glib::gobject_ffi::g_signal_handler_unblock(breakpoint.as_ptr().cast(), handler) };
    }
    if !(added && leaks) {
        return;
    }
    drop(breakpoint);
    owner.connect_destroy(move |_| {
        if let Some(breakpoint) = weak.upgrade()
            && bins_handler != 0
        {
            let instance = breakpoint.as_ptr().cast();
            // SAFETY: `breakpoint` is alive; the id is checked before it is used.
            unsafe {
                if glib::gobject_ffi::g_signal_handler_is_connected(instance, bins_handler) != 0 {
                    glib::gobject_ffi::g_signal_handler_disconnect(instance, bins_handler);
                }
            }
        }
        let weak = weak.clone();
        // After the owner's children, and with them its breakpoint bin, are gone.
        glib::idle_add_local_once(move || {
            // The orphaned reference and the one `upgrade` just took.
            if let Some(breakpoint) = weak.upgrade().filter(|it| it.ref_count() == 2) {
                // SAFETY: drops only the reference libadwaita took and lost;
                // `breakpoint` keeps its own until the end of this scope.
                unsafe { glib::gobject_ffi::g_object_unref(breakpoint.as_ptr().cast()) };
            }
        });
    });
}

/// The points of the interface font libadwaita's lengths are drawn for.
const DRAWN_FOR_POINTS: f64 = 11.0;

/// Keep the `sp` lengths of `breakpoint`'s condition in step with the size of
/// the interface font while `owner` lives.
fn follow_font_size(owner: &gtk::Widget, breakpoint: &adw::Breakpoint) {
    let Some(condition) = breakpoint
        .condition()
        .map(|it| it.to_str())
        .filter(|it| with_grown_lengths(it, 2.0) != it.as_str())
    else {
        return;
    };
    // Another condition than the last one set here is the program's.
    let last = RefCell::new(condition.clone());
    let fit = move |breakpoint: &adw::Breakpoint, settings: &gtk::Settings| {
        let now = breakpoint.condition().map(|it| it.to_str());
        let grown = with_grown_lengths(&condition, font_growth(settings));
        if now.as_ref() != Some(&*last.borrow()) || *last.borrow() == grown {
            return;
        }
        if let Ok(condition) = adw::BreakpointCondition::parse(&grown) {
            last.replace(condition.to_str());
            breakpoint.set_condition(Some(&condition));
        }
    };
    let settings = owner.settings();
    fit(breakpoint, &settings);
    let breakpoint = breakpoint.downgrade();
    settings.connect_closure(
        "notify::gtk-font-name",
        false,
        glib::closure_local!(
            #[watch]
            owner,
            move |settings: &gtk::Settings, _: &glib::ParamSpec| {
                let _ = owner;
                if let Some(breakpoint) = breakpoint.upgrade() {
                    fit(&breakpoint, settings);
                }
            }
        ),
    );
}

/// How much larger than drawn for the interface font is, 1 for a smaller one.
fn font_growth(settings: &gtk::Settings) -> f64 {
    let points = settings.gtk_font_name().map_or(0, |name| {
        gtk::pango::FontDescription::from_string(&name).size()
    });
    (f64::from(points) / f64::from(gtk::pango::SCALE) / DRAWN_FOR_POINTS).max(1.0)
}

/// `condition` with each length in `sp` times `growth`.
fn with_grown_lengths(condition: &str, growth: f64) -> String {
    let mut grown = String::with_capacity(condition.len());
    let mut rest = condition;
    while let Some(unit) = rest.find("sp") {
        let (before, after) = rest.split_at(unit);
        let words = before.trim_end_matches(|it: char| it.is_ascii_digit() || it == '.');
        grown.push_str(words);
        // "aspect-ratio" has the letters of the unit and no number before them.
        match before[words.len()..].parse::<f64>() {
            Ok(length) => grown.push_str(&(length * growth).round().to_string()),
            Err(_) => grown.push_str(&before[words.len()..]),
        }
        grown.push_str("sp");
        rest = &after["sp".len()..];
    }
    grown + rest
}

/// Give the focus back after each change of `owner`'s breakpoint.
///
/// libadwaita up to 1.10 hides the content for a frame then, which loses the
/// focus, and registers a weak pointer to the widget that had it without setting
/// it (`adw_breakpoint_bin_size_allocate`): nothing focuses the widget again, and
/// one that outlives the bin clears that pointer in freed memory.
fn keep_focus(owner: &gtk::Widget) {
    // SAFETY: this module alone uses the key, always with a `bool`.
    unsafe {
        if owner.data::<bool>(FOCUS_KEPT_KEY).is_some() {
            return;
        }
        owner.set_data(FOCUS_KEPT_KEY, true);
    }
    follow_pointed_at(owner);
    let changed = glib::closure_local!(move |owner: gtk::Widget, _: glib::ParamSpec| {
        let Some((bin, focus)) = hidden_focus(&owner) else {
            return;
        };
        let Some(content) = bin.child() else {
            return;
        };
        let caret = focus
            .downcast_ref::<gtk::Text>()
            .map(|text| (text.selection_bound(), text.position()));
        let (bin, focus) = (bin.downgrade(), focus.downgrade());
        // A frame later the keys typed meanwhile would have gone elsewhere.
        once_mapped(&content, move || {
            let (Some(bin), Some(focus)) = (bin.upgrade(), focus.upgrade()) else {
                return;
            };
            return_focus(&bin, &focus, caret);
            // The layout to come takes it from a row out of view again.
            if !focus.is_mapped() {
                let focus = focus.downgrade();
                bin.add_tick_callback(move |bin, _| {
                    if let Some(focus) = focus.upgrade() {
                        return_focus(bin, &focus, caret);
                    }
                    glib::ControlFlow::Break
                });
            }
        });
    });
    // After the program's own handlers, which may move the focus.
    owner.connect_closure("notify::current-breakpoint", true, changed);
}

/// Give the focus back to `focus` inside `bin`, a text with its selection too.
fn return_focus(bin: &adw::BreakpointBin, focus: &gtk::Widget, caret: Option<(i32, i32)>) {
    if holds_keyboard(focus)
        && focus.is_ancestor(bin)
        && let Some(root) = focus.root()
    {
        root.set_focus(Some(focus));
        // A focus that lands on a text on its way selects all of it.
        if let (Some(text), Some((bound, position))) = (focus.downcast_ref::<gtk::Text>(), caret) {
            text.select_region(bound, position);
        }
    }
}

/// Call `mapped` the next time `widget` is mapped.
fn once_mapped(widget: &gtk::Widget, mapped: impl FnOnce() + 'static) {
    let pending = Rc::new(RefCell::new(None));
    let handler = widget.connect_map({
        let pending = Rc::clone(&pending);
        move |widget| {
            if let Some((handler, mapped)) = pending.take() {
                widget.disconnect(handler);
                let mapped: Box<dyn FnOnce()> = mapped;
                mapped();
            }
        }
    });
    pending.replace(Some((handler, Box::new(mapped))));
}

/// Whether `focus` is on screen, or in a row its list only scrolled out of view,
/// which GTK unmaps and leaves with the keyboard.
fn holds_keyboard(focus: &gtk::Widget) -> bool {
    if focus.is_mapped() {
        return true;
    }
    let mut shown = focus.clone();
    while let Some(parent) = shown.parent() {
        if parent.is::<gtk::ListBase>() {
            return focus.is_visible() && parent.is_mapped();
        }
        // Hidden inside the row, by a stack or a revealer.
        if !shown.is_child_visible() {
            return false;
        }
        shown = parent;
    }
    false
}

/// Keep the bin of `owner` for the widgets it is left with a pointer to.
///
/// The bin hides its content right after it takes the pointer and before the
/// setters and handlers of the breakpoint, any of which may move the focus.
fn follow_pointed_at(owner: &gtk::Widget) {
    let pointed_at = PointedAt::default();
    let followed = Cell::new(None::<(glib::WeakRef<gtk::Widget>, glib::SignalHandlerId)>);
    let follow = move |owner: &gtk::Widget| {
        if let Some((content, handler)) = followed.take()
            && let Some(content) = content.upgrade()
        {
            content.disconnect(handler);
        }
        let Some(content) = content(owner) else {
            return;
        };
        let (owner, pointed_at) = (owner.downgrade(), Rc::clone(&pointed_at));
        let handler = content.connect_unmap(move |_| {
            if let Some((bin, focus)) = owner.upgrade().and_then(|owner| hidden_focus(&owner)) {
                outlive(&bin, &focus, &pointed_at);
            }
        });
        followed.set(Some((content.downgrade(), handler)));
    };
    follow(owner);
    owner.connect_notify_local(Some(content_property(owner)), move |owner, _| follow(owner));
}

/// The property of `owner` that holds what its breakpoints lay out.
fn content_property(owner: &gtk::Widget) -> &'static str {
    if owner.is::<adw::ApplicationWindow>() || owner.is::<adw::Window>() {
        "content"
    } else {
        "child"
    }
}

fn content(owner: &gtk::Widget) -> Option<gtk::Widget> {
    owner.property(content_property(owner))
}

/// The bin `owner` puts around its content and the focus inside it, while a change
/// of breakpoint hides that content; the first size of a window hides nothing.
fn hidden_focus(owner: &gtk::Widget) -> Option<(adw::BreakpointBin, gtk::Widget)> {
    let bin = content(owner)?
        .parent()?
        .ancestor(adw::BreakpointBin::static_type())
        .and_downcast::<adw::BreakpointBin>()?;
    let focus = owner.root()?.focus()?;
    let hidden = bin.child().is_some_and(|it| !it.is_child_visible());
    (hidden && focus.is_ancestor(&bin)).then_some((bin, focus))
}

/// The widgets a bin was left with a pointer to.
type PointedAt = Rc<RefCell<Vec<glib::WeakRef<gtk::Widget>>>>;

/// Keep `bin`, once destroyed, until `focus` is gone too; `pointed_at` holds the
/// widgets it already waits for.
fn outlive(bin: &adw::BreakpointBin, focus: &gtk::Widget, pointed_at: &PointedAt) {
    let mut widgets = pointed_at.borrow_mut();
    // Never empty again after the first widget: the handler is connected once.
    if widgets.is_empty() {
        let pointed_at = Rc::clone(pointed_at);
        bin.connect_destroy(move |bin| {
            for focus in pointed_at
                .borrow()
                .iter()
                .filter_map(glib::WeakRef::upgrade)
            {
                let bin = bin.clone();
                // Later, as the pointer may be cleared after this runs.
                focus.add_weak_ref_notify_local(move || {
                    glib::idle_add_local_once(move || drop(bin));
                });
            }
        });
    }
    widgets.retain(|it| it.upgrade().is_some_and(|it| it != *focus));
    widgets.push(focus.downgrade());
}

/// The first unblocked `notify::condition` handler of `breakpoint`, 0 for none.
fn condition_handler(breakpoint: &adw::Breakpoint) -> glib::ffi::gulong {
    // SAFETY: `breakpoint` is alive; GLib only compares the signal and detail.
    unsafe {
        glib::gobject_ffi::g_signal_handler_find(
            breakpoint.as_ptr().cast(),
            glib::gobject_ffi::G_SIGNAL_MATCH_ID
                | glib::gobject_ffi::G_SIGNAL_MATCH_DETAIL
                | glib::gobject_ffi::G_SIGNAL_MATCH_UNBLOCKED,
            glib::gobject_ffi::g_signal_lookup(
                c"notify".as_ptr(),
                glib::gobject_ffi::g_object_get_type(),
            ),
            glib::ffi::g_quark_from_static_string(c"condition".as_ptr()),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    }
}

/// Block every `notify::condition` handler `breakpoint` has, returning them.
fn block_condition_handlers(breakpoint: &adw::Breakpoint) -> Vec<glib::ffi::gulong> {
    let mut blocked = Vec::new();
    loop {
        let handler = condition_handler(breakpoint);
        if handler == 0 {
            return blocked;
        }
        // SAFETY: `breakpoint` is alive and `handler` one of its handlers.
        unsafe { glib::gobject_ffi::g_signal_handler_block(breakpoint.as_ptr().cast(), handler) };
        blocked.push(handler);
    }
}

thread_local! {
    /// Whether this libadwaita keeps the breakpoints of a disposed bin, measured
    /// once on a throwaway bin: a release that frees them would have the orphan
    /// unreference above drop the program's own reference instead.
    static BINS_LEAK_BREAKPOINTS: bool = {
        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            0.0,
            adw::LengthUnit::Px,
        ));
        let bin = adw::BreakpointBin::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "the probe of what add works around"
        )]
        bin.add_breakpoint(breakpoint.clone());
        drop(bin);
        let leak = breakpoint.ref_count() == 2;
        if leak {
            // SAFETY: drops the reference the disposed bin took and lost;
            // `breakpoint` keeps its own.
            unsafe { glib::gobject_ffi::g_object_unref(breakpoint.as_ptr().cast()) };
        }
        leak
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{init, pump, watch};

    #[gtk::test]
    #[ignore = "needs a display"]
    fn breakpoints_finalize_with_their_windows() {
        init();
        let finalized = Rc::new(Cell::new(0));
        for _ in 0..25 {
            let window = adw::Window::new();
            let condition = adw::BreakpointCondition::parse("max-width: 500sp").expect("valid");
            let breakpoint = adw::Breakpoint::new(condition);
            watch(&breakpoint, &finalized);
            add(&window, breakpoint);
            window.present();
            pump();
            window.destroy();
            drop(window);
            pump();
        }
        assert_eq!(finalized.get(), 25);
    }

    #[test]
    fn only_text_lengths_grow() {
        for (condition, grown) in [
            ("max-width: 860sp", "max-width: 1290sp"),
            (
                "(min-width: 500px) and (max-height: 300sp)",
                "(min-width: 500px) and (max-height: 450sp)",
            ),
            ("min-aspect-ratio: 4/3", "min-aspect-ratio: 4/3"),
        ] {
            assert_eq!(with_grown_lengths(condition, 1.5), grown);
        }
    }

    /// The desktop's text size, in a window already open.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn larger_font_folds_sooner() {
        init();
        let settings = gtk::Settings::default().expect("a display");
        settings.set_gtk_font_name(Some("Sans 10"));
        let window = adw::Window::new();
        let condition = adw::BreakpointCondition::parse("max-width: 500sp").expect("valid");
        let breakpoint = adw::Breakpoint::new(condition);
        add(&window, breakpoint.clone());
        let shown = || breakpoint.condition().expect("kept").to_str();
        assert_eq!(shown(), "max-width: 500sp");
        settings.set_gtk_font_name(Some("Sans 22"));
        assert_eq!(shown(), "max-width: 1000sp");
        settings.set_gtk_font_name(Some("Sans 10"));
        assert_eq!(shown(), "max-width: 500sp");
        let own = adw::BreakpointCondition::parse("max-width: 700px").expect("valid");
        breakpoint.set_condition(Some(&own));
        settings.set_gtk_font_name(Some("Sans 22"));
        assert_eq!(shown(), "max-width: 700px", "set by the program since");
        settings.set_gtk_font_name(Some("Sans 10"));
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_breakpoint_the_program_keeps_stays() {
        init();
        let finalized = Rc::new(Cell::new(0));
        let window = adw::Window::new();
        let condition = adw::BreakpointCondition::parse("max-width: 500sp").expect("valid");
        let kept = adw::Breakpoint::new(condition);
        watch(&kept, &finalized);
        add(&window, kept.clone());
        window.destroy();
        drop(window);
        pump();
        assert_eq!(finalized.get(), 0, "freed under the program's reference");
        drop(kept);
    }

    /// A kept breakpoint keeps no handler aimed at its owner's freed bin, from
    /// a window, a dialog never presented and one presented after the add (its
    /// bin is out of the tree until then).
    #[gtk::test]
    #[ignore = "needs a display"]
    #[expect(
        clippy::disallowed_methods,
        reason = "a plain AdwDialog is the owner under test"
    )]
    fn kept_breakpoint_leaves_no_handler() {
        init();
        let parent = adw::Window::new();
        parent.present();
        let condition = || adw::BreakpointCondition::parse("max-width: 500sp").expect("valid");
        for owner in ["window", "unpresented dialog", "dialog"] {
            let kept = adw::Breakpoint::new(condition());
            match owner {
                "window" => {
                    let window = adw::Window::new();
                    add(&window, kept.clone());
                    window.destroy();
                }
                "unpresented dialog" => add(&adw::Dialog::new(), kept.clone()),
                _ => {
                    let dialog = adw::Dialog::new();
                    add(&dialog, kept.clone());
                    dialog.present(Some(&parent));
                    pump();
                    dialog.force_close();
                    // The host lets go of a closed sheet on a later turn.
                    let gone = dialog.downgrade();
                    drop(dialog);
                    for _ in 0..200 {
                        pump();
                        if gone.upgrade().is_none() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    assert!(gone.upgrade().is_none(), "the closed dialog went");
                }
            }
            pump();
            assert_eq!(
                condition_handler(&kept),
                0,
                "{owner}: a notify::condition handler aimed at the freed bin"
            );
        }
        parent.destroy();
    }

    /// A window 700 px wide, its breakpoint at 500, and the text in it with the
    /// focus, after `before` others.
    fn narrowing_window(before: usize) -> (adw::Window, gtk::Text) {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for _ in 0..before {
            content.append(&gtk::Text::new());
        }
        let text = gtk::Text::new();
        text.set_text("typed");
        content.append(&text);
        let window = adw::Window::builder()
            .content(&content)
            .default_width(700)
            .default_height(300)
            .width_request(300)
            .height_request(200)
            .build();
        let condition = adw::BreakpointCondition::parse("max-width: 500px").expect("valid");
        add(&window, adw::Breakpoint::new(condition));
        window.present();
        pump();
        text.grab_focus_without_selecting();
        text.set_position(5);
        (window, text)
    }

    fn resize(window: &adw::Window, width: i32) {
        window.set_default_size(width, 300);
        for _ in 0..100 {
            pump();
            if window.width() == width {
                return pump();
            }
        }
        panic!("the window stayed {} wide", window.width());
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn focus_stays_across_breakpoint() {
        init();
        // GTK moves a lost focus to the second place that takes it.
        for before in [1, 2] {
            let (window, text) = narrowing_window(before);
            for width in [400, 700] {
                resize(&window, width);
                assert_eq!(
                    window.current_breakpoint().is_some(),
                    width == 400,
                    "the breakpoint follows the width"
                );
                assert_eq!(
                    gtk::prelude::RootExt::focus(&window).as_ref(),
                    Some(text.upcast_ref()),
                    "the focus moved at {width}"
                );
                assert_eq!(text.selection_bounds(), None, "the text was selected");
            }
            window.destroy();
        }
    }

    /// The keys typed before the next frame go to the widget with the focus.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn focus_returns_with_the_content() {
        init();
        let (window, text) = narrowing_window(2);
        let content = window.content().expect("the content");
        let returned = Rc::new(RefCell::new(Vec::new()));
        content.connect_map({
            let returned = Rc::clone(&returned);
            move |content| {
                let (returned, root) = (Rc::clone(&returned), content.root());
                glib::idle_add_local_once(move || {
                    let focus = root.and_then(|root| root.focus());
                    returned.borrow_mut().push(focus);
                });
            }
        });
        resize(&window, 400);
        assert_eq!(*returned.borrow(), [Some(text.upcast())]);
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn focus_moved_by_program_stays() {
        init();
        let (window, text) = narrowing_window(1);
        let other = text.prev_sibling().expect("the text before");
        window.connect_current_breakpoint_notify({
            let other = other.clone();
            move |_| {
                other.grab_focus();
            }
        });
        resize(&window, 400);
        assert_eq!(gtk::prelude::RootExt::focus(&window), Some(other));
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn scrolled_out_row_keeps_focus() {
        init();
        let names: Vec<String> = (0..200).map(|row| row.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
            item.set_child(Some(&gtk::Label::new(Some("row"))));
        });
        let model = gtk::SingleSelection::new(Some(gtk::StringList::new(&names)));
        let list = gtk::ListView::new(Some(model), Some(factory));
        let scroller = gtk::ScrolledWindow::builder().child(&list).build();
        let window = adw::Window::builder()
            .content(&scroller)
            .default_width(700)
            .default_height(300)
            .width_request(300)
            .height_request(200)
            .build();
        let condition = adw::BreakpointCondition::parse("max-width: 500px").expect("valid");
        add(&window, adw::Breakpoint::new(condition));
        window.present();
        pump();
        list.grab_focus();
        let row = gtk::prelude::RootExt::focus(&window).expect("a focused row");
        let adjustment = scroller.vadjustment();
        adjustment.set_value(adjustment.upper() / 2.0);
        pump();
        assert!(!row.is_mapped(), "the row is out of view");
        let place = adjustment.value();
        for width in [400, 700] {
            resize(&window, width);
            assert_eq!(
                gtk::prelude::RootExt::focus(&window).as_ref(),
                Some(&row),
                "the focus moved at {width}"
            );
            assert!(
                (adjustment.value() - place).abs() < 1.0,
                "the list scrolled at {width}"
            );
        }
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn hidden_page_in_row_loses_focus() {
        init();
        let pages = [(); 2].map(|()| gtk::Entry::new());
        let stack = gtk::Stack::new();
        for page in &pages {
            stack.add_child(page);
        }
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup({
            let stack = stack.clone();
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
                item.set_child(Some(&stack));
            }
        });
        let model = gtk::NoSelection::new(Some(gtk::StringList::new(&["row"])));
        let list = gtk::ListView::new(Some(model), Some(factory));
        let window = gtk::Window::builder().child(&list).build();
        window.present();
        pump();
        assert!(holds_keyboard(pages[0].upcast_ref()));
        stack.set_visible_child(&pages[1]);
        pump();
        assert!(!holds_keyboard(pages[0].upcast_ref()));
        window.destroy();
    }

    /// Its bin is inside another, whose breakpoints these sizes leave alone.
    #[gtk::test]
    #[ignore = "needs a display"]
    #[expect(
        clippy::disallowed_methods,
        reason = "a plain AdwDialog is the owner under test"
    )]
    fn focus_stays_in_dialog_of_window() {
        init();
        let window = adw::Window::builder()
            .default_width(700)
            .default_height(300)
            .width_request(300)
            .height_request(200)
            .build();
        window.present();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let texts = [(); 3].map(|()| gtk::Text::new());
        for text in &texts {
            content.append(text);
        }
        let dialog = adw::Dialog::builder()
            .child(&content)
            .content_width(600)
            .width_request(300)
            .height_request(100)
            .presentation_mode(adw::DialogPresentationMode::Floating)
            .build();
        let condition = adw::BreakpointCondition::parse("max-width: 500px").expect("valid");
        add(&dialog, adw::Breakpoint::new(condition));
        dialog.present(Some(&window));
        pump();
        texts[2].grab_focus();
        for width in [480, 700] {
            resize(&window, width);
            assert_eq!(
                dialog.current_breakpoint().is_some(),
                width == 480,
                "the breakpoint follows the width"
            );
            assert_eq!(
                gtk::prelude::RootExt::focus(&window).as_ref(),
                Some(texts[2].upcast_ref()),
                "the focus moved at {width}"
            );
        }
        window.destroy();
    }

    /// libadwaita clears a pointer inside the bin when the widget goes.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn bin_outlives_widget_it_points_at() {
        init();
        let (window, text) = narrowing_window(2);
        resize(&window, 400);
        let finalized = Rc::new(Cell::new(0));
        let bin = text
            .ancestor(adw::BreakpointBin::static_type())
            .expect("the window's bin");
        watch(&bin, &finalized);
        drop(bin);
        window.destroy();
        drop(window);
        pump();
        assert_eq!(finalized.get(), 0, "freed under a pointer into it");
        drop(text);
        pump();
        assert_eq!(finalized.get(), 1, "kept for good");
    }

    /// The bin points at the text that had the focus, not at the one it went to.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn bin_outlives_widget_focus_left() {
        init();
        let (window, text) = narrowing_window(1);
        let other = text.prev_sibling().expect("the text before");
        let condition = adw::BreakpointCondition::parse("max-width: 450px").expect("valid");
        let breakpoint = adw::Breakpoint::new(condition);
        breakpoint.connect_apply(move |_| {
            other.grab_focus();
        });
        add(&window, breakpoint);
        resize(&window, 400);
        assert_ne!(
            gtk::prelude::RootExt::focus(&window).as_ref(),
            Some(text.upcast_ref()),
            "the program moved the focus"
        );
        let finalized = Rc::new(Cell::new(0));
        let bin = text
            .ancestor(adw::BreakpointBin::static_type())
            .expect("the window's bin");
        watch(&bin, &finalized);
        drop(bin);
        window.destroy();
        drop(window);
        pump();
        assert_eq!(finalized.get(), 0, "freed under a pointer into it");
        drop(text);
        pump();
        assert_eq!(finalized.get(), 1, "kept for good");
    }

    /// The focus waits for the next frame, which a bin taken out never draws.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn bin_taken_out_mid_change_goes() {
        init();
        let finalized = Rc::new(Cell::new(0));
        let text = gtk::Text::new();
        let bin = adw::BreakpointBin::builder()
            .child(&text)
            .width_request(100)
            .height_request(100)
            .build();
        watch(&bin, &finalized);
        let condition = adw::BreakpointCondition::parse("max-width: 500px").expect("valid");
        add(&bin, adw::Breakpoint::new(condition));
        let window = adw::Window::builder()
            .content(&bin)
            .default_width(700)
            .default_height(300)
            .build();
        let changed = Rc::new(Cell::new(false));
        bin.connect_current_breakpoint_notify({
            let (window, changed) = (window.downgrade(), Rc::clone(&changed));
            move |_| {
                let (window, changed) = (window.clone(), Rc::clone(&changed));
                glib::idle_add_local_full(glib::Priority::HIGH, move || {
                    if let Some(window) = window.upgrade() {
                        window.set_content(None::<&gtk::Widget>);
                    }
                    changed.set(true);
                    glib::ControlFlow::Break
                });
            }
        });
        drop(bin);
        window.present();
        pump();
        text.grab_focus();
        drop(text);
        window.set_default_size(400, 300);
        for _ in 0..200 {
            pump();
            if changed.get() {
                break;
            }
        }
        pump();
        assert!(changed.get(), "the breakpoint never changed");
        assert_eq!(finalized.get(), 1, "the bin holds itself");
        window.destroy();
    }
}
