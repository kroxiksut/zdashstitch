// SPDX-License-Identifier: MIT OR Apache-2.0

use zdashstitch_core::formats::Layout;

use crate::workcopy::WorkcopyError;

const WIDTH: usize = 72;
const HEIGHT: usize = 64;

type Grid = [[bool; WIDTH]; HEIGHT];
type Geometry = [u16; 4];

/// Resolve supported, already expanded widgets in page order. Explicit append
/// coordinates belong to the target page and take precedence over draft layout.
pub(crate) fn place<'a>(
    layouts: impl ExactSizeIterator<Item = &'a Layout>,
    append_placements: Option<&[(u32, u32)]>,
) -> Result<Vec<Geometry>, WorkcopyError> {
    place_with_occupied(layouts, append_placements, &[])
}

pub(in crate::portable_lld_review) fn place_with_occupied<'a>(
    layouts: impl ExactSizeIterator<Item = &'a Layout>,
    append_placements: Option<&[(u32, u32)]>,
    existing: &[Geometry],
) -> Result<Vec<Geometry>, WorkcopyError> {
    if append_placements.is_some_and(|placements| placements.len() != layouts.len()) {
        return Err(super::unsupported());
    }
    let mut occupied = [[false; WIDTH]; HEIGHT];
    for &rectangle in existing {
        if rectangle[2] == 0 || rectangle[3] == 0 || !available(&occupied, rectangle) {
            return Err(super::unsupported());
        }
        occupy(&mut occupied, rectangle);
    }
    let mut rectangles = Vec::with_capacity(layouts.len());
    for (index, layout) in layouts.enumerate() {
        let (mut origin, w, h) = match *layout {
            Layout::Fixed { x, y, w, h } => (Some((x, y)), w, h),
            Layout::Auto { w, h } => (None, w, h),
        };
        if let Some(placements) = append_placements {
            let (x, y) = placements[index];
            origin = Some((
                u16::try_from(x).map_err(|_| super::unsupported())?,
                u16::try_from(y).map_err(|_| super::unsupported())?,
            ));
        }
        if w == 0 || h == 0 || usize::from(w) > WIDTH || usize::from(h) > HEIGHT {
            return Err(super::unsupported());
        }
        if let Some((x, y)) = origin {
            let rectangle = [x, y, w, h];
            if !available(&occupied, rectangle) {
                return Err(super::unsupported());
            }
            occupy(&mut occupied, rectangle);
        }
        rectangles.push((origin, w, h));
    }
    rectangles
        .into_iter()
        .map(|(origin, w, h)| {
            if let Some((x, y)) = origin {
                return Ok([x, y, w, h]);
            }
            let fit = (0..=HEIGHT as u16 - h)
                .flat_map(|y| (0..=WIDTH as u16 - w).map(move |x| [x, y, w, h]))
                .find(|rectangle| available(&occupied, *rectangle))
                .ok_or_else(|| WorkcopyError::new("no_layout_space"))?;
            occupy(&mut occupied, fit);
            Ok(fit)
        })
        .collect()
}

fn available(grid: &Grid, [x, y, w, h]: Geometry) -> bool {
    let [x, y, w, h] = [x, y, w, h].map(usize::from);
    x + w <= WIDTH
        && y + h <= HEIGHT
        && grid[y..y + h]
            .iter()
            .all(|row| row[x..x + w].iter().all(|cell| !cell))
}

fn occupy(grid: &mut Grid, [x, y, w, h]: Geometry) {
    let [x, y, w, h] = [x, y, w, h].map(usize::from);
    for row in &mut grid[y..y + h] {
        row[x..x + w].fill(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_search_reserves_existing_and_refuses_full_page() -> Result<(), WorkcopyError> {
        let layouts = [Layout::Auto { w: 18, h: 4 }, Layout::Auto { w: 12, h: 4 }];
        assert_eq!(
            place_with_occupied(layouts.iter(), None, &[[0, 0, 60, 4]])?,
            [[0, 4, 18, 4], [60, 0, 12, 4]]
        );
        assert!(
            matches!(place_with_occupied(layouts.iter(), None, &[[0, 0, 72, 64]]),
            Err(error) if error.code() == "no_layout_space")
        );
        assert!(
            place_with_occupied(layouts.iter(), None, &[[0, 0, 10, 10], [5, 5, 10, 10]]).is_err()
        );
        Ok(())
    }

    #[test]
    fn auto_reserves_fixed_widgets_first_and_wraps_at_grid_edges() -> Result<(), WorkcopyError> {
        let layouts = [
            Layout::Auto { w: 28, h: 16 },
            Layout::Auto { w: 28, h: 16 },
            Layout::Auto { w: 40, h: 16 },
            Layout::Fixed {
                x: 0,
                y: 0,
                w: 44,
                h: 48,
            },
            Layout::Fixed {
                x: 71,
                y: 63,
                w: 1,
                h: 1,
            },
        ];
        assert_eq!(
            place(layouts.iter(), None)?,
            [
                [44, 0, 28, 16],
                [44, 16, 28, 16],
                [0, 48, 40, 16],
                [0, 0, 44, 48],
                [71, 63, 1, 1]
            ]
        );
        Ok(())
    }

    #[test]
    fn exhausted_or_invalid_geometry_is_rejected_and_explicit_append_is_respected()
    -> Result<(), WorkcopyError> {
        let layouts = [
            Layout::Auto { w: 1, h: 64 },
            Layout::Fixed {
                x: 0,
                y: 0,
                w: 72,
                h: 1,
            },
        ];
        assert!(
            matches!(place(layouts.iter(), None), Err(error) if error.code() == "no_layout_space")
        );
        assert!(place(layouts.iter(), Some(&[(0, 0), (0, 63)])).is_err());
        assert!(place(layouts.iter(), Some(&[(72, 0), (0, 63)])).is_err());
        assert!(place(layouts.iter(), Some(&[(u32::MAX, 0), (0, 63)])).is_err());
        let compatible = [Layout::Auto { w: 1, h: 1 }, layouts[1].clone()];
        assert_eq!(
            place(compatible.iter(), Some(&[(71, 62), (0, 63)]))?,
            [[71, 62, 1, 1], [0, 63, 72, 1]]
        );
        Ok(())
    }
}
