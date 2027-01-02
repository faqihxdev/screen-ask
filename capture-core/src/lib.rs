use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Deserialize)]
pub struct Selection {
    pub rect: [u32; 4],
    pub strokes: Vec<Vec<[f32; 2]>>,
    #[serde(default)]
    pub arrows: Vec<[[f32; 2]; 2]>,
    pub redactions: Vec<[u32; 4]>,
    pub scale: f32,
}

impl Frame {
    pub fn render(&self, selection: Selection) -> Result<Frame> {
        let [x, y, w, h] = selection.rect;
        ensure!(
            w > 0
                && h > 0
                && w <= self.width
                && h <= self.height
                && x <= self.width - w
                && y <= self.height - h,
            "Select an area inside the display."
        );
        ensure!(
            self.rgba.len() == self.width as usize * self.height as usize * 4,
            "Invalid frame."
        );
        let stride = self.width as usize * 4;
        let mut pixels = if w == self.width && h == self.height {
            self.rgba.clone()
        } else {
            let mut buf = Vec::with_capacity(w as usize * h as usize * 4);
            for row in y..y + h {
                let start = row as usize * stride + x as usize * 4;
                buf.extend_from_slice(&self.rgba[start..start + w as usize * 4]);
            }
            buf
        };
        if !selection.strokes.is_empty() || !selection.arrows.is_empty() {
            let size = tiny_skia::IntSize::from_wh(w, h).context("Invalid size")?;
            let mut map = Pixmap::from_vec(pixels, size).context("Invalid pixels")?;
            ensure!((0.25..=10.).contains(&selection.scale), "Invalid scale.");
            for stroke in selection.strokes {
                mark(&mut map, &stroke, selection.scale)?;
            }
            for [from, to] in selection.arrows {
                arrow(&mut map, from, to, selection.scale)?;
            }
            pixels = map.take();
        }
        // Overwrite all four channels after compositing so ink cannot expose a masked pixel.
        for [left, top, right, bottom] in selection.redactions {
            ensure!(
                left < right && top < bottom && right <= w && bottom <= h,
                "Invalid redaction."
            );
            for row in top..bottom {
                let base = row as usize * w as usize;
                pixels.as_chunks_mut::<4>().0[base + left as usize..base + right as usize]
                    .fill([0, 0, 0, 255]);
            }
        }
        Ok(Frame {
            width: w,
            height: h,
            rgba: pixels,
        })
    }

    pub fn encode_png(&self) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        let mut encoder = png::Encoder::new(&mut output, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_compression(png::Compression::Fast);
        encoder.write_header()?.write_image_data(&self.rgba)?;
        Ok(output)
    }

    pub fn encode(&self, selection: Selection) -> Result<Vec<u8>> {
        self.render(selection)?.encode_png()
    }
}

fn stroke_layers(map: &mut Pixmap, path: &tiny_skia::Path, scale: f32) {
    let mut paint = Paint::default();
    for (color, width) in [(0, 7.), (255, 4.)] {
        paint.set_color_rgba8(color, color, color, 255);
        let pen = Stroke {
            width: width * scale,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        map.stroke_path(path, &paint, &pen, Transform::identity(), None);
    }
}

fn mark(map: &mut Pixmap, points: &[[f32; 2]], scale: f32) -> Result<()> {
    let Some(&[x, y]) = points.first() else {
        return Ok(());
    };
    let mut path = PathBuilder::new();
    path.move_to(x, y);
    if points.len() == 1 {
        path.line_to(x + 0.01, y);
    }
    for &[a, b] in &points[1..] {
        path.line_to(a, b);
    }
    let path = path.finish().context("Invalid stroke")?;
    stroke_layers(map, &path, scale);
    Ok(())
}

fn arrow(map: &mut Pixmap, [x0, y0]: [f32; 2], [x1, y1]: [f32; 2], scale: f32) -> Result<()> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = dx.hypot(dy);
    if len < 0.5 {
        return Ok(());
    }
    let angle = dy.atan2(dx);
    let head = (14. * scale).min(len * 0.55).max(6. * scale);
    let spread = 0.49_f32; // ~28 deg
    let left = [
        x1 - head * (angle - spread).cos(),
        y1 - head * (angle - spread).sin(),
    ];
    let right = [
        x1 - head * (angle + spread).cos(),
        y1 - head * (angle + spread).sin(),
    ];
    let mut path = PathBuilder::new();
    path.move_to(x0, y0);
    path.line_to(x1, y1);
    path.move_to(left[0], left[1]);
    path.line_to(x1, y1);
    path.line_to(right[0], right[1]);
    let path = path.finish().context("Invalid arrow")?;
    stroke_layers(map, &path, scale);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn render(rect: [u32; 4], strokes: Vec<Vec<[f32; 2]>>) -> Result<Vec<u8>> {
        masked(rect, strokes, vec![])
    }
    fn masked(
        rect: [u32; 4],
        strokes: Vec<Vec<[f32; 2]>>,
        redactions: Vec<[u32; 4]>,
    ) -> Result<Vec<u8>> {
        let frame = Frame {
            width: 24,
            height: 16,
            rgba: (0..384).flat_map(|i| [i as u8, 1, 2, 255]).collect(),
        };
        let bytes = frame.encode(Selection {
            rect,
            strokes,
            arrows: vec![],
            redactions,
            scale: 1.,
        })?;
        let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info()?;
        let mut output = vec![0; decoder.output_buffer_size().unwrap()];
        let info = decoder.next_frame(&mut output)?;
        assert_eq!((info.width, info.height), (rect[2], rect[3]));
        Ok(output)
    }
    #[test]
    fn redactions_replace_pixels_including_ink_and_reject_bad_bounds() {
        let rect = [3, 4, 12, 10];
        let pen = vec![vec![[0., 4.], [12., 4.]]];
        let original = render(rect, pen.clone()).unwrap();
        let output = masked(rect, pen, vec![[0, 0, 4, 6], [3, 4, 12, 10]]).unwrap();
        for (i, pixel) in output.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % 12, i / 12);
            if (x < 4 && y < 6) || (x >= 3 && y >= 4) {
                assert_eq!(pixel, &[0, 0, 0, 255]);
            } else {
                assert_eq!(pixel, &original[i * 4..i * 4 + 4]);
            }
        }
        for bad in [
            [0, 0, 13, 10],
            [1, 1, 1, 3],
            [5, 6, 4, 8],
            [0, 0, 12, u32::MAX],
        ] {
            assert!(masked(rect, vec![], vec![bad]).is_err());
        }
    }
    #[test]
    fn includes_only_selected_pixels() {
        assert_eq!(
            render([22, 14, 2, 2], vec![]).unwrap(),
            [
                102, 1, 2, 255, 103, 1, 2, 255, 126, 1, 2, 255, 127, 1, 2, 255
            ]
        );
        assert_eq!(render([0, 0, 24, 16], vec![]).unwrap().len(), 1536);
    }
    #[test]
    fn rejects_invalid_bounds() {
        for rect in [
            [0, 0, 0, 1],
            [0, 15, 24, 2],
            [u32::MAX, 0, 1, 1],
            [1, 1, u32::MAX, 1],
        ] {
            assert!(render(rect, vec![]).is_err());
        }
    }
    #[test]
    fn pen_is_crop_relative_and_clipped() {
        let bytes = render([10, 4, 10, 10], vec![vec![[-5., 5.], [18., 5.]]]).unwrap();
        assert_eq!(&bytes[200..204], &[255; 4]);
        assert_eq!(&bytes[80..84], &[0, 0, 0, 255]);
        assert_eq!(&bytes[..4], &[106, 1, 2, 255]);
    }
    #[test]
    fn arrows_render_with_head_and_are_covered_by_redactions() {
        let frame = Frame {
            width: 40,
            height: 30,
            rgba: [90, 90, 90, 255].repeat(40 * 30),
        };
        let rendered = frame
            .render(Selection {
                rect: [0, 0, 40, 30],
                strokes: vec![],
                arrows: vec![[[4., 15.], [30., 15.]]],
                redactions: vec![[24, 10, 36, 20]],
                scale: 1.,
            })
            .unwrap();
        let px = |x: u32, y: u32| {
            let i = (y * 40 + x) as usize * 4;
            &rendered.rgba[i..i + 4]
        };
        // White shaft core and black halo remain visible outside the redaction.
        assert_eq!(px(12, 15), &[255, 255, 255, 255]);
        assert_eq!(px(12, 12), &[0, 0, 0, 255]);
        // Redaction completely replaces the arrow tip and wings with opaque black.
        for y in 10..20 {
            for x in 24..36 {
                assert_eq!(px(x, y), &[0, 0, 0, 255]);
            }
        }
        // Frame stays reusable across multiple renders (needed for copy + send).
        let unmasked = frame
            .render(Selection {
                rect: [0, 0, 40, 30],
                strokes: vec![],
                arrows: vec![[[4., 15.], [30., 15.]]],
                redactions: vec![],
                scale: 1.,
            })
            .unwrap();
        let tip = (15 * 40 + 30) as usize * 4;
        assert_eq!(&unmasked.rgba[tip..tip + 4], &[255, 255, 255, 255]);
        // Arrowhead wing above the shaft near the tip is drawn (not background 90).
        let wing = (12 * 40 + 24) as usize * 4;
        assert_ne!(&unmasked.rgba[wing..wing + 4], &[90, 90, 90, 255]);
    }
}
