use image::{Pixel, Rgb, RgbImage, RgbaImage};

const LIGHT: u8 = 128;

pub fn papers(image: &RgbaImage) -> Vec<u8> {
    if image.pixels().all(|pixel| pixel.0[3] == u8::MAX) {
        return Vec::new();
    }
    let (width, height) = image.dimensions();
    let (mut dark, mut light) = (false, false);
    for (x, y, pixel) in image.enumerate_pixels() {
        let alpha = pixel.0[3];
        if alpha == 0 || (dark && light) {
            continue;
        }
        let clearer = |x: u32, y: u32| image.get_pixel(x, y).0[3] < alpha / 2 + alpha % 2;
        let on_edge = (x > 0 && clearer(x - 1, y))
            || (y > 0 && clearer(x, y - 1))
            || (x + 1 < width && clearer(x + 1, y))
            || (y + 1 < height && clearer(x, y + 1));
        if on_edge {
            let is_light = pixel.to_luma().0[0] >= LIGHT;
            light |= is_light;
            dark |= !is_light;
        }
    }
    [(dark, u8::MAX), (light, 0)]
        .into_iter()
        .filter_map(|(needed, paper)| needed.then_some(paper))
        .collect()
}

pub fn on_paper(image: &RgbaImage, paper: u8) -> RgbImage {
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, alpha] = image.get_pixel(x, y).0;
        let alpha = u32::from(alpha);
        let over = |shade: u8| {
            ((u32::from(shade) * alpha + u32::from(paper) * (255 - alpha) + 127) / 255) as u8
        };
        Rgb([over(r), over(g), over(b)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn drawn(background: [u8; 4], marks: &[[u8; 4]]) -> RgbaImage {
        let mut image = RgbaImage::from_pixel(40, 10, Rgba(background));
        for (mark, left) in marks.iter().zip((5..).step_by(10)) {
            for (x, y) in (3..7).flat_map(|y| (left..left + 4).map(move |x| (x, y))) {
                image.put_pixel(x, y, Rgba(*mark));
            }
        }
        image
    }

    #[test]
    fn a_clear_background_gets_the_paper_its_marks_show_on() {
        const CLEAR: [u8; 4] = [0, 0, 0, 0];
        const BLACK: [u8; 4] = [0, 0, 0, 255];
        const WHITE: [u8; 4] = [255, 255, 255, 255];
        for (background, marks, wanted) in [
            (WHITE, &[BLACK][..], &[][..]),
            (CLEAR, &[], &[]),
            (CLEAR, &[BLACK], &[255]),
            (CLEAR, &[WHITE], &[0]),
            ([255, 255, 255, 0], &[WHITE], &[0]),
            (CLEAR, &[BLACK, WHITE], &[255, 0]),
            (CLEAR, &[[60, 60, 60, 1]], &[255]),
            ([0, 0, 0, 40], &[BLACK], &[255]),
        ] {
            assert_eq!(papers(&drawn(background, marks)), wanted, "{marks:?}");
        }
    }

    #[test]
    fn half_clear_colours_mix_with_the_paper() {
        let image = RgbaImage::from_pixel(1, 1, Rgba([200, 100, 0, 51]));
        assert_eq!(on_paper(&image, 255).get_pixel(0, 0).0, [244, 224, 204]);
        assert_eq!(on_paper(&image, 0).get_pixel(0, 0).0, [40, 20, 0]);
    }
}
