// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! `AdwDialog`s that are released when they close, and [`Dialog`]: one asked
//! again instead of one left behind per opening.
//!
//! libadwaita 1.9 gives every dialog three breakpoints the first time it is
//! presented as a sheet inside a window and never releases them, about 1.8 KB
//! an opening for the life of the program; a dialog presented again makes none.
//! One presented in a window of its own makes none either.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// Take the keyboard focus out of every `AdwDialog` as it closes. Called by
/// [`crate::install`].
///
/// A dialog opened over a window where nothing had the focus is given back no
/// focus when it closes (libadwaita 1.9 restores the earlier focus only when
/// there was one), so the focus stays inside the closing sheet. GTK 4.22 then
/// keeps a reference to the focused widget for a deferred move and loses it:
/// the dialog's whole widget tree stayed alive, 17 objects for a dialog with
/// one label and over 120 per `AdwShortcutsDialog`, per opening.
pub(crate) fn install() {
    if INSTALLED.replace(true) {
        return;
    }
    crate::on_every_emission("closed", |dialog: adw::Dialog, _| {
        if let Some(window) = dialog.root().and_downcast::<gtk::Window>()
            && GtkWindowExt::focus(&window).is_some_and(|focus| focus.is_ancestor(&dialog))
        {
            GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
        }
    });
}

/// Present the dialog `build` makes on `parent`, building it only the first
/// time for `parent`'s window and presenting that one again afterwards.
///
/// For a dialog that cannot be released when it closes:
/// `AdwShortcutsDialog` (libadwaita 1.9) keeps its sections, their shortcuts
/// and its filter models after disposal, so one built per opening grows the
/// program by a whole set every time. Kept, it costs one set for as long as
/// the window lives; one closed before its sheet came up cannot be shown again
/// and is built anew. A dialog that releases cleanly should be built per
/// opening instead: kept, it would cost memory while closed.
///
/// Each opening as a sheet places the focus as a [`Dialog`] does.
///
/// Kept only as a sheet: where libadwaita shows the dialog in a window of its
/// own (over a window that is not a resizable `AdwWindow`), it is built per
/// opening, since GTK refuses to show one kept dialog that way twice.
pub fn present_kept<D: IsA<adw::Dialog>>(
    parent: &impl IsA<gtk::Widget>,
    build: impl FnOnce() -> D,
) {
    let parent = parent.as_ref();
    let window = parent
        .root()
        .and_downcast::<gtk::Window>()
        .filter(|_| presents_in_window(Some(parent)));
    let Some(window) = window else {
        build().present(Some(parent));
        return;
    };
    // One key per dialog type, each written and read as that type only.
    let key = format!("big-gtk-kit-kept-{}", D::static_type().name());
    // SAFETY: `key` holds a `D` (see above).
    let kept = unsafe { window.data::<D>(&key).map(|dialog| dialog.as_ref().clone()) };
    let dialog = kept.unwrap_or_else(|| {
        let dialog = build();
        // Presented again, a dialog is given no focus and ignores Escape.
        focus_on_map(&dialog);
        let holder = window.downgrade();
        let kept_as = key.clone();
        dialog.as_ref().connect_closed(move |dialog| {
            let Some(window) = holder.upgrade().filter(|_| !sheet_came_up(dialog)) else {
                return;
            };
            // SAFETY: as above.
            let kept = unsafe { window.data::<D>(&kept_as).map(|kept| kept.as_ref().clone()) };
            // One evicted before may close again beside the one that took its place.
            if kept.is_some_and(|kept| kept.as_ref() == dialog) {
                // SAFETY: as above; the caller of the signal holds the dialog.
                drop(unsafe { window.steal_data::<D>(&kept_as) });
            }
        });
        // SAFETY: as above; the window drops it when it finalizes.
        unsafe { window.set_data(&key, dialog.clone()) };
        dialog
    });
    dialog.present(Some(parent));
}

/// Whether the content of `dialog`, which is closing, was on screen. libadwaita
/// raises the sheet when it is first mapped, some frames after it is presented,
/// and one closed before that is never raised again: it cannot be kept.
fn sheet_came_up(dialog: &adw::Dialog) -> bool {
    dialog.child().is_some_and(|child| child.is_mapped())
}

/// Whether `adw_dialog_present` on `parent` shows the dialog as a sheet inside
/// the parent's window. Only an `AdwWindow` or `AdwApplicationWindow` holds a
/// dialog host, and libadwaita gives the dialog a window of its own over a
/// window that cannot be resized.
///
/// A dialog once shown as a sheet cannot be shown in a window of its own:
/// libadwaita 1.9 sets a parent on its content, which the sheet still holds,
/// and GTK refuses it with a critical. So the pools and [`present_kept`] keep
/// only dialogs for which this holds.
pub(crate) fn presents_in_window(parent: Option<&gtk::Widget>) -> bool {
    parent
        .and_then(WidgetExt::root)
        .and_downcast::<gtk::Window>()
        .is_some_and(|window| {
            (window.is::<adw::Window>() || window.is::<adw::ApplicationWindow>())
                && window.is_resizable()
        })
}

/// What one opening of a dialog connected to it, where it is presented, and
/// which opening is current: a handle kept from an earlier one does not reach
/// it.
#[derive(Default)]
pub(crate) struct Opening {
    handlers: RefCell<Vec<glib::SignalHandlerId>>,
    controllers: RefCell<Vec<gtk::EventController>>,
    number: Cell<u64>,
    /// Closed over a window, so it is given back once it leaves it.
    closed_as_sheet: Cell<bool>,
    /// The widget this opening is presented on, held weakly; `None` for one in
    /// a window of its own.
    parent: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    /// This opening set the content width through [`Dialog`].
    content_width_set: Cell<bool>,
    /// This opening set the content height through [`Dialog`].
    content_height_set: Cell<bool>,
    /// An earlier opening set the content width, which libadwaita keeps.
    content_width_kept: Cell<bool>,
    /// An earlier opening set the content height, which libadwaita keeps.
    content_height_kept: Cell<bool>,
}

impl Opening {
    /// Start an opening presented on `parent`.
    pub(crate) fn begin(&self, parent: Option<&gtk::Widget>) {
        self.parent.replace(parent.map(ObjectExt::downgrade));
    }

    /// Where opening `number` is presented: `Some(None)` in a window of its
    /// own, `None` once that opening is over or its parent is gone.
    pub(crate) fn target(&self, number: u64) -> Option<Option<gtk::Widget>> {
        if self.number() != number {
            return None;
        }
        match self.parent.borrow().as_ref() {
            None => Some(None),
            Some(parent) => parent.upgrade().map(Some),
        }
    }

    pub(crate) fn keep(&self, handler: glib::SignalHandlerId) {
        self.handlers.borrow_mut().push(handler);
    }

    pub(crate) fn number(&self) -> u64 {
        self.number.get()
    }

    pub(crate) fn add_controller(
        &self,
        dialog: &impl IsA<gtk::Widget>,
        controller: impl IsA<gtk::EventController>,
    ) {
        let controller = controller.upcast();
        self.controllers.borrow_mut().push(controller.clone());
        dialog.add_controller(controller);
    }

    /// Disconnect what this opening connected and start the next.
    pub(crate) fn end(&self, dialog: &impl IsA<gtk::Widget>) {
        for handler in self.handlers.take() {
            dialog.disconnect(handler);
        }
        for controller in self.controllers.take() {
            dialog.remove_controller(&controller);
        }
        self.closed_as_sheet.set(false);
        self.parent.take();
        if self.content_width_set.take() {
            self.content_width_kept.set(true);
        }
        if self.content_height_set.take() {
            self.content_height_kept.set(true);
        }
        self.number.set(self.number.get() + 1);
    }
}

/// The first field in `dialog`'s content (an alert's extra child) that takes
/// typing and is shown. The content maps after the dialog, so a field counts as
/// shown when it and every parent up to the content are.
fn first_field(dialog: &adw::Dialog) -> Option<gtk::Widget> {
    let content = dialog
        .downcast_ref::<adw::AlertDialog>()
        .map_or_else(|| dialog.child(), adw::AlertDialog::extra_child)?;
    let shown = |widget: &gtk::Widget| {
        let mut inside = Some(widget.clone());
        while let Some(current) = inside {
            if !current.is_visible() || !current.is_child_visible() {
                return false;
            }
            if current == content {
                return true;
            }
            inside = current.parent();
        }
        false
    };
    crate::widget_tree::subtree(&content).find(|widget| {
        widget.is_sensitive()
            && widget
                .dynamic_cast_ref::<gtk::Editable>()
                .is_some_and(gtk::prelude::EditableExt::is_editable)
            && shown(widget)
    })
}

/// Give the keyboard, each time `dialog` opens, to the control its caller
/// focused, else its field, else its default answer, else the answer its caller
/// focused, else its first control. A destructive answer gives it to the one
/// beside it.
///
/// It is given a frame after the map, when the sheet is open and a breakpoint
/// of the content has been applied: a focus taken sooner never reaches a screen
/// reader, and the breakpoint drops it. libadwaita gives one then too, except
/// to a dialog presented again.
pub(crate) fn focus_on_map(dialog: &impl IsA<adw::Dialog>) {
    // The frames that give the focus, for the opening that asked for them.
    let waiting: Rc<Cell<Option<gtk::TickCallbackId>>> = Rc::default();
    let cancel = {
        let waiting = Rc::clone(&waiting);
        move || {
            if let Some(id) = waiting.take() {
                id.remove();
            }
        }
    };
    let cancel_closed = cancel.clone();
    dialog.as_ref().connect_closed(move |_| cancel_closed());
    let cancel_unmap = cancel.clone();
    dialog.as_ref().connect_unmap(move |_| cancel_unmap());
    dialog.as_ref().connect_map(move |dialog| {
        cancel();
        let target = dialog
            .focus()
            .filter(|focus| !focus.is::<gtk::Button>())
            .or_else(|| first_field(dialog))
            .or_else(|| {
                let default = dialog.default_widget().filter(WidgetExt::is_sensitive)?;
                if is_destructive(&default) {
                    safe_answer_beside(&default)
                } else {
                    Some(default)
                }
            })
            .or_else(|| {
                dialog
                    .focus()
                    .filter(|answer| answer.is_sensitive() && !is_destructive(answer))
            });
        dialog.set_focus(target.as_ref());
        let first = RefCell::new(FirstFocus {
            target,
            selection: None,
        });
        let frames = Cell::new(0_u8);
        let done = Rc::clone(&waiting);
        let id = dialog.add_tick_callback(move |dialog, _| {
            let frame = frames.get() + 1;
            frames.set(frame);
            let is_settled = if frame == 1 {
                first.borrow_mut().adopt_early(dialog);
                false
            } else {
                first.borrow_mut().give(dialog) && frame > 2
            };
            if !is_settled && frame < 6 {
                return glib::ControlFlow::Continue;
            }
            // Returning Break removes the callback: forget its id.
            done.take();
            glib::ControlFlow::Break
        });
        waiting.set(Some(id));
    });
}

/// What the keyboard goes to as a dialog opens.
struct FirstFocus {
    target: Option<gtk::Widget>,
    /// What the caller selected in it, which the focus given later replaces
    /// with the whole text.
    selection: Option<(i32, i32)>,
}

impl FirstFocus {
    /// Take up the focus the caller grabbed right after presenting `dialog`:
    /// off a sheet not open yet, for libadwaita to give as it opens.
    fn adopt_early(&mut self, dialog: &adw::Dialog) {
        // A window that opens focuses its first control by itself.
        if self.target.is_none() {
            spare_destructive(dialog);
        }
        let Some(early) = focus_inside(dialog) else {
            return;
        };
        self.selection = early
            .dynamic_cast_ref::<gtk::Editable>()
            .and_then(EditableExt::selection_bounds);
        if !early.is_mapped()
            && let Some(root) = dialog.root()
        {
            root.set_focus(gtk::Widget::NONE);
            dialog.set_focus(Some(&early));
        }
        self.target = Some(early);
    }

    /// Give the focus unless `dialog` holds it; whether it does now.
    fn give(&mut self, dialog: &adw::Dialog) -> bool {
        if focus_inside(dialog).is_none() {
            if let Some(target) = &self.target {
                if !target.is_mapped() {
                    return false;
                }
                if !target.grab_focus() {
                    self.target = None;
                    dialog.set_focus(gtk::Widget::NONE);
                }
            }
            if self.target.is_none() {
                dialog.grab_focus();
            }
        }
        if self.target.is_none() {
            spare_destructive(dialog);
        }
        let Some(focus) = focus_inside(dialog) else {
            return false;
        };
        if let Some((start, end)) = self.selection.take()
            && self.target.as_ref() == Some(&focus)
            && let Some(field) = focus.dynamic_cast_ref::<gtk::Editable>()
        {
            field.select_region(start, end);
        }
        true
    }
}

/// The focus of `dialog`'s window while it is in the dialog's content, which
/// the sheet around it is not.
fn focus_inside(dialog: &adw::Dialog) -> Option<gtk::Widget> {
    let content = dialog.child()?;
    dialog
        .root()?
        .focus()
        .filter(|focus| *focus == content || focus.is_ancestor(&content))
}

/// Move the keyboard off a destructive answer. With no other beside it,
/// libadwaita would take the destructive one back.
fn spare_destructive(dialog: &adw::Dialog) {
    let safe = dialog
        .focus()
        .filter(is_destructive)
        .and_then(|focus| safe_answer_beside(&focus));
    if let Some(safe) = safe {
        safe.grab_focus();
    }
}

fn is_destructive(answer: &gtk::Widget) -> bool {
    answer.has_css_class("destructive-action")
}

fn safe_answer_beside(destructive: &gtk::Widget) -> Option<gtk::Widget> {
    let answers = destructive.parent()?;
    crate::widget_tree::children(&answers).find(|answer| {
        answer.is::<gtk::Button>() && answer.is_sensitive() && !is_destructive(answer)
    })
}

/// Hand `dialog` to `give_back` once it has closed and left its window, with
/// the number of the opening that ended and whether it can be shown again: at
/// the end of its closing, or with its window. Not at `closed`, which comes as
/// the closing starts and before the `response` that closed an alert; in an
/// idle, because one closing without animation leaves before that `response`
/// too.
///
/// Only for a dialog made for [`presents_in_window`]. One that was shown in a
/// window of its own all the same (its parent's window changed) is never given
/// back: libadwaita 1.9.3 leaves its content parented to it and sets that
/// parent again at the next presentation, which GTK reports as a critical. Its
/// `force_close` says no `closed` either, and libadwaita then keeps pointing at
/// that destroyed window.
pub(crate) fn give_back_once_left<D: IsA<adw::Dialog> + IsA<gtk::Widget>>(
    dialog: &D,
    opening: &Rc<Opening>,
    give_back: impl Fn(D, u64, bool) + 'static,
) {
    let closing = Rc::clone(opening);
    let came_up = Rc::new(Cell::new(false));
    let seen = Rc::clone(&came_up);
    dialog
        .upcast_ref::<adw::Dialog>()
        .connect_closed(move |dialog| {
            let windowed =
                WidgetExt::parent(dialog).is_some_and(|parent| parent.is::<gtk::Window>());
            closing.closed_as_sheet.set(!windowed);
            seen.set(sheet_came_up(dialog));
        });
    let give_back = Rc::new(give_back);
    let leaving = Rc::clone(opening);
    dialog.connect_notify_local(Some("parent"), move |dialog, _| {
        if WidgetExt::parent(dialog).is_some() || !leaving.closed_as_sheet.get() {
            return;
        }
        // Held from here: the window was its last owner.
        let (dialog, opening) = (dialog.clone(), Rc::clone(&leaving));
        let (give_back, came_up) = (Rc::clone(&give_back), came_up.get());
        let number = opening.number();
        glib::idle_add_local_once(move || {
            if WidgetExt::parent(&dialog).is_none() && opening.number() == number {
                give_back(dialog, number, came_up);
            }
        });
    });
}

/// An `AdwDialog` made for the widget it is presented on. For a parent inside
/// an `AdwWindow` or `AdwApplicationWindow`, where it shows as a sheet, it is
/// taken from those already made, or made when none is free, and it goes back
/// once it has closed and left its window, with its child, the handlers and
/// controllers added through it and what was set on it gone. For no parent, or
/// any other, it is made for this opening alone and released with the window
/// libadwaita makes for it. It derefs to the `adw::Dialog`;
/// [`present`](Self::present) shows it on the parent it was made for.
///
/// A `Dialog` kept past its closing may hold the dialog while it shows
/// something else: its [`close`](Self::close) then does nothing, and a
/// [`WeakDialog`] stops upgrading. Everything else reached through the
/// deref acts on whatever the dialog shows now.
///
/// Each opening as a sheet puts the focus on the field set as the dialog's
/// focus, else on the first shown field that takes typing, else on the
/// default widget while it can be pressed; a button set as the focus is passed
/// over, as libadwaita sets one itself, and so is a `destructive-action` button
/// with another beside it.
///
/// Content sizes go through [`Self::set_content_width`],
/// [`Self::set_content_height`] or [`Self::builder`]: [`present`](Self::present)
/// may replace one set on the `adw::Dialog` itself.
#[derive(Clone)]
pub struct Dialog {
    dialog: adw::Dialog,
    opening: Rc<Opening>,
    number: u64,
}

/// A weak reference to one opening of a [`Dialog`].
#[derive(Clone)]
pub struct WeakDialog {
    dialog: glib::WeakRef<adw::Dialog>,
    opening: Rc<Opening>,
    number: u64,
}

impl WeakDialog {
    /// The dialog while it still shows the opening this was taken from.
    pub fn upgrade(&self) -> Option<Dialog> {
        (self.opening.number() == self.number)
            .then(|| self.dialog.upgrade())
            .flatten()
            .map(|dialog| Dialog {
                dialog,
                opening: Rc::clone(&self.opening),
                number: self.number,
            })
    }
}

thread_local! {
    /// Dialogs closed and ready to show again: as many as were ever open at once.
    static FREE: RefCell<Vec<Dialog>> = const { RefCell::new(Vec::new()) };
}

impl Dialog {
    /// An empty dialog to present on `parent`, as `adw::Dialog::new`; `None`
    /// presents it in a window of its own. `parent` has to be in its window
    /// already: that window decides whether the dialog is reused.
    pub fn new(parent: Option<&impl IsA<gtk::Widget>>) -> Self {
        let parent = parent.map(AsRef::as_ref);
        let dialog = if presents_in_window(parent) {
            FREE.with_borrow_mut(Vec::pop)
                .unwrap_or_else(|| Self::make(true))
        } else {
            Self::make(false)
        };
        dialog.opening.begin(parent);
        Self {
            number: dialog.opening.number(),
            ..dialog
        }
    }

    fn make(pooled: bool) -> Self {
        #[expect(clippy::disallowed_methods, reason = "the one place dialogs are made")]
        let dialog = adw::Dialog::new();
        let opening = Rc::<Opening>::default();
        if pooled {
            focus_on_map(&dialog);
            let kept = Rc::clone(&opening);
            give_back_once_left(&dialog, &opening, move |dialog, number, reusable| {
                Dialog {
                    dialog,
                    opening: Rc::clone(&kept),
                    number,
                }
                .give_back(reusable);
            });
        }
        Self {
            dialog,
            opening,
            number: 0,
        }
    }

    /// As `adw::Dialog::builder`, for the properties a dialog here sets, to
    /// present on `parent` (see [`Self::new`]).
    pub fn builder(parent: Option<&impl IsA<gtk::Widget>>) -> DialogBuilder {
        DialogBuilder {
            parent: parent.map(|parent| parent.as_ref().clone()),
            ..DialogBuilder::default()
        }
    }

    /// Show this opening on the parent it was made for; nothing once the
    /// parent is gone or the dialog shows another opening.
    pub fn present(&self) {
        let Some(parent) = self.opening.target(self.number) else {
            return;
        };
        self.dialog.present(parent.as_ref());
        // libadwaita resolves a content size when it is set, `-1` included,
        // against the child of that moment, and keeps it for later openings.
        // A size an earlier opening set and this one did not is measured
        // again here, with the child in its sheet and styled as it shows; one
        // never set follows the child.
        let opening = &self.opening;
        if opening.content_width_kept.get() && !opening.content_width_set.get() {
            self.dialog.set_content_width(-1);
        }
        if opening.content_height_kept.get() && !opening.content_height_set.get() {
            self.dialog.set_content_height(-1);
        }
    }

    /// As `AdwDialogExt::set_content_width`, when the dialog still shows this
    /// opening. [`Self::present`] sizes the dialog to its child where the
    /// opening sets no size.
    pub fn set_content_width(&self, width: i32) {
        if self.is_current() {
            self.opening.content_width_set.set(true);
            self.dialog.set_content_width(width);
        }
    }

    /// As `AdwDialogExt::set_content_height`, when the dialog still shows this
    /// opening. [`Self::present`] sizes the dialog to its child where the
    /// opening sets no size.
    pub fn set_content_height(&self, height: i32) {
        if self.is_current() {
            self.opening.content_height_set.set(true);
            self.dialog.set_content_height(height);
        }
    }

    /// Forget this opening and, when `reusable`, wait for the next.
    fn give_back(self, reusable: bool) {
        let dialog = &self.dialog;
        self.opening.end(dialog);
        dialog.set_child(gtk::Widget::NONE);
        dialog.set_default_widget(gtk::Widget::NONE);
        dialog.set_title("");
        dialog.set_follows_content_size(false);
        dialog.set_can_close(true);
        dialog.set_presentation_mode(adw::DialogPresentationMode::Auto);
        if reusable {
            FREE.with_borrow_mut(|free| free.push(self));
        }
    }

    /// The dialog itself, for what takes an `adw::Dialog`.
    pub fn dialog(&self) -> &adw::Dialog {
        &self.dialog
    }

    /// Whether the dialog still shows this opening.
    pub fn is_current(&self) -> bool {
        self.opening.number() == self.number
    }

    /// A weak reference to this opening, as `ObjectExt::downgrade`.
    pub fn downgrade(&self) -> WeakDialog {
        WeakDialog {
            dialog: self.dialog.downgrade(),
            opening: Rc::clone(&self.opening),
            number: self.number,
        }
    }

    /// As `AdwDialogExt::close`, when the dialog still shows this opening.
    pub fn close(&self) -> bool {
        self.is_current() && self.dialog.close()
    }

    /// As `AdwDialogExt::force_close`, when the dialog still shows this opening.
    pub fn force_close(&self) {
        if self.is_current() {
            self.dialog.force_close();
        }
    }

    /// As `AdwDialogExt::connect_closed`, disconnected when the dialog has
    /// left its window.
    pub fn connect_closed<F: Fn(&adw::Dialog) + 'static>(&self, f: F) {
        self.opening.keep(self.dialog.connect_closed(f));
    }

    /// As `WidgetExt::add_controller`, removed when the dialog has left its
    /// window.
    pub fn add_controller(&self, controller: impl IsA<gtk::EventController>) {
        self.opening.add_controller(&self.dialog, controller);
    }
}

impl Deref for Dialog {
    type Target = adw::Dialog;

    fn deref(&self) -> &adw::Dialog {
        &self.dialog
    }
}

/// [`Dialog::builder`]: what `adw::Dialog::builder` was used for.
#[derive(Default)]
#[must_use = "a dialog is made by `build`"]
pub struct DialogBuilder {
    parent: Option<gtk::Widget>,
    title: Option<glib::GString>,
    content_width: Option<i32>,
    content_height: Option<i32>,
    child: Option<gtk::Widget>,
}

impl DialogBuilder {
    /// The title, as `adw::Dialog`'s `title`.
    pub fn title(mut self, title: impl Into<glib::GString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// The width it asks for, as `adw::Dialog`'s `content-width`.
    pub fn content_width(mut self, width: i32) -> Self {
        self.content_width = Some(width);
        self
    }

    /// The height it asks for, as `adw::Dialog`'s `content-height`.
    pub fn content_height(mut self, height: i32) -> Self {
        self.content_height = Some(height);
        self
    }

    /// Its content, as `adw::Dialog`'s `child`.
    pub fn child(mut self, child: &impl IsA<gtk::Widget>) -> Self {
        self.child = Some(child.clone().upcast());
        self
    }

    /// The dialog [`Dialog::new`] makes, with these properties set.
    pub fn build(self) -> Dialog {
        let dialog = Dialog::new(self.parent.as_ref());
        if let Some(title) = &self.title {
            dialog.set_title(title);
        }
        if let Some(width) = self.content_width {
            dialog.set_content_width(width);
        }
        if let Some(height) = self.content_height {
            dialog.set_content_height(height);
        }
        dialog.set_child(self.child.as_ref());
        dialog
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::testing::{init, pump, watch};

    /// A dialog asked again as a sheet, with nothing to type in and no
    /// default widget, opens with the keyboard on its first control, as the
    /// first opening does, not on the sheet around it.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn reused_sheet_focuses_its_control() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let window = adw::Window::new();
        window.present();
        let mut shown = Vec::new();
        for round in 0..3 {
            let go = gtk::Button::with_label("Go");
            let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
            content.append(&crate::window_handle::header_bar(adw::HeaderBar::builder()));
            content.append(&gtk::Label::new(Some("Ready")));
            content.append(&go);
            let dialog = Dialog::builder(Some(&window)).child(&content).build();
            dialog.present();
            for _ in 0..10 {
                pump();
            }
            let focus = GtkWindowExt::focus(&window);
            assert_eq!(
                focus.as_ref().map(|focus| focus.type_().name()),
                Some("GtkButton"),
                "round {round}"
            );
            assert!(
                focus.is_some_and(|focus| focus == go),
                "round {round}: the button"
            );
            shown.push(dialog.dialog().clone());
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            pump();
        }
        assert!(
            shown.windows(2).all(|pair| pair[0] == pair[1]),
            "one dialog asked"
        );
        window.destroy();
        pump();
    }

    /// A default answer that destroys leaves the keyboard on the other one.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn destructive_default_never_focused() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let window = adw::Window::new();
        window.present();
        let keep = gtk::Button::with_label("Keep");
        let delete = gtk::Button::with_label("Delete");
        delete.add_css_class("destructive-action");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.append(&delete);
        content.append(&keep);
        let dialog = Dialog::builder(Some(&window)).child(&content).build();
        dialog.set_default_widget(Some(&delete));
        let focused = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&focused);
        let handler = window.connect_focus_widget_notify(move |window| {
            seen.borrow_mut().extend(GtkWindowExt::focus(window));
        });
        dialog.present();
        for _ in 0..10 {
            pump();
        }
        assert!(GtkWindowExt::focus(&window).is_some_and(|focus| focus == keep));
        assert!(!focused.borrow().contains(delete.upcast_ref()));
        window.disconnect(handler);
        window.destroy();
        pump();
    }

    /// The answer the caller focused keeps the keyboard before a control that
    /// comes first, at each opening of the dialog they share.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn focused_answer_keeps_the_keyboard() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let window = adw::Window::new();
        window.present();
        for round in 0..2 {
            let forever = gtk::Switch::new();
            let keep = gtk::Button::with_label("Keep");
            let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
            content.append(&forever);
            content.append(&keep);
            let dialog = Dialog::builder(Some(&window)).child(&content).build();
            dialog.set_focus(Some(&keep));
            dialog.present();
            for _ in 0..10 {
                pump();
            }
            assert!(
                GtkWindowExt::focus(&window).is_some_and(|focus| focus == keep),
                "round {round}"
            );
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            pump();
        }
        window.destroy();
        pump();
    }

    /// What the caller selects in a field as the dialog opens stays selected, in
    /// that field alone.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn early_selection_stays_in_its_field() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let window = adw::Window::new();
        window.present();
        for moves_on in [false, true] {
            let [name, copy] = ["report.txt", "report copy.txt"]
                .map(|text| gtk::Entry::builder().text(text).build());
            let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
            content.append(&name);
            content.append(&copy);
            let dialog = Dialog::builder(Some(&window)).child(&content).build();
            dialog.present();
            name.grab_focus();
            name.select_region(0, 6);
            if moves_on {
                let (dialog, copy) = (dialog.dialog().clone(), copy.clone());
                let frames = Cell::new(0);
                dialog.add_tick_callback(move |_, _| {
                    frames.set(frames.get() + 1);
                    if frames.get() == 2 {
                        copy.grab_focus();
                        copy.select_region(7, 11);
                    }
                    glib::ControlFlow::from(frames.get() < 2)
                });
            }
            for _ in 0..10 {
                pump();
            }
            let (field, selected) = if moves_on {
                (&copy, (7, 11))
            } else {
                (&name, (0, 6))
            };
            assert!(
                GtkWindowExt::focus(&window).is_some_and(|focus| focus.is_ancestor(field)),
                "{moves_on}"
            );
            assert_eq!(field.selection_bounds(), Some(selected), "{moves_on}");
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            pump();
        }
        window.destroy();
        pump();
    }

    /// A default answer that waits for a choice leaves the keyboard on the choice.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn waiting_default_is_passed_over() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let window = adw::Window::new();
        window.present();
        for round in 0..2 {
            let choice = gtk::CheckButton::with_label("This one");
            let go = gtk::Button::with_label("Go");
            go.set_sensitive(false);
            let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
            content.append(&choice);
            content.append(&go);
            let dialog = Dialog::builder(Some(&window)).child(&content).build();
            dialog.set_default_widget(Some(&go));
            dialog.present();
            for _ in 0..10 {
                pump();
            }
            assert!(
                GtkWindowExt::focus(&window).is_some_and(|focus| focus == choice),
                "round {round}"
            );
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            pump();
        }
        window.destroy();
        pump();
    }

    /// One dialog shows every opening, each with only its own child and
    /// handlers, and lets go of what the last one showed.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn reused_dialog_forgets_last_opening() {
        init();
        install();
        let window = adw::Window::new();
        window.present();
        let dialogs = Rc::new(std::cell::RefCell::new(Vec::<adw::Dialog>::new()));
        let closed = Rc::new(Cell::new(0));
        let children = Rc::new(Cell::new(0));
        let mut controllers = None;
        for _ in 0..25 {
            let child = gtk::Label::new(Some("hello"));
            watch(&child, &children);
            let dialog = Dialog::builder(Some(&window))
                .title("Properties")
                .content_width(300)
                .child(&child)
                .build();
            let counted = closed.clone();
            dialog.connect_closed(move |_| counted.set(counted.get() + 1));
            controllers.get_or_insert(dialog.observe_controllers().n_items());
            dialog.add_controller(gtk::EventControllerKey::new());
            if !dialogs.borrow().contains(dialog.dialog()) {
                dialogs.borrow_mut().push(dialog.dialog().clone());
            }
            dialog.present();
            pump();
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            drop((dialog, child));
            pump();
        }
        window.destroy();
        pump();
        assert_eq!(dialogs.borrow().len(), 1, "one dialog showed them all");
        assert_eq!(closed.get(), 25, "each handler ran once");
        assert_eq!(children.get(), 25, "every child let go");
        assert_eq!(
            Some(dialogs.borrow()[0].observe_controllers().n_items()),
            controllers,
            "every controller removed"
        );
    }

    /// The tree of a dialog closed over a window with no focus, finalized.
    #[gtk::test]
    #[ignore = "needs a display"]
    #[expect(
        clippy::disallowed_methods,
        reason = "a dialog made per opening is what this proves releases"
    )]
    fn dialogs_closed_without_earlier_focus_finalize() {
        init();
        install();
        let window = adw::Window::builder()
            .default_width(800)
            .default_height(600)
            .build();
        window.present();
        pump();
        let finalized = Rc::new(Cell::new(0));
        for _ in 0..25 {
            let entry = gtk::Entry::new();
            watch(&entry, &finalized);
            let dialog = adw::Dialog::builder().child(&entry).build();
            dialog.present(Some(&window));
            pump();
            entry.grab_focus();
            pump();
            dialog.force_close();
            drop((entry, dialog));
            pump();
        }
        window.destroy();
        assert_eq!(finalized.get(), 25);
    }

    /// Each opening of one reused dialog is as large as its child asks, or as
    /// the opening sets, before or after giving it its child.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn reused_dialog_sized_per_opening() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let window = adw::Window::builder()
            .default_width(1000)
            .default_height(900)
            .build();
        window.present();
        pump();
        let mut dialogs = Vec::<adw::Dialog>::new();
        let openings = [
            (None, None, (500, 400)),
            (None, None, (500, 400)),
            (Some((300, 250)), None, (300, 250)),
            (None, None, (500, 400)),
            (None, Some(300), (300, 400)),
        ];
        for (set, width_after_child, size) in openings {
            // Small at its minimum, large at its natural size, as a list is.
            let child = gtk::ScrolledWindow::builder()
                .child(
                    &gtk::Box::builder()
                        .width_request(500)
                        .height_request(400)
                        .build(),
                )
                .propagate_natural_width(true)
                .propagate_natural_height(true)
                .build();
            let mut builder = Dialog::builder(Some(&window)).child(&child);
            if let Some((width, height)) = set {
                builder = builder.content_width(width).content_height(height);
            }
            let dialog = builder.build();
            if let Some(width) = width_after_child {
                dialog.set_content_width(width);
            }
            dialogs.push(dialog.dialog().clone());
            dialog.present();
            pump();
            assert_eq!(
                (child.width(), child.height()),
                size,
                "{set:?} {width_after_child:?}"
            );
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            pump();
        }
        window.destroy();
        dialogs.dedup();
        assert_eq!(dialogs.len(), 1, "one dialog showed them all");
    }

    /// A dialog is measured in its sheet, under its window's style, the first
    /// time and when reused after an opening that set its size.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn dialog_measured_in_its_sheet() {
        init();
        install();
        FREE.with_borrow_mut(Vec::clear);
        let sheet = crate::css::DisplaySheet::new(gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        sheet.load(
            &gtk::gdk::Display::default().expect("a display"),
            "window.big-gtk-kit-large label { font-size: 40px; }",
        );
        let window = adw::Window::builder()
            .default_width(1000)
            .default_height(900)
            .css_classes(["big-gtk-kit-large"])
            .build();
        window.present();
        pump();
        for set in [None, Some((300, 250)), None] {
            // Narrower than its natural width only when it wraps.
            let child = gtk::Label::builder()
                .label("Measured where it is shown")
                .wrap(true)
                .build();
            let mut builder = Dialog::builder(Some(&window)).child(&child);
            if let Some((width, height)) = set {
                builder = builder.content_width(width).content_height(height);
            }
            let dialog = builder.build();
            dialog.present();
            pump();
            if set.is_none() {
                let (_, natural, _, _) = child.measure(gtk::Orientation::Horizontal, -1);
                assert!(child.width() >= natural, "{} < {natural}", child.width());
            }
            dialog.close();
            while dialog.parent().is_some() {
                pump();
            }
            pump();
        }
        sheet.release();
        window.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn kept_dialog_built_once_per_window() {
        init();
        let window = adw::Window::new();
        window.present();
        pump();
        let built = Rc::new(Cell::new(0));
        for _ in 0..5 {
            let count = built.clone();
            present_kept(&window, || {
                count.set(count.get() + 1);
                adw::ShortcutsDialog::new()
            });
            pump();
            if let Some(dialog) = window.visible_dialog() {
                dialog.force_close();
            }
            pump();
        }
        assert_eq!(built.get(), 1);
        let finalized = Rc::new(Cell::new(0));
        // SAFETY: the key and type `present_kept` uses for this dialog type.
        let kept =
            unsafe { window.data::<adw::ShortcutsDialog>("big-gtk-kit-kept-AdwShortcutsDialog") };
        // SAFETY: as above.
        let kept = kept
            .map(|dialog| unsafe { dialog.as_ref() }.clone())
            .expect("kept");
        watch(&kept, &finalized);
        drop(kept);
        window.destroy();
        drop(window);
        pump();
        assert_eq!(finalized.get(), 1, "the kept dialog outlived its window");
    }

    /// One closed before its sheet came up shows its content at the next
    /// opening.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn dialog_closed_early_shows_again() {
        init();
        install();
        for frames in 0..4 {
            for kept in [true, false] {
                FREE.with_borrow_mut(Vec::clear);
                let window = adw::Window::builder()
                    .default_width(900)
                    .default_height(700)
                    .content(&gtk::Button::with_label("Behind"))
                    .build();
                window.present();
                pump();
                let made = RefCell::new(None);
                let open = || {
                    if kept {
                        present_kept(&window, adw::ShortcutsDialog::new);
                    } else {
                        let content = gtk::Label::new(Some("Ready"));
                        let dialog = Dialog::builder(Some(&window)).child(&content).build();
                        dialog.present();
                        made.replace(Some(dialog));
                    }
                    window.visible_dialog().expect("a dialog")
                };
                let first = open();
                let seen = Rc::new(Cell::new(0));
                let count = Rc::clone(&seen);
                window.add_tick_callback(move |_, _| {
                    count.set(count.get() + 1);
                    glib::ControlFlow::Continue
                });
                while seen.get() < frames {
                    glib::MainContext::default().iteration(true);
                }
                first.close();
                for _ in 0..10 {
                    pump();
                }
                assert!(
                    made.take()
                        .is_none_or(|dialog| !dialog.is_current() && dialog.child().is_none()),
                    "closed after {frames} frames: the opening goes on"
                );
                let again = open();
                for _ in 0..10 {
                    pump();
                }
                assert!(
                    again.child().is_some_and(|child| child.is_mapped()),
                    "closed after {frames} frames, kept {kept}: the content is hidden"
                );
                if kept {
                    first.force_close();
                    again.close();
                    for _ in 0..10 {
                        pump();
                    }
                    assert_eq!(open(), again, "closed after {frames} frames: built again");
                }
                window.destroy();
                pump();
            }
        }
    }

    /// Without the focus inside it a dialog does not answer Escape.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn kept_dialog_reopens_focused() {
        init();
        let window = adw::Window::builder()
            .default_width(900)
            .default_height(700)
            .content(&gtk::Button::with_label("Behind"))
            .build();
        window.present();
        pump();
        for round in 0..3 {
            present_kept(&window, || {
                let shortcuts = adw::ShortcutsDialog::new();
                let section = adw::ShortcutsSection::new(Some("Photo"));
                section.add(adw::ShortcutsItem::new("Take a photo", "space"));
                shortcuts.add(section);
                shortcuts
            });
            let dialog = window.visible_dialog().expect("the kept dialog");
            for _ in 0..10 {
                pump();
            }
            let focus = GtkWindowExt::focus(&window);
            assert!(
                focus
                    .as_ref()
                    .is_some_and(|focus| focus.is_ancestor(&dialog)),
                "round {round}: the focus is on {focus:?}"
            );
            dialog.close();
            while dialog.is_mapped() {
                pump();
            }
        }
        window.destroy();
    }

    /// A dialog libadwaita shows in a window of its own is built per opening:
    /// one kept and shown that way again is refused by GTK with a critical.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn kept_dialog_only_as_sheet() {
        init();
        let window = adw::Window::new();
        window.present();
        pump();
        let built = Rc::new(Cell::new(0));
        // Over a plain window, over one that cannot be resized, then back as a
        // sheet, where the dialog kept before is shown again.
        let plain = gtk::Window::new();
        plain.present();
        pump();
        for (parent, resizable, total) in [
            (plain.upcast_ref::<gtk::Widget>(), true, 1),
            (plain.upcast_ref(), true, 2),
            (window.upcast_ref(), true, 3),
            (window.upcast_ref(), false, 4),
            (window.upcast_ref(), false, 5),
            (window.upcast_ref(), true, 5),
        ] {
            window.set_resizable(resizable);
            let (count, last) = (built.clone(), Rc::new(RefCell::new(None)));
            let made = last.clone();
            present_kept(parent, move || {
                count.set(count.get() + 1);
                let dialog = adw::ShortcutsDialog::new();
                made.replace(Some(dialog.clone().upcast::<adw::Dialog>()));
                dialog
            });
            pump();
            assert_eq!(built.get(), total);
            let made = last.take();
            if let Some(dialog) = window.visible_dialog().or(made) {
                dialog.force_close();
            }
            pump();
        }
        plain.destroy();
        window.destroy();
    }
}
