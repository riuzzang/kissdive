//! macOS: the see-through window that the drawings and the answer panel are painted on.
//! Clicks pass straight through it.

use objc2::rc::Retained;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBezierPath, NSView};
use objc2_foundation::{NSPoint, NSRect, NSString};
use std::sync::atomic::{AtomicBool, Ordering};

use super::draw::{self, Attributes};
use crate::overlay::Shape;

static DIRTY: AtomicBool = AtomicBool::new(false);

/// Repaint after the scene changed. Safe from any thread: the bar's timer picks it up.
pub fn refresh() {
    DIRTY.store(true, Ordering::Relaxed);
}

/// True once after each `refresh`.
pub(super) fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

const LABEL_SIZE: f64 = 15.0;
const ANSWER_SIZE: f64 = 18.0;
const GAP: f64 = 6.0;
const TAG_PAD_X: f64 = 8.0;
const TAG_PAD_Y: f64 = 4.0;
const ARROW_HEAD: f64 = 22.0;

define_class!(
    // SAFETY: NSView may be subclassed; this class adds no state and does not implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "KissDiveOverlayView"]
    pub(super) struct OverlayView;

    impl OverlayView {
        // Top-left origin, y downwards: the same way the shapes' coordinates run.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let (shapes, answer) = crate::overlay::snapshot();
            paint(self.bounds(), &shapes, &answer);
        }
    }
);

impl OverlayView {
    pub(super) fn new(frame: NSRect, mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: NSView's designated initializer, called on a fresh allocation of a subclass
        // that has no instance variables of its own.
        unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] }
    }
}

fn shape_color(shape: &Shape) -> u32 {
    match shape {
        Shape::Box { color, .. } | Shape::Circle { color, .. } | Shape::Arrow { color, .. } | Shape::Text { color, .. } => {
            *color
        }
    }
}

/// The outline of a shape; a label on its own has none.
fn outline(shape: &Shape) -> Option<(Retained<NSBezierPath>, Option<Retained<NSBezierPath>>)> {
    match shape {
        Shape::Box { x, y, w, h, .. } => {
            Some((NSBezierPath::bezierPathWithRect(draw::rect(*x as f64, *y as f64, *w as f64, *h as f64)), None))
        }
        Shape::Circle { x, y, r, .. } => {
            let (x, y, r) = (*x as f64, *y as f64, *r as f64);
            Some((NSBezierPath::bezierPathWithOvalInRect(draw::rect(x - r, y - r, r * 2.0, r * 2.0)), None))
        }
        Shape::Arrow { x, y, x2, y2, .. } => {
            let (x, y, x2, y2) = (*x as f64, *y as f64, *x2 as f64, *y2 as f64);
            let shaft = NSBezierPath::bezierPath();
            shaft.moveToPoint(NSPoint::new(x, y));
            shaft.lineToPoint(NSPoint::new(x2, y2));
            let angle = (y2 - y).atan2(x2 - x);
            let wing = |a: f64| NSPoint::new(x2 - ARROW_HEAD * (angle + a).cos(), y2 - ARROW_HEAD * (angle + a).sin());
            let head = NSBezierPath::bezierPath();
            head.moveToPoint(NSPoint::new(x2, y2));
            head.lineToPoint(wing(0.45));
            head.lineToPoint(wing(-0.45));
            head.closePath();
            Some((shaft, Some(head)))
        }
        Shape::Text { .. } => None,
    }
}

/// Where a shape's label goes: its top-left corner, before it is kept on the screen.
fn label_corner(shape: &Shape, tag_h: f64) -> Option<(f64, f64, &str)> {
    match shape {
        // Above the box, or inside its top when there is no room above.
        Shape::Box { x, y, label, .. } if !label.is_empty() => {
            let y = *y as f64;
            Some((*x as f64, if y >= tag_h { y - tag_h } else { y + GAP }, label))
        }
        Shape::Circle { x, y, r, label, .. } if !label.is_empty() => {
            let (x, y, r) = (*x as f64, *y as f64, *r as f64);
            Some((x - r, if y - r >= tag_h { y - r - tag_h } else { y + r + GAP }, label))
        }
        // At the tail, on the side away from the tip.
        Shape::Arrow { x, y, y2, label, .. } if !label.is_empty() => {
            let y = *y as f64;
            Some((*x as f64 - 20.0, if *y2 as f64 >= y { y - tag_h } else { y + GAP }, label))
        }
        Shape::Text { x, y, label, .. } => Some((*x as f64, *y as f64, label)),
        _ => None,
    }
}

/// A dark tag with white text and a coloured edge, its top-left corner at (x, y), kept on screen.
fn tag(x: f64, y: f64, text: &str, edge: u32, screen: NSRect, attributes: &Attributes) {
    let text = NSString::from_str(text);
    let size = draw::text_size(&text, attributes);
    let (w, h) = (size.width.ceil() + TAG_PAD_X * 2.0, size.height.ceil() + TAG_PAD_Y * 2.0);
    let x = x.clamp(0.0, (screen.size.width - w).max(0.0));
    let y = y.clamp(0.0, (screen.size.height - h).max(0.0));
    draw::panel(draw::rect(x, y, w, h), 3.0, &draw::color(24, 24, 28), &draw::color_from_packed(edge), 2.0);
    draw::draw_text(&text, draw::rect(x + TAG_PAD_X, y + TAG_PAD_Y, size.width.ceil(), size.height.ceil()), attributes);
}

fn paint(screen: NSRect, shapes: &[Shape], answer: &str) {
    let label_attributes = draw::text_attributes(LABEL_SIZE, false);
    let line_height = draw::text_size(&NSString::from_str("가"), &label_attributes).height.ceil();
    let tag_h = line_height + TAG_PAD_Y * 2.0 + GAP;

    for shape in shapes {
        let packed = shape_color(shape);
        if let Some((line, head)) = outline(shape) {
            // A dark line under the coloured one, so it shows on any background.
            for (width, colour) in [(8.0, draw::color(20, 20, 20)), (4.0, draw::color_from_packed(packed))] {
                colour.setStroke();
                colour.setFill();
                line.setLineWidth(width);
                line.stroke();
                if let Some(head) = &head {
                    head.setLineWidth(width - 4.0);
                    head.fill();
                    head.stroke();
                }
            }
        }
        if let Some((x, y, text)) = label_corner(shape, tag_h) {
            tag(x, y, text, packed, screen, &label_attributes);
        }
    }

    if answer.is_empty() {
        return;
    }
    let attributes = draw::text_attributes(ANSWER_SIZE, false);
    let text = NSString::from_str(answer);
    let width = (screen.size.width * 0.6).min(1000.0);
    let size = draw::wrapped_text_size(&text, width, &attributes);
    let pad = 18.0;
    let (w, h) = (size.width + pad * 2.0, size.height + pad * 2.0);
    let left = (screen.size.width - w) / 2.0;
    let top = screen.size.height - h - 110.0;
    draw::panel(draw::rect(left, top, w, h), 10.0, &draw::color(24, 24, 28), &draw::color(255, 196, 0), 3.0);
    draw::draw_text(&text, draw::rect(left + pad, top + pad, size.width, size.height), &attributes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_sits_above_its_box_or_inside_when_there_is_no_room() {
        let boxed = |y| Shape::Box { x: 100, y, w: 50, h: 30, label: "저장".into(), color: 0 };
        assert_eq!(label_corner(&boxed(200), 30.0), Some((100.0, 170.0, "저장")));
        assert_eq!(label_corner(&boxed(10), 30.0), Some((100.0, 16.0, "저장")));
    }

    #[test]
    fn shapes_without_a_label_get_no_tag() {
        let circle = Shape::Circle { x: 50, y: 50, r: 10, label: String::new(), color: 0 };
        assert_eq!(label_corner(&circle, 30.0), None);
        let text = Shape::Text { x: 5, y: 6, label: "여기".into(), color: 0 };
        assert_eq!(label_corner(&text, 30.0), Some((5.0, 6.0, "여기")));
    }
}
