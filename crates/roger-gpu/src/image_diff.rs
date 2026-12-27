use crate::image::{decode_rgba, from_rgba, DecodedImage, ImageResolver};
use roger_core::{decode_image_diff_source, Size};

const PIXEL_TOLERANCE: i16 = 8;

pub(crate) fn decode_diff(source: &str, resolver: &dyn ImageResolver) -> Option<DecodedImage> {
    let (before_src, after_src) = decode_image_diff_source(source)?;
    let before_bytes = resolver.resolve(before_src)?;
    let after_bytes = resolver.resolve(after_src)?;
    let (_, before_img) = decode_rgba(&before_bytes)?;
    let (_, after_img) = decode_rgba(&after_bytes)?;
    let diff = compute_pixel_diff(&before_img, &after_img);
    let natural = Size::new(diff.width() as f32, diff.height() as f32);
    from_rgba(natural, diff)
}

pub(crate) fn compute_pixel_diff(
    before: &image::RgbaImage,
    after: &image::RgbaImage,
) -> image::RgbaImage {
    let width = before.width().max(after.width()).max(1);
    let height = before.height().max(after.height()).max(1);
    let mut out = image::RgbaImage::new(width, height);

    for y in 0..height {
        for x in 0..width {
            let in_before = x < before.width() && y < before.height();
            let in_after = x < after.width() && y < after.height();
            let pixel = match (in_before, in_after) {
                (true, true) => {
                    let a = before.get_pixel(x, y).0;
                    let b = after.get_pixel(x, y).0;
                    let delta = (0..4)
                        .map(|c| (i16::from(a[c]) - i16::from(b[c])).abs())
                        .max()
                        .unwrap_or(0);
                    if delta <= PIXEL_TOLERANCE {
                        let luma = ((u16::from(b[0]) * 77
                            + u16::from(b[1]) * 150
                            + u16::from(b[2]) * 29)
                            >> 8) as f32;
                        let dim = (luma * 0.34 + 14.0).clamp(0.0, 255.0) as u8;
                        [dim, dim, dim, 255]
                    } else {
                        let strength = 0.45 + 0.55 * (delta as f32 / 255.0);
                        let r = (235.0 * strength + 20.0 * (1.0 - strength)) as u8;
                        let g = (64.0 * strength + 14.0 * (1.0 - strength)) as u8;
                        let bl = (150.0 * strength + 24.0 * (1.0 - strength)) as u8;
                        [r, g, bl, 255]
                    }
                }
                _ => [235, 96, 120, 255],
            };
            out.put_pixel(x, y, image::Rgba(pixel));
        }
    }
    out
}
