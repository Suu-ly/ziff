//! The transparent AppKit title bar overlaps GPUI's header controls. Opt in to
//! native dragging only after GPUI hit-tests a press on the header background.
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSEventType, NSView, NSWindowButton};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::NonNull;

// AppKit can lay out these buttons again on resize and on leaving full screen.
// Use the current first row, even when the branch pickers wrap to another row.
pub(crate) fn align_buttons(w: &gpui::Window, center_y: gpui::Pixels) {
    if MainThreadMarker::new().is_none() || w.is_fullscreen() {
        return;
    }
    let Ok(handle) = HasWindowHandle::window_handle(w) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // The handle borrows the live GPUI NSView for this main-thread call.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else { return };
    let kinds = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ];
    let [Some(close), Some(minimize), Some(zoom)] =
        kinds.map(|kind| window.standardWindowButton(kind))
    else {
        return;
    };
    // SAFETY: the button is retained and its parent is used only on the main thread.
    let Some(bar) = (unsafe { close.superview() }) else {
        return;
    };
    // AppKit hit-tests within the titlebar container. A centered button can
    // extend beyond its original 28 pt height even at normal zoom.
    let Some(container) = (unsafe { bar.superview() }) else {
        return;
    };
    let mut bounds = container.frame();
    let center_y = f64::from(f32::from(center_y));
    let height = center_y * 2.;
    // Leave unexpected view hierarchies (including the window root) alone.
    if bounds.size.height >= window.frame().size.height || height <= 0. {
        return;
    }
    if bounds.size.height != height {
        bounds.origin.y += bounds.size.height - height;
        bounds.size.height = height;
        container.setFrame(bounds);
    }
    let step = minimize.frame().origin.x - close.frame().origin.x;
    let mut center = bar.bounds().origin;
    center.y = window.frame().size.height - center_y;
    let y = bar.convertPoint_fromView(center, None).y;
    for (index, button) in [close, minimize, zoom].into_iter().enumerate() {
        let frame = button.frame();
        let mut origin = frame.origin;
        origin.x = 16. + step * index as f64;
        origin.y = y - frame.size.height / 2.;
        if frame.origin != origin {
            button.setFrameOrigin(origin);
        }
    }
}

#[derive(Default)]
pub struct Titlebar {
    monitor: Option<Retained<AnyObject>>,
    #[cfg(test)]
    pub(crate) drag_requests: usize,
}

impl Titlebar {
    pub fn start_drag(&mut self) {
        #[cfg(test)]
        {
            self.drag_requests += 1;
        }
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let Some(event) = NSApplication::sharedApplication(main).currentEvent() else {
            return;
        };
        if event.r#type() != NSEventType::LeftMouseDown {
            return;
        }
        let Some(window) = event.window(main) else {
            return;
        };

        if self.monitor.is_none() {
            let number = window.windowNumber();
            let reset = RcBlock::new(move |event: NonNull<NSEvent>| {
                // AppKit supplies a live event on its main thread. Pass it through
                // unmodified so controls and the traffic lights receive it normally.
                let event_ref = unsafe { event.as_ref() };
                if event_ref.windowNumber() == number
                    && let Some(window) = event_ref.window(main)
                {
                    window.setMovable(false);
                }
                event.as_ptr()
            });
            // Native drags may consume mouse-up. Reset on the next press too,
            // before AppKit can treat that control as part of the title bar.
            self.monitor = unsafe {
                NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                    NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp,
                    &reset,
                )
            };
        }
        if self.monitor.is_some() {
            window.setMovable(true);
            window.performWindowDragWithEvent(&event);
        }
    }
}

impl Drop for Titlebar {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            // The token came from addLocalMonitor and is removed exactly once.
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
    }
}
