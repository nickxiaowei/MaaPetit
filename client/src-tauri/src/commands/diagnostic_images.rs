//! Apply the shared UID mask to supported full-frame diagnostic images.
use std::io::Cursor;

use image::{DynamicImage, ImageFormat, Rgba};
use serde::Deserialize;

mod geometry;

#[derive(Deserialize)]
struct Policy {
    reference_size: [u32; 2],
    uid_roi: [u32; 4],
}

pub(super) fn sanitize_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut image = image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map_err(|error| error.to_string())?
        .to_rgba8();
    let (width, height) = image.dimensions();
    if !geometry::is_game_frame(width, height) {
        return Err("unsupported full-frame screenshot geometry".to_string());
    }
    let policy: Policy = serde_json::from_str(include_str!(
        "../../../../resource/data/diagnostic_images.json"
    ))
    .map_err(|error| error.to_string())?;
    let [left, top, right, bottom] = if u64::from(width) * 10 == u64::from(height) * 16 {
        // Cover both the native HUD and the HUD in a centered 16:9 viewport.
        let [x, y, _, _] = policy.uid_roi;
        let [rw, rh] = policy.reference_size;
        let scale = |value: u32| {
            (u64::from(value) * u64::from(height)).div_ceil(u64::from(rh)) as u32
        };
        let viewport_padding =
            ((u64::from(height) * 16 - u64::from(width) * 9).div_ceil(32)) as u32;
        [
            width.saturating_sub(scale(rw - x)),
            height.saturating_sub(viewport_padding + scale(rh - y)),
            width,
            height,
        ]
    } else {
        geometry::uid_bounds(width, height, policy.reference_size, policy.uid_roi)
    };
    for py in top..bottom {
        for px in left..right {
            image.put_pixel(px, py, Rgba([0, 0, 0, 255]));
        }
    }
    let mut encoded = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut encoded, ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(encoded.into_inner())
}
