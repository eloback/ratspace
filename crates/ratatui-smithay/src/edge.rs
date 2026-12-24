//! A top stroke shares its row with text. Its ends meet the vertical box
//! strokes in the next row at the midpoint of the two outer cells.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Left([u8; 3]),
    Top([u8; 3]),
    Right([u8; 3]),
}

impl Edge {
    pub fn paint(self, row: &mut [u8], y: usize, w: usize, outside: [u8; 3]) {
        let (Self::Left(stroke) | Self::Top(stroke) | Self::Right(stroke)) = self;
        let half = w as f32 * 0.5;
        let thickness = (w as f32 / 7.0).max(1.0);
        let radius = half + thickness * 0.5;
        let py = y as f32 + 0.5;
        if matches!(self, Self::Top(_)) && py > thickness + 0.5 {
            return;
        }
        // Signed distance to the outer arc, sampled at pixel centers.
        // The coverage ramp is one pixel wide on both sides of the stroke.
        let (pixels, _) = row.as_chunks_mut::<4>();
        for (x, pixel) in pixels.iter_mut().enumerate() {
            let dx = match self {
                Self::Left(_) => w as f32 - x as f32 - 0.5,
                Self::Right(_) => x as f32 + 0.5,
                Self::Top(_) => 0.0,
            };
            let depth = if matches!(self, Self::Top(_)) {
                py
            } else if py < radius {
                radius - dx.hypot(radius - py)
            } else {
                radius - dx
            };
            let outer = (0.5 - depth).clamp(0.0, 1.0);
            let inner = (depth - thickness + 0.5).clamp(0.0, 1.0);
            for c in 0..3 {
                pixel[c] = (outer * f32::from(outside[c])
                    + inner * f32::from(pixel[c])
                    + (1.0 - inner - outer) * f32::from(stroke[c]))
                .round() as u8;
            }
        }
    }
}

/// Allocate decoration data only for rows that have contained an edge.
#[derive(Default)]
pub(crate) struct Edges {
    rows: Vec<Vec<Option<Edge>>>,
}

impl Edges {
    pub fn set(&mut self, cols: u16, y: u16, left: i32, right: i32, color: [u8; 3]) {
        let start = left.max(0);
        let end = right.min(i32::from(cols) - 1);
        if start > end {
            return;
        }
        let row = usize::from(y);
        if self.rows.len() <= row {
            self.rows.resize_with(row + 1, Vec::new);
        }
        let cells = &mut self.rows[row];
        cells.resize(usize::from(cols), None);
        cells[start as usize..=end as usize].fill(Some(Edge::Top(color)));
        if left == start {
            cells[start as usize] = Some(Edge::Left(color));
        }
        if right == end {
            cells[end as usize] = Some(Edge::Right(color));
        }
    }

    pub fn cover(&mut self, x: i32, y: i32, width: u16, height: u16) {
        let clip = |start: i32, len: u16, bound: usize| {
            let end = start.saturating_add(i32::from(len)).clamp(0, bound as i32);
            start.clamp(0, end) as usize..end as usize
        };
        let rows = clip(y, height, self.rows.len());
        for row in &mut self.rows[rows] {
            let cols = clip(x, width, row.len());
            row[cols].fill(None);
        }
    }

    pub fn reset(&mut self) {
        for row in &mut self.rows {
            row.clear();
        }
    }

    pub fn occupied_rows(&self) -> impl Iterator<Item = u16> + '_ {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.is_empty())
            .map(|(i, _)| i as u16)
    }

    pub fn ends_in_corner(&self, y: u16) -> bool {
        matches!(self.row(y).last(), Some(Some(Edge::Right(_))))
    }

    pub fn row(&self, y: u16) -> &[Option<Edge>] {
        self.rows.get(usize::from(y)).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_and_overlap_never_create_extra_corners() {
        let mut edges = Edges::default();
        let color = [77, 89, 98];
        edges.set(8, 1, -3, 7, color);
        assert_eq!(edges.row(1)[0], Some(Edge::Top(color)));
        assert!(edges.ends_in_corner(1));
        edges.cover(1, -2, 4, 4);
        assert_eq!(&edges.row(1)[1..5], &[None; 4]);
        edges.set(8, 1, 5, 10, color);
        assert_eq!(edges.row(1)[5], Some(Edge::Left(color)));
        assert!(!edges.ends_in_corner(1));
        edges.reset();
        assert!(edges.row(1).is_empty());
    }

    #[test]
    fn rounded_stroke_meets_the_top_and_side_and_keeps_the_fill_inside() {
        let draw = |edge: Edge, y| {
            let mut row = [[24, 24, 24, 255]; 14];
            edge.paint(row.as_flattened_mut(), y, 14, [0; 3]);
            row
        };
        let left = Edge::Left([96; 3]);
        let right = Edge::Right([96; 3]);
        assert_eq!(draw(left, 0)[0], [0, 0, 0, 255]);
        // The outermost pixel is antialiased. The next one is solid.
        assert_eq!(draw(left, 1)[13], draw(Edge::Top([96; 3]), 1)[0]);
        assert_eq!(draw(left, 20)[6], [96, 96, 96, 255]);
        assert_eq!(draw(left, 20)[12], [24, 24, 24, 255]);
        for y in 0..22 {
            let mut reflected = draw(right, y);
            reflected.reverse();
            assert_eq!(reflected, draw(left, y));
        }
    }
}
