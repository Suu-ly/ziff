//! The transparent AppKit title bar overlaps GPUI's header controls. Opt in to
//! native dragging only after GPUI hit-tests a press on the empty spacer.
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSEventType};
use std::ptr::NonNull;

#[derive(Default)]
pub struct Titlebar {
    monitor: Option<Retained<AnyObject>>,
}

impl Titlebar {
    pub fn drag_spacer(&mut self) {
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
