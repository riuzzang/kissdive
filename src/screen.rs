use anyhow::{Context, Result};
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::DynamicImage;
use xcap::Monitor;

use crate::coords::Scale;

pub struct Shot {
    pub jpeg_base64: String,
    pub scale: Scale,
}

pub fn capture_primary() -> Result<Shot> {
    let monitors = Monitor::all().context("listing monitors")?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .context("no monitor found")?;
    let rgba = monitor.capture_image().context("capturing screen")?;
    // The picture can have more pixels than the screen has mouse positions (a Retina display).
    let scale = crate::win::capture_scale(rgba.width(), rgba.height());

    let mut img = DynamicImage::ImageRgba8(rgba);
    if (scale.image_w, scale.image_h) != (img.width(), img.height()) {
        img = img.resize_exact(scale.image_w, scale.image_h, FilterType::Triangle);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode_image(&img.to_rgb8())
        .context("encoding jpeg")?;

    Ok(Shot {
        jpeg_base64: base64::engine::general_purpose::STANDARD.encode(jpeg),
        scale,
    })
}
