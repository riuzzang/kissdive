//! macOS: the few drawing helpers the bar, the ring and the overlay share.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSLineBreakMode,
    NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSStringDrawing, NSStringDrawingOptions,
    NSStringNSExtendedStringDrawing,
    NSTextAlignment,
};
use objc2_foundation::{NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString};

pub type Attributes = Retained<NSDictionary<NSAttributedStringKey, AnyObject>>;

pub fn color(r: u8, g: u8, b: u8) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, 1.0)
}

/// A colour as the shapes carry it: red in the lowest byte, then green, then blue.
pub fn color_from_packed(packed: u32) -> Retained<NSColor> {
    color(packed as u8, (packed >> 8) as u8, (packed >> 16) as u8)
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// White bold text of the given size. `centred` text is kept on one line and cut with "…".
pub fn text_attributes(size: f64, centred: bool) -> Attributes {
    let font = NSFont::boldSystemFontOfSize(size);
    let white = color(255, 255, 255);
    let style = NSMutableParagraphStyle::new();
    if centred {
        style.setAlignment(NSTextAlignment::Center);
        style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    }
    // SAFETY: the three keys are AppKit's own constant strings, valid for the life of the program.
    let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
    let values: [&AnyObject; 3] = [&font, &white, &style];
    NSDictionary::from_slices(&keys, &values)
}

/// How much room `text` takes on one line.
pub fn text_size(text: &NSString, attributes: &Attributes) -> NSSize {
    // SAFETY: the dictionary holds the kinds of values its keys ask for (see `text_attributes`).
    unsafe { text.sizeWithAttributes(Some(attributes)) }
}

/// How much room `text` takes when it is wrapped to `width`.
pub fn wrapped_text_size(text: &NSString, width: f64, attributes: &Attributes) -> NSSize {
    // SAFETY: as in `text_size`.
    let bounds = unsafe {
        text.boundingRectWithSize_options_attributes_context(
            NSSize::new(width, f64::MAX),
            NSStringDrawingOptions::UsesLineFragmentOrigin,
            Some(attributes),
            None,
        )
    };
    NSSize::new(bounds.size.width.ceil(), bounds.size.height.ceil())
}

pub fn draw_text(text: &NSString, area: NSRect, attributes: &Attributes) {
    // SAFETY: as in `text_size`; called while a view is being drawn.
    unsafe { text.drawInRect_withAttributes(area, Some(attributes)) }
}

/// A filled box with a coloured edge, corners rounded by `radius`.
pub fn panel(area: NSRect, radius: f64, fill: &NSColor, edge: &NSColor, edge_width: f64) {
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, radius, radius);
    fill.setFill();
    path.fill();
    edge.setStroke();
    path.setLineWidth(edge_width);
    path.stroke();
}
