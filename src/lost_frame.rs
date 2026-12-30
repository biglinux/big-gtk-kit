// SPDX-FileCopyrightText: 2026 BigLinux contributors
// SPDX-License-Identifier: MIT

//! Windows that go on after the graphics driver loses one of their frames.

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Duration;

use gdk4_wayland::prelude::WaylandSurfaceExtManual;
use gtk::prelude::*;
use gtk::{cairo, gdk, glib};

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// `Rc<Watch>` on a surface that drew.
const WATCH_KEY: &str = "big-gtk-kit-lost-frame";
/// Seconds a drawn frame may go unanswered: more than the one second at which
/// compositors still answer a covered window.
const PATIENCE: u32 = 2;

/// What is known of a surface's last frame.
struct Watch {
    /// The frame of its clock in which the surface last drew.
    drawn: Cell<i64>,
    /// Whether the next frame draws the whole surface.
    whole: Cell<bool>,
    /// Seconds to wait for the next answer: [`PATIENCE`], twice as long after each
    /// frame that got none.
    patience: Cell<u32>,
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
/// a resize again (GTK 4.24). A commit alone sends the request, and changes nothing for a
/// window that waits because it is not seen.
pub(crate) fn install() {
    if INSTALLED.replace(true) {
        return;
    }
    crate::on_every_emission("render", |surface: gdk::Surface, parameters| {
        if !surface.is::<gdk4_wayland::WaylandSurface>() {
            return;
        }
        let watch = watch_of(&surface);
        watch.drawn.set(surface.frame_clock().frame_counter());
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
            check_after(&surface, watch.patience.get());
        }
    });
}

fn watch_of(surface: &gdk::Surface) -> Rc<Watch> {
    // SAFETY: WATCH_KEY holds an `Rc<Watch>` (see its definition).
    if let Some(watch) = unsafe { surface.data::<Rc<Watch>>(WATCH_KEY) } {
        // SAFETY: the surface keeps the data while it lives, and it is not replaced.
        return Rc::clone(unsafe { watch.as_ref() });
    }
    let watch = Rc::new(Watch {
        drawn: Cell::new(0),
        whole: Cell::new(false),
        patience: Cell::new(PATIENCE),
        waiting: Cell::new(false),
    });
    // SAFETY: as above.
    unsafe { surface.set_data(WATCH_KEY, Rc::clone(&watch)) };
    watch
}

fn check_after(surface: &gdk::Surface, seconds: u32) {
    let surface = surface.downgrade();
    glib::timeout_add_seconds_local_once(seconds, move || {
        if let Some(surface) = surface.upgrade() {
            check(&surface);
        }
    });
}

fn check(surface: &gdk::Surface) {
    let watch = watch_of(surface);
    // A destroyed surface, which is not mapped, has no clock.
    let clock = surface.is_mapped().then(|| surface.frame_clock());
    let unanswered = clock
        .and_then(|clock| clock.timings(watch.drawn.get()))
        .filter(|frame| !frame.is_complete());
    let Some(frame) = unanswered else {
        watch.patience.set(PATIENCE);
        watch.waiting.set(false);
        return;
    };
    // A frame's time can be slightly ahead of now.
    let age = u64::try_from(glib::monotonic_time() - frame.frame_time());
    let age = age.map_or(Duration::ZERO, Duration::from_micros);
    let patience = watch.patience.get();
    let rest = Duration::from_secs(patience.into()).saturating_sub(age);
    if !rest.is_zero() {
        check_after(surface, rest.as_secs_f32().ceil() as u32);
        return;
    }
    watch.waiting.set(false);
    watch.patience.set(patience.saturating_mul(2));
    if commit(surface) {
        watch.whole.set(true);
        surface.queue_render();
    }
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
    use std::time::Instant;

    use super::*;

    // The function pointer through which GTK calls `eglSwapBuffers`.
    #[link(name = "epoxy")]
    unsafe extern "C" {
        #[link_name = "epoxy_eglSwapBuffers"]
        static mut SWAP_BUFFERS: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
    }

    thread_local! {
        static SWAPS_LOST: Cell<u32> = const { Cell::new(0) };
    }

    /// Reports a frame shown and sends nothing, as the NVIDIA driver does.
    unsafe extern "C" fn lose(_display: *mut c_void, _surface: *mut c_void) -> u32 {
        SWAPS_LOST.set(SWAPS_LOST.get() + 1);
        1
    }

    /// A window of one color, another one at every frame.
    struct Drawing {
        surface: gdk::Surface,
        frames: Rc<Cell<u32>>,
        /// Whether the last frame was asked to draw the whole window.
        whole: Rc<Cell<bool>>,
    }

    impl Drawing {
        fn new() -> Self {
            let display = gdk::Display::default().expect("a display");
            let surface = gdk::Surface::new_toplevel(&display);
            let toplevel = surface.clone().downcast::<gdk::Toplevel>();
            let toplevel = toplevel.expect("a toplevel");
            toplevel.connect_compute_size(|_, size| size.set_size(200, 200));
            let renderer = gtk::gsk::GLRenderer::new();
            renderer.realize(Some(&surface)).expect("a GL renderer");
            let (frames, whole) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
            surface.connect_render(glib::clone!(
                #[strong]
                frames,
                #[strong]
                whole,
                move |surface, region| {
                    frames.set(frames.get() + 1);
                    let (width, height) = (surface.width(), surface.height());
                    let window = cairo::RectangleInt::new(0, 0, width, height);
                    whole.set(region.contains_rectangle(&window) == cairo::RegionOverlap::In);
                    let shade = (frames.get() % 2) as f32;
                    let color = gdk::RGBA::new(shade, shade, shade, 1.0);
                    let bounds = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                    let node = gtk::gsk::ColorNode::new(&color, &bounds);
                    renderer.render(&node, Some(region));
                    true
                }
            ));
            toplevel.present(&gdk::ToplevelLayout::new());
            Self {
                surface,
                frames,
                whole,
            }
        }

        /// Whether the window draws `frames` more within `time`, asked for one at a time.
        fn draws(&self, frames: u32, time: Duration) -> bool {
            let end = Instant::now() + time;
            for _ in 0..frames {
                let target = self.frames.get() + 1;
                self.surface.queue_render();
                while self.frames.get() < target {
                    if Instant::now() > end {
                        return false;
                    }
                    glib::MainContext::default().iteration(false);
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            true
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn window_outlives_a_lost_frame() {
        gtk::init().expect("a display");
        install();
        let drawing = Drawing::new();
        assert!(drawing.draws(10, Duration::from_secs(5)), "never drew");

        // SAFETY: only this thread draws, and `lose` has the pointer's type.
        let driver = unsafe { std::ptr::replace(&raw mut SWAP_BUFFERS, lose) };
        assert!(drawing.draws(1, Duration::from_secs(1)));
        // SAFETY: as above; the driver's own function goes back.
        unsafe { SWAP_BUFFERS = driver };
        assert_eq!(SWAPS_LOST.get(), 1, "no frame was lost");

        assert!(
            drawing.draws(1, Duration::from_secs(5)),
            "waits without end"
        );
        assert!(drawing.whole.get(), "the lost frame's part is not drawn");
        assert!(drawing.draws(10, Duration::from_secs(1)));
        drawing.surface.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn answered_frame_draws_nothing_more() {
        gtk::init().expect("a display");
        install();
        let drawing = Drawing::new();
        assert!(drawing.draws(10, Duration::from_secs(5)), "never drew");
        let drawn = drawing.frames.get();
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(drawing.frames.get(), drawn);
        drawing.surface.destroy();
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn destroyed_window_ends_its_watch() {
        gtk::init().expect("a display");
        install();
        let drawing = Drawing::new();
        assert!(drawing.draws(1, Duration::from_secs(5)), "never drew");
        drawing.surface.destroy();
        let watch = watch_of(&drawing.surface);
        assert!(watch.waiting.get());
        let end = Instant::now() + Duration::from_secs(5);
        while watch.waiting.get() && Instant::now() < end {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!watch.waiting.get());
    }
}
