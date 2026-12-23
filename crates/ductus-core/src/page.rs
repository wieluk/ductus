use crate::Rgba;

pub const UNITS_PER_MM: f64 = 96.0 / 25.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaperSize {
    #[default]
    A4,
    A5,
    Letter,
}

impl PaperSize {
    pub const ALL: [PaperSize; 3] = [PaperSize::A4, PaperSize::A5, PaperSize::Letter];

    pub fn mm(self) -> (f64, f64) {
        match self {
            PaperSize::A4 => (210.0, 297.0),
            PaperSize::A5 => (148.0, 210.0),
            PaperSize::Letter => (215.9, 279.4),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PaperSize::A4 => "a4",
            PaperSize::A5 => "a5",
            PaperSize::Letter => "letter",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum PageKind {
    #[default]
    Endless,
    Paper {
        size: PaperSize,
        orientation: Orientation,
    },
    Pdf,
}

impl PageKind {
    pub fn sheet_size(&self) -> Option<(f64, f64)> {
        match *self {
            PageKind::Endless | PageKind::Pdf => None,
            PageKind::Paper { size, orientation } => {
                let (w, h) = size.mm();
                let (w, h) = match orientation {
                    Orientation::Portrait => (w, h),
                    Orientation::Landscape => (h, w),
                };
                Some((w * UNITS_PER_MM, h * UNITS_PER_MM))
            }
        }
    }
}

pub const SHEET_GAP: f64 = 24.0;

pub const UNITS_PER_POINT: f64 = 96.0 / 72.0;

pub type SheetRect = (f64, f64, f64, f64);

pub fn stack_sheets(sizes: &[(f64, f64)]) -> Vec<SheetRect> {
    let widest = sizes.iter().map(|s| s.0).fold(0.0, f64::max);
    let mut y = 0.0;
    sizes
        .iter()
        .map(|&(w, h)| {
            let rect = (((widest - w) / 2.0).round(), y, w, h);
            y += h + SHEET_GAP;
            rect
        })
        .collect()
}

/// The sheet a thing starting at `y` belongs to: the gap below a sheet still counts.
pub fn sheet_at(sheets: &[SheetRect], y: f64) -> Option<usize> {
    sheets
        .iter()
        .position(|&(_, top, _, h)| y < top + h + SHEET_GAP / 2.0)
        .or(sheets.len().checked_sub(1))
}

/// Where a sheet comes from when a PDF's pages are moved, turned, deleted or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetEdit {
    /// The sheet it was before; a blank one is only as large as that sheet.
    pub from: usize,
    /// Clockwise quarter turns.
    pub turns: u8,
    pub blank: bool,
}

impl SheetEdit {
    pub fn keep(from: usize) -> Self {
        Self {
            from,
            turns: 0,
            blank: false,
        }
    }
}

/// Every sheet stays, and an empty one follows sheet `after`.
pub fn with_blank_after(count: usize, after: usize) -> Vec<SheetEdit> {
    let mut edits: Vec<SheetEdit> = (0..count).map(SheetEdit::keep).collect();
    if let Some(&like) = edits.get(after) {
        edits.insert(
            after + 1,
            SheetEdit {
                blank: true,
                ..like
            },
        );
    }
    edits
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PatternStyle {
    Blank,
    Lined,
    Grid,
    #[default]
    Dotted,
    /// Ruled, with a column for keywords and room for a summary.
    Cornell,
    /// Staves of five lines.
    Music,
    /// A grid of triangles.
    Isometric,
}

/// A staff's five lines and the room below it, in line distances.
pub const STAFF_PERIOD: i64 = 10;

impl PatternStyle {
    pub const ALL: [PatternStyle; 7] = [
        PatternStyle::Blank,
        PatternStyle::Lined,
        PatternStyle::Grid,
        PatternStyle::Dotted,
        PatternStyle::Cornell,
        PatternStyle::Music,
        PatternStyle::Isometric,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PatternStyle::Blank => "blank",
            PatternStyle::Lined => "lined",
            PatternStyle::Grid => "grid",
            PatternStyle::Dotted => "dotted",
            PatternStyle::Cornell => "cornell",
            PatternStyle::Music => "music",
            PatternStyle::Isometric => "isometric",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Narrow, normal and wide.
    pub fn spacings(self) -> [f64; 3] {
        let mm = match self {
            PatternStyle::Lined | PatternStyle::Cornell => [6.0, 8.0, 10.0],
            PatternStyle::Music => [1.75, 2.0, 2.5],
            _ => [4.0, 5.0, 7.0],
        };
        mm.map(|v| v * UNITS_PER_MM)
    }

    pub fn default_spacing(self) -> f64 {
        self.spacings()[1]
    }

    /// Whether the pattern has a line this many line distances below its start.
    pub fn has_row(self, row: i64) -> bool {
        self != PatternStyle::Music || row.rem_euclid(STAFF_PERIOD) < 5
    }

    /// Which of `spacings` is closest to `spacing`.
    pub fn spacing_level(self, spacing: f64) -> usize {
        let spacings = self.spacings();
        (0..spacings.len())
            .min_by(|&a, &b| {
                (spacings[a] - spacing)
                    .abs()
                    .total_cmp(&(spacings[b] - spacing).abs())
            })
            .unwrap_or(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBackground {
    pub pattern: PatternStyle,
    pub spacing: f64,
    pub paper: Rgba,
    pub ink: Rgba,
}

impl Default for PageBackground {
    fn default() -> Self {
        let pattern = PatternStyle::default();
        Self {
            pattern,
            spacing: pattern.default_spacing(),
            paper: Rgba::rgb(0.99, 0.99, 0.98),
            ink: Rgba::rgb(0.66, 0.68, 0.76),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PageSettings {
    pub kind: PageKind,
    pub background: PageBackground,
}

/// Where a sheet's pattern goes, as corners (x0, y0, x1, y1).
#[derive(Debug, Clone, PartialEq)]
pub struct Ruling {
    pub area: (f64, f64, f64, f64),
    /// The pattern's first line and column.
    pub origin: (f64, f64),
    /// Red lines, from (x0, y0) to (x1, y1).
    pub marks: Vec<(f64, f64, f64, f64)>,
}

/// The lines of a triangle grid with sides of `side` inside `area`.
pub fn isometric_lines(
    side: f64,
    origin: (f64, f64),
    area: (f64, f64, f64, f64),
) -> Vec<(f64, f64, f64, f64)> {
    let (x0, y0, x1, y1) = area;
    if side <= 0.0 || x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let column = side * 3f64.sqrt() / 2.0;
    let (first, last) = (
        ((x0 - origin.0) / column).ceil() as i64,
        ((x1 - origin.0) / column).floor() as i64,
    );
    for k in first..=last {
        let x = origin.0 + k as f64 * column;
        lines.push((x, y0, x, y1));
    }
    for slope in [1.0 / 3f64.sqrt(), -1.0 / 3f64.sqrt()] {
        // Where a line through (x, y) crosses the origin's column, in sides.
        let row = |x: f64, y: f64| (y - origin.1 - (x - origin.0) * slope) / side;
        let corners = [row(x0, y0), row(x1, y0), row(x0, y1), row(x1, y1)];
        let low = corners.iter().copied().fold(f64::INFINITY, f64::min);
        let high = corners.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        for k in low.ceil() as i64..=high.floor() as i64 {
            let start = origin.1 + k as f64 * side;
            let x_at = |y: f64| origin.0 + (y - start) / slope;
            let y_at = |x: f64| start + (x - origin.0) * slope;
            let (a, b) = (x_at(y0).min(x_at(y1)), x_at(y0).max(x_at(y1)));
            let (from, to) = (a.max(x0), b.min(x1));
            if from < to {
                lines.push((from, y_at(from), to, y_at(to)));
            }
        }
    }
    lines
}

/// The red line at the left of ruled paper.
pub const MARGIN_LINE: Rgba = Rgba::rgb(0.91, 0.55, 0.6);

impl PageSettings {
    /// A pattern spacing from a file is kept between 1 and 100 mm.
    pub fn sanitized(mut self) -> Self {
        let spacing = self.background.spacing;
        self.background.spacing = if spacing.is_finite() {
            spacing.clamp(UNITS_PER_MM, 100.0 * UNITS_PER_MM)
        } else {
            self.background.pattern.default_spacing()
        };
        self
    }

    /// Where the pattern goes on a sheet with these corners, or on that part of an endless page.
    pub fn ruling(&self, sheet: (f64, f64, f64, f64)) -> Ruling {
        const MM: f64 = UNITS_PER_MM;
        let (x0, y0, x1, y1) = sheet;
        let (width, height) = (x1 - x0, y1 - y0);
        let spacing = self.background.spacing;
        let mut ruling = Ruling {
            area: sheet,
            origin: (x0, y0),
            marks: Vec::new(),
        };
        if self.kind == PageKind::Endless {
            ruling.origin = (0.0, 0.0);
            if self.background.pattern == PatternStyle::Cornell {
                let cue = 55.0 * MM;
                ruling.marks.push((cue, y0, cue, y1));
            }
            return ruling;
        }
        // Lines start below the heading room; a unit more keeps the first one inside the area.
        let below = |top: f64| ((x0, y0 + top - 1.0, x1, y1), (x0, y0 + top));
        match self.background.pattern {
            PatternStyle::Lined => {
                (ruling.area, ruling.origin) = below(25.0 * MM);
                let margin = x0 + 25.0 * MM;
                ruling.marks.push((margin, y0, margin, y1));
            }
            PatternStyle::Cornell if spacing > 0.0 => {
                let top = 25.0 * MM;
                (ruling.area, ruling.origin) = below(top);
                let heading = y0 + top;
                let cue = x0 + (55.0 * MM).min(width * 0.28);
                // The summary starts on one of the lines.
                let room = height - top - (50.0 * MM).min(height * 0.2);
                let summary = heading + (room / spacing).floor() * spacing;
                ruling.marks = vec![
                    (x0, heading, x1, heading),
                    (cue, heading, cue, summary),
                    (x0, summary, x1, summary),
                ];
            }
            PatternStyle::Music if spacing > 0.0 => {
                let (top, side) = (20.0 * MM, 15.0 * MM);
                // Whole staves only.
                let room = height - top - 15.0 * MM - 4.0 * spacing;
                let staves = (room / (STAFF_PERIOD as f64 * spacing)).floor().max(0.0);
                let bottom = y0 + top + (staves * STAFF_PERIOD as f64 + 4.0) * spacing;
                ruling.area = (x0 + side, y0 + top - 1.0, x1 - side, bottom + 1.0);
                ruling.origin = (x0 + side, y0 + top);
            }
            _ => {}
        }
        ruling
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_stack_and_center() {
        let sheets = stack_sheets(&[(100.0, 50.0), (60.0, 80.0)]);
        assert_eq!(sheets[0], (0.0, 0.0, 100.0, 50.0));
        assert_eq!(sheets[1], (20.0, 50.0 + SHEET_GAP, 60.0, 80.0));
    }

    #[test]
    fn templates_fit_their_sheet() {
        for pattern in PatternStyle::ALL {
            let settings = PageSettings {
                kind: PageKind::Paper {
                    size: PaperSize::A5,
                    orientation: Orientation::Portrait,
                },
                background: PageBackground {
                    pattern,
                    spacing: pattern.default_spacing(),
                    ..PageBackground::default()
                },
            };
            let ruling = settings.ruling((10.0, 20.0, 570.0, 813.0));
            for (x0, y0, x1, y1) in ruling.marks.iter().copied().chain([ruling.area]) {
                assert!(x0 >= 10.0 && x1 <= 570.0 && x0 <= x1, "{pattern:?}");
                assert!(y0 >= 20.0 && y1 <= 813.0 && y0 <= y1, "{pattern:?}");
            }
        }
    }

    #[test]
    fn isometric_lines_meet_in_triangles() {
        let area = (0.0, 0.0, 100.0, 80.0);
        let lines = isometric_lines(20.0, (0.0, 0.0), area);
        for &(x0, y0, x1, y1) in &lines {
            for (x, y) in [(x0, y0), (x1, y1)] {
                assert!((-1e-6..=100.0 + 1e-6).contains(&x) && (-1e-6..=80.0 + 1e-6).contains(&y));
            }
        }
        // All three directions pass through a corner of the grid.
        let (x, y) = (20.0 * 3f64.sqrt() / 2.0, 30.0);
        let through = lines.iter().filter(|&&(x0, y0, x1, y1)| {
            let cross = (x1 - x0) * (y - y0) - (y1 - y0) * (x - x0);
            cross.abs() / (x1 - x0).hypot(y1 - y0) < 1e-6
        });
        assert_eq!(through.count(), 3);
    }

    #[test]
    fn names_round_trip() {
        for s in PaperSize::ALL {
            assert_eq!(PaperSize::from_name(s.name()), Some(s));
        }
        for p in PatternStyle::ALL {
            assert_eq!(PatternStyle::from_name(p.name()), Some(p));
        }
    }
}
