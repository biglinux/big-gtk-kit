// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Windows that go on after the graphics driver loses one of their frames.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gdk4_wayland::prelude::WaylandSurfaceExtManual;
use gtk::prelude::*;
use gtk::{cairo, gdk, glib};

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    /// The surface that drew last.
    static LAST: RefCell<Option<Rc<Watch>>> = const { RefCell::new(None) };
}

/// `Rc<Watch>` on a surface that drew.
const WATCH_KEY: &str = "big-gtk-kit-lost-frame";
/// How long a drawn frame may go unanswered: more than the one second at which
/// compositors still answer a covered window.
const PATIENCE: Duration = Duration::from_secs(2);
/// How long a surface asked to draw may take to do it.
const DRAWS_WITHIN: Duration = Duration::from_secs(1);

/// What is known of a surface's last frame.
struct Watch {
    drawn: Cell<Instant>,
    /// The frame of its clock it drew in: the clock's address and its count.
    frame: Cell<(usize, i64)>,
    /// Whether another surface drew in that frame. A popup has its parent's clock, which
    /// takes the answer to either of them as the frame's.
    shared: Cell<bool>,
    /// Whether it was asked to draw since, and has not.
    asked: Cell<bool>,
    /// Whether it drew that frame because it was asked to.
    obeyed: Cell<bool>,
    /// Whether the next frame draws the whole surface.
    whole: Cell<bool>,
    /// Whether a timer checks for the answer.
    waiting: Cell<bool>,
}

/// Bring back a window that waits for the answer to a frame never sent. Called by
/// [`crate::install`].
///
/// GDK asks the compositor for a frame callback, hands the frame to the driver, and
/// draws nothing more until the callback comes. NVIDIA's driver, short of memory,
/// drops the frame without the commit that would send that request, and still reports
/// success (`egl-wayland2` 1.0.3, driver 620.85): the window neither draws nor follows
/// a resize again (GTK 4.24). A commit alone sends the request. A window that waits
/// because it is not seen gets that commit once too, and draws whole when it is seen.
/// One that lost its very first frame stays out: compositors answer what they show.
pub(crate) fn install() {
    if INSTALLED.replace(true) {
        return;
    }
    crate::on_every_emission("render", |surface: gdk::Surface, parameters| {
        if !surface.is::<gdk4_wayland::WaylandSurface>() {
            return;
        }
        let watch = watch_of(&surface);
        watch.draws_in(&surface.frame_clock());
        if watch.whole.take()
            && let Some(Ok(region)) = parameters.first().map(glib::Value::get::<cairo::Region>)
        {
            // GTK redraws this region besides what changed since the frame it believes
            // shown.
            let whole = cairo::RectangleInt::new(0, 0, surface.width(), surface.height());
            if let Err(error) = region.union_rectangle(&whole) {
                log::warn!("a window that lost a frame is not drawn whole: {error}");
            }
        }
        if !watch.waiting.replace(true) {
            check_after(&surface, PATIENCE);
        }
    });
}

impl Watch {
    fn draws_in(self: &Rc<Self>, clock: &gdk::FrameClock) {
        self.drawn.set(Instant::now());
        self.frame
            .set((clock.as_ptr() as usize, clock.frame_counter()));
        self.obeyed.set(self.asked.take());
        let last = LAST.replace(Some(Rc::clone(self)));
        let sharer = last.filter(|last| !Rc::ptr_eq(last, self) && last.frame == self.frame);
        self.shared.set(sharer.is_some());
        if let Some(sharer) = sharer {
            sharer.shared.set(true);
        }
    }

    /// Whether the last frame waits for no answer: `clock` has it, or the surface, asked
    /// to draw, drew. What that one frame may show for the first time is not watched: with
    /// nothing new in it, GTK 4.22 never calls it complete.
    fn is_answered(&self, clock: &gdk::FrameClock) -> bool {
        let (_, frame) = self.frame.get();
        let complete = || {
            clock
                .timings(frame)
                .is_some_and(|frame| frame.is_complete())
        };
        self.obeyed.get() || (!self.shared.get() && complete())
    }
}

fn watch_of(surface: &gdk::Surface) -> Rc<Watch> {
    // SAFETY: WATCH_KEY holds an `Rc<Watch>` (see its definition).
    if let Some(watch) = unsafe { surface.data::<Rc<Watch>>(WATCH_KEY) } {
        // SAFETY: the surface keeps the data while it lives, and it is not replaced.
        return Rc::clone(unsafe { watch.as_ref() });
    }
    let watch = Rc::new(Watch {
        drawn: Cell::new(Instant::now()),
        frame: Cell::new((0, 0)),
        shared: Cell::new(false),
        asked: Cell::new(false),
        obeyed: Cell::new(false),
        whole: Cell::new(false),
        waiting: Cell::new(false),
    });
    // SAFETY: as above.
    unsafe { surface.set_data(WATCH_KEY, Rc::clone(&watch)) };
    watch
}

fn check_after(surface: &gdk::Surface, time: Duration) {
    let surface = surface.downgrade();
    let seconds = time.as_secs_f32().ceil() as u32;
    glib::timeout_add_seconds_local_once(seconds, move || {
        if let Some(surface) = surface.upgrade() {
            check(&surface);
        }
    });
}

/// End the watch of a surface whose last frame was answered. Where that is not known,
/// ask it to draw: only one that waits for an answer does not.
fn check(surface: &gdk::Surface) {
    let watch = watch_of(surface);
    // A destroyed surface, which is not mapped, has no clock.
    if !surface.is_mapped() || watch.is_answered(&surface.frame_clock()) {
        watch.waiting.set(false);
        watch.asked.set(false);
        return;
    }
    let rest = PATIENCE.saturating_sub(watch.drawn.get().elapsed());
    if !rest.is_zero() {
        check_after(surface, rest);
        return;
    }
    if !watch.asked.replace(true) {
        surface.queue_render();
        check_after(surface, DRAWS_WITHIN);
        return;
    }
    watch.asked.set(false);
    watch.waiting.set(false);
    watch.whole.set(commit(surface));
}

/// Send `surface`'s waiting requests, as `wl_surface_commit` does; whether it could.
fn commit(surface: &gdk::Surface) -> bool {
    const WL_SURFACE_COMMIT: u32 = 6;
    let raw = surface
        .downcast_ref::<gdk4_wayland::WaylandSurface>()
        .and_then(WaylandSurfaceExtManual::wl_surface_raw);
    let Some(raw) = raw else {
        return false;
    };
    // Looked up where GDK loaded it: linked here, the library would come ahead of
    // gtk4-layer-shell, which has to be found first.
    // SAFETY: a NUL-terminated name.
    let marshal = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"wl_proxy_marshal".as_ptr()) };
    if marshal.is_null() {
        return false;
    }
    // SAFETY: libwayland-client's `wl_proxy_marshal`, of this type.
    let marshal = unsafe {
        std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, u32, ...)>(marshal)
    };
    log::info!("a window's last frame has no answer yet; its request is sent again");
    // SAFETY: `raw` is the live `wl_surface` of `surface`; the request takes no argument.
    unsafe { marshal(raw.as_ptr(), WL_SURFACE_COMMIT) };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    type SwapBuffers = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;

    // The function pointer through which GTK calls `eglSwapBuffers`.
    #[link(name = "epoxy")]
    unsafe extern "C" {
        #[link_name = "epoxy_eglSwapBuffers"]
        static mut SWAP_BUFFERS: SwapBuffers;
    }

    thread_local! {
        static DRIVER: Cell<Option<SwapBuffers>> = const { Cell::new(None) };
        static LOSES_NEXT: Cell<bool> = const { Cell::new(false) };
        static SHOWN: Cell<u32> = const { Cell::new(0) };
    }

    /// Reports a frame shown and sends nothing when told to, as the NVIDIA driver does.
    unsafe extern "C" fn swap(display: *mut c_void, surface: *mut c_void) -> u32 {
        if LOSES_NEXT.take() {
            return 1;
        }
        SHOWN.set(SHOWN.get() + 1);
        let driver = DRIVER.get().expect("`start` keeps the driver's own");
        // SAFETY: the driver's function, with the arguments GTK gave for it.
        unsafe { driver(display, surface) }
    }

    fn start() {
        if DRIVER.get().is_some() {
            return;
        }
        gtk::init().expect("a display");
        install();
        // The pointer leads to the driver from the first frame on.
        assert!(Drawing::window().draws(1, Duration::from_secs(5)));
        // SAFETY: only this thread draws, and `swap` has the pointer's type.
        let driver = unsafe { std::ptr::replace(&raw mut SWAP_BUFFERS, swap) };
        DRIVER.set(Some(driver));
    }

    /// Whether `done` became true within `time`.
    fn run_until(time: Duration, done: impl Fn() -> bool) -> bool {
        let end = Instant::now() + time;
        while !done() {
            if Instant::now() > end {
                return false;
            }
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    #[derive(Default)]
    struct Frames {
        drawn: Cell<u32>,
        /// Black or white.
        shade: Cell<bool>,
        /// Whether the last one was asked to draw the whole surface.
        whole: Cell<bool>,
        /// Whether the driver loses the next one.
        loses: Cell<bool>,
    }

    /// A surface of one color.
    struct Drawing {
        surface: gdk::Surface,
        renderer: gtk::gsk::GLRenderer,
        frames: Rc<Frames>,
    }

    impl Drawing {
        fn window() -> Self {
            let display = gdk::Display::default().expect("a display");
            let drawing = Self::on(gdk::Surface::new_toplevel(&display));
            let toplevel = drawing.surface.clone().downcast::<gdk::Toplevel>();
            let toplevel = toplevel.expect("a toplevel");
            toplevel.connect_compute_size(|_, size| size.set_size(200, 200));
            toplevel.present(&gdk::ToplevelLayout::new());
            drawing
        }

        fn popup(&self) -> Self {
            let drawing = Self::on(gdk::Surface::new_popup(&self.surface, false));
            let popup = drawing.surface.clone().downcast::<gdk::Popup>();
            let anchor = gdk::Rectangle::new(0, 0, 10, 10);
            let below = (gdk::Gravity::South, gdk::Gravity::North);
            let layout = gdk::PopupLayout::new(&anchor, below.0, below.1);
            assert!(popup.expect("a popup").present(100, 100, &layout));
            drawing
        }

        fn on(surface: gdk::Surface) -> Self {
            let renderer = gtk::gsk::GLRenderer::new();
            renderer.realize(Some(&surface)).expect("a GL renderer");
            let frames = Rc::new(Frames::default());
            surface.connect_render(glib::clone!(
                #[strong]
                frames,
                #[strong]
                renderer,
                move |surface, region| {
                    frames.drawn.set(frames.drawn.get() + 1);
                    let (width, height) = (surface.width(), surface.height());
                    let all = cairo::RectangleInt::new(0, 0, width, height);
                    let whole = region.contains_rectangle(&all) == cairo::RegionOverlap::In;
                    frames.whole.set(whole);
                    let shade = f32::from(u8::from(frames.shade.get()));
                    let color = gdk::RGBA::new(shade, shade, shade, 1.0);
                    let bounds = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                    let node = gtk::gsk::ColorNode::new(&color, &bounds);
                    LOSES_NEXT.set(frames.loses.take());
                    renderer.render(&node, Some(region));
                    assert!(!LOSES_NEXT.take(), "no frame to lose");
                    true
                }
            ));
            Self {
                surface,
                renderer,
                frames,
            }
        }

        /// Ask for a frame of the other color.
        fn change(&self) {
            self.frames.shade.set(!self.frames.shade.get());
            self.surface.queue_render();
        }

        fn close(&self) {
            if !self.surface.is_destroyed() {
                self.renderer.unrealize();
                // `gdk_surface_destroy` takes the caller's reference.
                std::mem::forget(self.surface.clone());
                self.surface.destroy();
            }
        }

        fn drawn(&self) -> u32 {
            self.frames.drawn.get()
        }

        /// Whether the surface draws `frames` changes within `time`, one at a time.
        fn draws(&self, frames: u32, time: Duration) -> bool {
            let end = Instant::now() + time;
            (0..frames).all(|_| {
                let drawn = self.drawn();
                self.change();
                run_until(end.saturating_duration_since(Instant::now()), || {
                    self.drawn() > drawn
                })
            })
        }

        /// Both draw a change; whether in one frame of their clock.
        fn changes_with(&self, other: &Self) -> bool {
            let drawn = (self.drawn(), other.drawn());
            self.change();
            other.change();
            assert!(run_until(Duration::from_secs(5), || {
                self.drawn() > drawn.0 && other.drawn() > drawn.1
            }));
            watch_of(&self.surface).shared.get()
        }

        /// Whether its watch ends.
        fn rests(&self) -> bool {
            let watch = watch_of(&self.surface);
            run_until(Duration::from_secs(10), || !watch.waiting.get())
        }

        /// The surface comes back, whole, from the frame it lost.
        fn comes_back(&self) {
            let drawn = self.drawn();
            let back = run_until(Duration::from_secs(6), || self.drawn() > drawn);
            assert!(back, "waits without end");
            assert!(self.frames.whole.get(), "the lost part is not drawn");
            assert!(self.draws(10, Duration::from_secs(5)), "stopped again");
        }
    }

    impl Drop for Drawing {
        fn drop(&mut self) {
            self.close();
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn window_outlives_a_lost_frame() {
        start();
        let window = Drawing::window();
        assert!(window.draws(10, Duration::from_secs(5)), "never drew");
        window.frames.loses.set(true);
        assert!(window.draws(1, Duration::from_secs(1)));
        window.change();
        window.comes_back();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn menu_and_window_outlive_each_loss() {
        start();
        let window = Drawing::window();
        assert!(window.draws(5, Duration::from_secs(5)), "never drew");
        let menu = window.popup();
        assert!(menu.draws(5, Duration::from_secs(5)), "never drew");
        for (loses, other) in [(&menu, &window), (&window, &menu)] {
            // One of them may still wait for its last frame's answer, and draw later.
            let together = (0..5).any(|_| {
                run_until(Duration::from_millis(100), || false);
                loses.frames.loses.set(true);
                let together = loses.changes_with(other);
                loses.change();
                loses.comes_back();
                assert!(other.draws(10, Duration::from_secs(5)));
                together
            });
            assert!(together, "never in one clock frame");
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn loss_found_beside_an_animation() {
        start();
        let window = Drawing::window();
        assert!(window.draws(5, Duration::from_secs(5)), "never drew");
        let menu = window.popup();
        assert!(menu.draws(5, Duration::from_secs(5)), "never drew");
        window.frames.loses.set(true);
        assert!(window.draws(1, Duration::from_secs(1)));
        window.change();
        let drawn = window.drawn();
        let end = Instant::now() + Duration::from_secs(6);
        while window.drawn() == drawn && Instant::now() < end {
            assert!(menu.draws(1, Duration::from_secs(1)));
        }
        assert!(window.drawn() > drawn, "waits without end");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn answered_frame_draws_nothing_more() {
        start();
        let window = Drawing::window();
        assert!(window.draws(10, Duration::from_secs(5)), "never drew");
        let drawn = window.drawn();
        assert!(window.rests(), "watched without end");
        assert_eq!(window.drawn(), drawn);

        let menu = window.popup();
        assert!(menu.draws(10, Duration::from_secs(5)), "never drew");
        let together = (0..50).any(|_| {
            run_until(Duration::from_millis(100), || false);
            window.changes_with(&menu)
        });
        assert!(together, "never in one clock frame");
        run_until(Duration::from_secs(1), || false);
        let shown = SHOWN.get();
        assert!(window.rests() && menu.rests(), "watched without end");
        assert_eq!(SHOWN.get(), shown);
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn destroyed_window_ends_its_watch() {
        start();
        let window = Drawing::window();
        assert!(window.draws(1, Duration::from_secs(5)), "never drew");
        window.close();
        assert!(watch_of(&window.surface).waiting.get());
        assert!(window.rests(), "watched without end");
    }
}
