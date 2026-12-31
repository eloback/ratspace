//! Scale pane pictures onto one canvas, laid out as in Space.
use super::Frame;
use anyhow::{Result, ensure};
use image::{Rgba, RgbaImage, imageops};
use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use serde_json::{Value, json};

/// Longest side of the picture in pixels.
const LIMIT: f64 = 2560.;
/// Keep pane IDs readable when a large canvas shrinks.
const MIN_HEADER: f64 = 16.;

pub(crate) struct Picture {
    pub id: String,
    pub title: String,
    pub position: (f64, f64),
    pub size: (u16, u16),
    pub inset: (u16, u16),
    /// Missing for a folded pane or an app without a frame.
    pub content: Option<Frame>,
}

/// Panes from back to front, in cells of the given font.
pub(crate) struct SpaceFrame {
    pub pictures: Vec<Picture>,
    pub font: String,
    pub size: f32,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
}

#[derive(Clone, Copy)]
struct Canvas {
    origin: (f64, f64),
    /// Pixels per cell in each direction.
    cell: (f64, f64),
    /// Reduction from the original size, never above 1.
    scale: f64,
    size: (u32, u32),
}

impl Canvas {
    fn new(pictures: &[Picture], (cw, ch): (usize, usize)) -> Self {
        let mut min = (f64::INFINITY, f64::INFINITY);
        let mut max = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in pictures {
            min = (min.0.min(p.position.0), min.1.min(p.position.1));
            max = (
                max.0.max(p.position.0 + f64::from(p.size.0)),
                max.1.max(p.position.1 + f64::from(p.size.1)),
            );
        }
        // Two columns and one row of margin on each side.
        let width = (max.0 - min.0 + 4.) * cw as f64;
        let height = (max.1 - min.1 + 2.) * ch as f64;
        let scale = (LIMIT / width).min(LIMIT / height).min(1.);
        Self {
            origin: (min.0 - 2., min.1 - 1.),
            cell: (cw as f64 * scale, ch as f64 * scale),
            scale,
            size: (
                (width * scale).round().max(1.) as u32,
                (height * scale).round().max(1.) as u32,
            ),
        }
    }

    /// Pixel bounds as left, top, width and height. Never empty.
    fn area(&self, p: &Picture) -> [u32; 4] {
        let at = |value: f64, origin: f64, cell: f64| ((value - origin) * cell).round() as u32;
        let (x, y) = p.position;
        let left = at(x, self.origin.0, self.cell.0);
        let top = at(y, self.origin.1, self.cell.1);
        let right = at(x + f64::from(p.size.0), self.origin.0, self.cell.0);
        let bottom = at(y + f64::from(p.size.1), self.origin.1, self.cell.1);
        [left, top, (right - left).max(1), (bottom - top).max(1)]
    }
}

fn fill(image: &mut RgbaImage, [x, y, w, h]: [u32; 4], color: [u8; 3]) {
    let [r, g, b] = color;
    for v in y..(y + h).min(image.height()) {
        for u in x..(x + w).min(image.width()) {
            image.put_pixel(u, v, Rgba([r, g, b, 255]));
        }
    }
}

impl SpaceFrame {
    fn mix(&self, amount: f32) -> [u8; 3] {
        std::array::from_fn(|i| {
            let (bg, fg) = (f32::from(self.bg[i]), f32::from(self.fg[i]));
            (bg + (fg - bg) * amount) as u8
        })
    }

    /// Draw the ID and title at their final size, so scaling can't blur them.
    fn header(&self, picture: &Picture, width: u32, cell: f64) -> Result<Option<RgbaImage>> {
        let shrink = (cell.max(MIN_HEADER) / cell.max(1.)).max(1.);
        let row = |size: f32| {
            let probe = ratatui_smithay::RatatuiSmithay::new(
                1,
                1,
                size,
                self.font.clone(),
                self.fg,
                self.bg,
            )?;
            anyhow::Ok(probe.cell_pixel_size())
        };
        let full = row(self.size)?;
        let size = (f64::from(self.size) * cell * shrink / full.1 as f64) as f32;
        let columns = width as usize / row(size)?.0.max(1);
        if columns == 0 {
            return Ok(None);
        }
        let mut cells = Buffer::empty(Rect::new(0, 0, columns.min(4096) as u16, 1));
        let [r, g, b] = self.fg;
        let [u, v, w] = self.mix(0.25);
        cells.set_stringn(
            0,
            0,
            format!("{} {}", picture.id, picture.title),
            columns,
            Style::new()
                .fg(ratatui::style::Color::Rgb(r, g, b))
                .bg(ratatui::style::Color::Rgb(u, v, w)),
        );
        Frame::Pane {
            cells,
            overlay: None,
            font: self.font.clone(),
            size,
            fg: self.fg,
            bg: self.mix(0.25),
        }
        .image()
        .map(Some)
    }

    pub(super) fn draw(mut self) -> Result<(RgbaImage, Value)> {
        ensure!(!self.pictures.is_empty(), "Space is empty");
        let probe = ratatui_smithay::RatatuiSmithay::new(
            1,
            1,
            self.size,
            self.font.clone(),
            self.fg,
            self.bg,
        )?;
        let canvas = Canvas::new(&self.pictures, probe.cell_pixel_size());
        let mut image = RgbaImage::new(canvas.size.0, canvas.size.1);
        fill(
            &mut image,
            [0, 0, canvas.size.0, canvas.size.1],
            self.mix(0.12),
        );
        let mut panes = Vec::with_capacity(self.pictures.len());
        for mut picture in std::mem::take(&mut self.pictures) {
            let area = canvas.area(&picture);
            let [x, y, width, height] = area;
            fill(&mut image, area, self.mix(0.4));
            if width > 2 && height > 2 {
                fill(&mut image, [x + 1, y + 1, width - 2, height - 2], self.bg);
            }
            let (side, top) = (
                (f64::from(picture.inset.0) * canvas.cell.0).round().max(1.) as u32,
                (f64::from(picture.inset.1) * canvas.cell.1).round().max(1.) as u32,
            );
            // One pane that can't be drawn shouldn't cost the whole picture.
            let content = picture.content.take().and_then(|c| c.image().ok());
            let captured = content.is_some();
            if let Some(content) = content
                && width > side * 2
                && height > top + side
            {
                // Mid-animation a pane still has its old size. Fit, never stretch.
                let room = (width - side * 2, height - top - side);
                let scale = canvas
                    .scale
                    .min(f64::from(room.0) / f64::from(content.width()))
                    .min(f64::from(room.1) / f64::from(content.height()));
                let extent = |n: u32| (f64::from(n) * scale).round().max(1.) as u32;
                let (w, h) = (extent(content.width()), extent(content.height()));
                let content = if (w, h) == content.dimensions() {
                    content
                } else {
                    imageops::resize(&content, w, h, imageops::FilterType::Triangle)
                };
                imageops::overlay(&mut image, &content, (x + side).into(), (y + top).into());
            }
            if let Some(header) = self.header(&picture, width, canvas.cell.1)? {
                imageops::overlay(&mut image, &header, x.into(), y.into());
            }
            panes.push(json!({
                "id": picture.id, "x": x, "y": y, "width": width, "height": height,
                "captured": captured
            }));
        }
        Ok((image, Value::Array(panes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(x: f64, y: f64, w: u16, h: u16) -> Picture {
        Picture {
            id: "pane-1".into(),
            title: String::new(),
            position: (x, y),
            size: (w, h),
            inset: (1, 1),
            content: None,
        }
    }

    #[test]
    fn canvas_keeps_small_layouts_sharp_and_bounds_large_ones() {
        let panes = [picture(-10., -5., 20, 10), picture(20., 5., 30, 10)];
        let canvas = Canvas::new(&panes, (10, 20));
        assert_eq!((canvas.scale, canvas.size), (1., (640, 440)));
        assert_eq!(canvas.area(&panes[0]), [20, 20, 200, 200]);
        assert_eq!(canvas.area(&panes[1]), [320, 220, 300, 200]);

        let far = [picture(-9e8, 0., 80, 24), picture(9e8, 0., 80, 24)];
        let canvas = Canvas::new(&far, (10, 20));
        assert_eq!(canvas.size, (2560, 1));
        for pane in &far {
            let [x, y, w, h] = canvas.area(pane);
            assert!(x <= 2560 && y <= 1 && w == 1 && h == 1);
        }
    }
}
