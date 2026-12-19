//! macOS: the always-on-top start bar at the top centre of the screen, the menu bar icon with its
//! menu, and the kiss mark that follows the mouse pointer.

use anyhow::{anyhow, Context, Result};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSMenu,
    NSMenuItem, NSPanel, NSScreen, NSStatusBar, NSStatusItem, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSString, NSTimer};
use std::cell::{Cell, OnceCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use super::draw;
use super::overlay::{self, OverlayView};
use crate::ui::Choice;

static ON_CLICK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static DIRTY: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Lives on the main thread for as long as the program runs.
    static CONTROLLER: OnceCell<Retained<Controller>> = const { OnceCell::new() };
}

const BAR_WIDTH: f64 = 300.0;
const BAR_HEIGHT: f64 = 32.0;
/// Space between the menu bar and the bar.
const BAR_TOP_GAP: f64 = 6.0;
/// The side of the square the kiss mark is drawn in.
const RING_SIZE: f64 = 58.0;
/// How often the ring is moved and changes are painted, in seconds.
const TICK: f64 = 1.0 / 60.0;
/// Above ordinary windows and the Dock, where the menu bar's own extras are.
const LEVEL_BAR: isize = 25;
/// Above everything an app normally shows, full-screen apps included.
const LEVEL_OVERLAY: isize = 1000;
const LEVEL_RING: isize = 1001;

/// The pointer has to travel this far with the button held before a click turns into a drag.
const DRAG_START: f64 = 4.0;

/// A press on the bar that may turn into dragging it somewhere else.
#[derive(Clone, Copy)]
struct Press {
    mouse: NSPoint,
    origin: NSPoint,
    dragging: bool,
}

thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
}

/// Where the user last left the bar: `bar-position.txt` in the data folder.
fn position_file() -> std::path::PathBuf {
    crate::platform::data_dir().join("bar-position.txt")
}

/// The bar's bottom-left corner as saved: two numbers.
fn parse_position(text: &str) -> Option<(f64, f64)> {
    let mut numbers = text.split_whitespace().map(|n| n.parse::<f64>().ok().filter(|v| v.is_finite()));
    match (numbers.next()??, numbers.next()??, numbers.next()) {
        (x, y, None) => Some((x, y)),
        _ => None,
    }
}

/// The nearest place to (x, y) where the whole bar is on the screen.
fn keep_on_screen(x: f64, y: f64, screen: NSRect) -> (f64, f64) {
    let (left, bottom) = (screen.origin.x, screen.origin.y);
    let right = (left + screen.size.width - BAR_WIDTH).max(left);
    let top = (bottom + screen.size.height - BAR_HEIGHT).max(bottom);
    (x.clamp(left, right), y.clamp(bottom, top))
}

/// Redraw the bar after its state changed. Safe to call from any thread: the timer picks it up.
pub fn refresh() {
    DIRTY.store(true, Ordering::Relaxed);
}

fn clicked() {
    if let Some(on_click) = ON_CLICK.get() {
        on_click();
    }
}

fn with_controller(act: impl FnOnce(&Controller)) {
    CONTROLLER.with(|cell| {
        if let Some(controller) = cell.get() {
            act(controller);
        }
    });
}

define_class!(
    // SAFETY: NSView may be subclassed; this class adds no state and does not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "KissDiveBarView"]
    struct BarView;

    impl BarView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let (text, (r, g, b)) = crate::ui::face();
            // A pale edge round the colour, so the bar shows on a dark screen as well as a light one.
            let inside = draw::rect(1.0, 1.0, bounds.size.width - 2.0, bounds.size.height - 2.0);
            let radius = inside.size.height / 2.0;
            let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(inside, radius, radius);
            draw::color(r, g, b).setFill();
            pill.fill();
            draw::color(238, 240, 246).setStroke();
            pill.setLineWidth(2.0);
            pill.stroke();

            let attributes = draw::text_attributes(13.0, true);
            let text = NSString::from_str(&text);
            let line = draw::text_size(&text, &attributes).height.ceil();
            let area = draw::rect(18.0, (bounds.size.height - line) / 2.0, bounds.size.width - 36.0, line);
            draw::draw_text(&text, area, &attributes);
        }

        // The first click on a window that is not the active one is still a click on the bar.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if let Some(window) = self.window() {
                let press = Press { mouse: NSEvent::mouseLocation(), origin: window.frame().origin, dragging: false };
                PRESS.set(Some(press));
            }
        }

        /// Holding the button and moving drags the bar to a new place.
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _event: &NSEvent) {
            let (Some(mut press), Some(window)) = (PRESS.get(), self.window()) else {
                return;
            };
            let now = NSEvent::mouseLocation();
            let (dx, dy) = (now.x - press.mouse.x, now.y - press.mouse.y);
            if !press.dragging && dx.hypot(dy) < DRAG_START {
                return;
            }
            press.dragging = true;
            PRESS.set(Some(press));
            let screen = window.screen().map(|s| s.visibleFrame());
            let (x, y) = (press.origin.x + dx, press.origin.y + dy);
            let (x, y) = screen.map_or((x, y), |screen| keep_on_screen(x, y, screen));
            window.setFrameOrigin(NSPoint::new(x, y));
        }

        /// A press let go without moving is a click; after a drag the new place is remembered.
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            match PRESS.take() {
                Some(Press { dragging: true, .. }) => {
                    if let Some(window) = self.window() {
                        let origin = window.frame().origin;
                        let saved = std::fs::write(position_file(), format!("{} {}\n", origin.x, origin.y));
                        if let Err(e) = saved {
                            crate::log::line(format!("kissdive: could not remember the bar's place: {e}"));
                        }
                    }
                }
                _ => clicked(),
            }
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            with_controller(|controller| {
                let menu = controller.build_menu();
                NSMenu::popUpContextMenu_withEvent_forView(&menu, event, self);
            });
        }
    }
);

define_class!(
    // SAFETY: NSView may be subclassed; this class adds no state and does not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "KissDiveRingView"]
    struct RingView;

    impl RingView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let side = self.bounds().size.height;
            let lips: Vec<Retained<NSBezierPath>> = crate::kiss::lips(side as f32)
                .iter()
                .map(|lip| {
                    let path = NSBezierPath::bezierPath();
                    for (i, (x, y)) in lip.iter().enumerate() {
                        // The outline has y growing downwards; this view has it growing upwards.
                        let point = NSPoint::new(f64::from(*x), side - f64::from(*y));
                        if i == 0 { path.moveToPoint(point) } else { path.lineToPoint(point) }
                    }
                    path.closePath();
                    path
                })
                .collect();
            // Red lips with a pale edge round them, so the mark shows on both light and dark screens.
            let pale = draw::color(255, 236, 240);
            pale.setStroke();
            for path in &lips {
                path.setLineWidth(4.0);
                path.stroke();
            }
            let red = draw::color(226, 28, 72);
            red.setFill();
            for path in &lips {
                path.fill();
            }
        }
    }
);

struct Parts {
    bar: Retained<NSPanel>,
    bar_view: Retained<BarView>,
    ring: Retained<NSWindow>,
    overlay: Retained<NSWindow>,
    overlay_view: Retained<OverlayView>,
    status_item: Retained<NSStatusItem>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; this class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KissDiveController"]
    #[ivars = OnceCell<Parts>]
    struct Controller;

    impl Controller {
        /// The timer: follow the pointer, and paint what other threads changed.
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            let Some(parts) = self.ivars().get() else {
                return;
            };
            crate::overlay::tick();

            let mouse = NSEvent::mouseLocation();
            // Beside the tip, not over it: what is being clicked stays in view. y grows upwards here.
            let (right, down) = crate::kiss::OFFSET;
            parts.ring.setFrameOrigin(NSPoint::new(
                mouse.x + RING_SIZE * f64::from(right),
                mouse.y - RING_SIZE * f64::from(down) - RING_SIZE,
            ));

            if DIRTY.swap(false, Ordering::Relaxed) {
                parts.bar_view.setNeedsDisplay(true);
            }
            if overlay::take_dirty() {
                let (shapes, answer) = crate::overlay::snapshot();
                if shapes.is_empty() && answer.is_empty() {
                    parts.overlay.orderOut(None);
                } else {
                    parts.overlay.orderFrontRegardless();
                    parts.overlay_view.setNeedsDisplay(true);
                }
            }
        }

        /// The menu bar icon was clicked: show the menu under it.
        #[unsafe(method(statusClicked:))]
        fn status_clicked(&self, _sender: Option<&AnyObject>) {
            let Some(parts) = self.ivars().get() else {
                return;
            };
            let mtm = MainThreadMarker::from(self);
            if let Some(button) = parts.status_item.button(mtm) {
                let below = NSPoint::new(0.0, button.bounds().size.height + 4.0);
                self.build_menu().popUpMenuPositioningItem_atLocation_inView(None, below, Some(&button));
            }
        }

        #[unsafe(method(menuPicked:))]
        fn menu_picked(&self, sender: &NSMenuItem) {
            let Some(parts) = self.ivars().get() else {
                return;
            };
            let shown = parts.bar.isVisible();
            let picked = usize::try_from(sender.tag())
                .ok()
                .and_then(|index| crate::ui::menu_items(shown).get(index).and_then(|(choice, _)| *choice));
            match picked {
                Some(Choice::ToggleListening) => clicked(),
                Some(Choice::ToggleBar) if shown => parts.bar.orderOut(None),
                Some(Choice::ToggleBar) => parts.bar.orderFrontRegardless(),
                Some(Choice::ToggleAnswers) => {
                    crate::ui::ANSWERS_ON.fetch_xor(true, Ordering::Relaxed);
                }
                Some(Choice::ToggleVoice) => {
                    crate::tts::VOICE_ON.fetch_xor(true, Ordering::Relaxed);
                }
                Some(choice @ (Choice::EnrollVoice | Choice::ToggleOwnerOnly | Choice::ToggleLanguage)) => {
                    crate::ui::forward(choice)
                }
                Some(Choice::OpenLog) => {
                    let opened = std::process::Command::new("/usr/bin/open").arg(crate::log::path()).spawn();
                    if let Err(e) = opened {
                        crate::log::line(format!("kissdive: could not open the log: {e}"));
                    }
                }
                Some(Choice::Quit) => NSApplication::sharedApplication(MainThreadMarker::from(self)).terminate(None),
                None => {}
            }
        }
    }

    unsafe impl NSObjectProtocol for Controller {}
);

impl Controller {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(OnceCell::new());
        // SAFETY: NSObject's `init`, called on a fresh allocation whose ivars are set.
        unsafe { msg_send![super(this), init] }
    }

    /// The menu as it reads right now; every item reports back to `menuPicked:` with its place.
    fn build_menu(&self) -> Retained<NSMenu> {
        let mtm = MainThreadMarker::from(self);
        let shown = self.ivars().get().is_some_and(|parts| parts.bar.isVisible());
        let menu = NSMenu::new(mtm);
        for (index, (choice, label)) in crate::ui::menu_items(shown).into_iter().enumerate() {
            if choice.is_none() {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                continue;
            }
            // SAFETY: `menuPicked:` is defined above and takes the item as its one argument.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(label),
                    Some(sel!(menuPicked:)),
                    &NSString::new(),
                )
            };
            // SAFETY: the controller outlives every menu (it lives until the program ends).
            unsafe { item.setTarget(Some(self)) };
            item.setTag(index as isize);
            menu.addItem(&item);
        }
        menu
    }
}

/// A borderless, see-through window that stays above other apps on every desktop.
fn floating_window(window: &NSWindow, level: isize, click_through: bool) {
    window.setLevel(level);
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setIgnoresMouseEvents(click_through);
    window.setHasShadow(false);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    // SAFETY: we keep our own reference to the window, so AppKit must not free it on close.
    unsafe { window.setReleasedWhenClosed(false) };
}

fn borderless_window(frame: NSRect, mtm: MainThreadMarker) -> Retained<NSWindow> {
    // SAFETY: NSWindow's designated initializer on a fresh allocation, on the main thread.
    unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    }
}

fn build(mtm: MainThreadMarker, controller: &Controller) -> Result<Parts> {
    let screen = NSScreen::mainScreen(mtm).context("no screen found")?;
    let (full, usable) = (screen.frame(), screen.visibleFrame());

    // A panel that does not make KissDive the active app when clicked, so the keyboard stays with
    // the app being controlled.
    // Top centre, unless the user dragged it somewhere else before.
    let (x, y) = std::fs::read_to_string(position_file())
        .ok()
        .and_then(|text| parse_position(&text))
        .map(|(x, y)| keep_on_screen(x, y, usable))
        .unwrap_or((
            full.origin.x + (full.size.width - BAR_WIDTH) / 2.0,
            usable.origin.y + usable.size.height - BAR_TOP_GAP - BAR_HEIGHT,
        ));
    let bar_frame = draw::rect(x, y, BAR_WIDTH, BAR_HEIGHT);
    let bar = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        bar_frame,
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    floating_window(&bar, LEVEL_BAR, false);
    bar.setHasShadow(true);
    // SAFETY: NSView's designated initializer on a fresh allocation of a subclass without ivars.
    let bar_view: Retained<BarView> =
        unsafe { msg_send![BarView::alloc(mtm), initWithFrame: draw::rect(0.0, 0.0, BAR_WIDTH, BAR_HEIGHT)] };
    bar.setContentView(Some(&bar_view));
    bar.orderFrontRegardless();

    let ring = borderless_window(draw::rect(0.0, 0.0, RING_SIZE, RING_SIZE), mtm);
    floating_window(&ring, LEVEL_RING, true);
    // SAFETY: as for the bar's view.
    let ring_view: Retained<RingView> =
        unsafe { msg_send![RingView::alloc(mtm), initWithFrame: draw::rect(0.0, 0.0, RING_SIZE, RING_SIZE)] };
    ring.setContentView(Some(&ring_view));
    ring.orderFrontRegardless();

    let overlay = borderless_window(full, mtm);
    floating_window(&overlay, LEVEL_OVERLAY, true);
    let overlay_view = OverlayView::new(draw::rect(0.0, 0.0, full.size.width, full.size.height), mtm);
    overlay.setContentView(Some(&overlay_view));
    crate::overlay::forget_leftovers();

    // -1 lets the item be as wide as its title.
    let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
    let button = status_item.button(mtm).ok_or_else(|| anyhow!("no room in the menu bar"))?;
    button.setTitle(&NSString::from_str("💋"));
    // SAFETY: `statusClicked:` is defined on the controller and takes the sender as its argument;
    // the controller lives until the program ends.
    unsafe {
        button.setTarget(Some(controller));
        button.setAction(Some(sel!(statusClicked:)));
    }

    Ok(Parts { bar, bar_view, ring, overlay, overlay_view, status_item })
}

/// Create the windows and run until Quit is picked from the menu.
pub fn run(on_click: impl Fn() + Send + Sync + 'static) -> Result<()> {
    let mtm = MainThreadMarker::new().context("the bar must be started on the main thread")?;
    let _ = ON_CLICK.set(Box::new(on_click));

    let app = NSApplication::sharedApplication(mtm);
    // No Dock icon and no menu bar of its own: KissDive lives in the bar and the menu bar icon.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let controller = Controller::new(mtm);
    let parts = build(mtm, &controller)?;
    let _ = controller.ivars().set(parts);
    // SAFETY: `tick:` is defined on the controller and takes the timer as its argument; the
    // controller is kept alive below for as long as the timer fires.
    unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(TICK, &controller, sel!(tick:), None, true);
    }
    CONTROLLER.with(|cell| {
        let _ = cell.set(controller);
    });

    // Controlling other apps needs the user's say-so; macOS shows where to give it.
    if !super::ax::trusted_or_ask() {
        crate::log::line("kissdive: waiting for the Accessibility permission".to_string());
    }
    if !super::ax::may_capture_screen() {
        super::ax::ask_to_capture_screen();
    }

    app.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_place_is_two_numbers() {
        assert_eq!(parse_position("120.5 800\n"), Some((120.5, 800.0)));
        assert_eq!(parse_position(""), None);
        assert_eq!(parse_position("120"), None);
        assert_eq!(parse_position("a b"), None);
        assert_eq!(parse_position("1 2 3"), None);
        assert_eq!(parse_position("NaN 2"), None);
    }

    #[test]
    fn the_bar_is_kept_wholly_on_the_screen() {
        let screen = draw::rect(0.0, 50.0, 1512.0, 900.0);
        assert_eq!(keep_on_screen(600.0, 500.0, screen), (600.0, 500.0));
        assert_eq!(keep_on_screen(-40.0, 10.0, screen), (0.0, 50.0));
        assert_eq!(keep_on_screen(5000.0, 5000.0, screen), (1512.0 - BAR_WIDTH, 950.0 - BAR_HEIGHT));
    }
}
