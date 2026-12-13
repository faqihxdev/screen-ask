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
    pub scale: f32,
}

impl Frame {
    pub fn encode(self, selection: Selection) -> Result<Vec<u8>> {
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
            self.rgba
        } else {
            let mut buf = Vec::with_capacity(w as usize * h as usize * 4);
            for row in y..y + h {
                let start = row as usize * stride + x as usize * 4;
                buf.extend_from_slice(&self.rgba[start..start + w as usize * 4]);
            }
            buf
        };
        if !selection.strokes.is_empty() {
            let size = tiny_skia::IntSize::from_wh(w, h).context("Invalid size")?;
            let mut map = Pixmap::from_vec(pixels, size).context("Invalid pixels")?;
            ensure!((0.25..=10.).contains(&selection.scale), "Invalid scale.");
            for stroke in selection.strokes {
                mark(&mut map, &stroke, selection.scale)?;
            }
            pixels = map.take();
        }
        let mut output = Vec::new();
        let mut encoder = png::Encoder::new(&mut output, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_compression(png::Compression::Fast);
        encoder.write_header()?.write_image_data(&pixels)?;
        Ok(output)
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
    let mut paint = Paint::default();
    for (color, width) in [(0, 7.), (255, 4.)] {
        paint.set_color_rgba8(color, color, color, 255);
        let pen = Stroke {
            width: width * scale,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        map.stroke_path(&path, &paint, &pen, Transform::identity(), None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn render(rect: [u32; 4], strokes: Vec<Vec<[f32; 2]>>) -> Result<Vec<u8>> {
        let frame = Frame {
            width: 24,
            height: 16,
            rgba: (0..384).flat_map(|i| [i as u8, 1, 2, 255]).collect(),
        };
        let bytes = frame.encode(Selection {
            rect,
            strokes,
            scale: 1.,
        })?;
        let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info()?;
        let mut output = vec![0; decoder.output_buffer_size().unwrap()];
        let info = decoder.next_frame(&mut output)?;
        assert_eq!((info.width, info.height), (rect[2], rect[3]));
        Ok(output)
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
}
