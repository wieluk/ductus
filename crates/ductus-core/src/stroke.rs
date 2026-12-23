#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkPoint {
    pub x: f64,
    pub y: f64,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub t: u32,
}

impl InkPoint {
    /// Pressed as hard as usual, with the pen upright.
    pub fn at(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            pressure: 0.5,
            tilt_x: 0.0,
            tilt_y: 0.0,
            t: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StrokeId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Pen,
    Highlighter,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba::rgb(0.1, 0.1, 0.12);

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// "#rrggbb", without the alpha.
    pub fn to_hex(self) -> String {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", b(self.r), b(self.g), b(self.b))
    }

    /// From "#rrggbb".
    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.strip_prefix('#').filter(|s| s.len() == 6)?;
        let c = |i: usize| {
            u8::from_str_radix(s.get(i..i + 2)?, 16)
                .ok()
                .map(|v| f32::from(v) / 255.0)
        };
        Some(Self::rgb(c(0)?, c(2)?, c(4)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinePattern {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl LinePattern {
    const ALL: [LinePattern; 3] = [LinePattern::Solid, LinePattern::Dashed, LinePattern::Dotted];

    pub fn name(self) -> &'static str {
        match self {
            LinePattern::Solid => "solid",
            LinePattern::Dashed => "dashed",
            LinePattern::Dotted => "dotted",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    pub tool: Tool,
    pub color: Rgba,
    pub width: f64,
    pub pattern: LinePattern,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            tool: Tool::Pen,
            color: Rgba::BLACK,
            width: 3.0,
            pattern: LinePattern::Solid,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// Shares the id space with strokes, so one selection can hold both.
    pub id: StrokeId,
    pub source: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Clockwise degrees about its centre; the box is the one before it.
    pub angle: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub id: StrokeId,
    pub markdown: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub angle: f64,
    pub scale: f64,
}

impl TextBox {
    pub const FONT_SIZE: f64 = 16.0;

    /// Whether it changed.
    pub(crate) fn rewrite(&mut self, rewrite: &dyn Fn(&str) -> Option<String>) -> bool {
        let markdown = rewrite(&self.markdown);
        let changed = markdown.is_some();
        if let Some(markdown) = markdown {
            self.markdown = markdown;
        }
        changed
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MathBox {
    pub id: StrokeId,
    pub source: String,
    pub syntax: String,
    pub x: f64,
    pub y: f64,
    /// Stored so selecting and sizing the page needn't lay the formula out.
    pub width: f64,
    pub height: f64,
    pub angle: f64,
    pub scale: f64,
    pub color: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub id: StrokeId,
    pub style: StrokeStyle,
    pub points: Vec<InkPoint>,
}

impl Stroke {
    pub fn shift(&mut self, dx: f64, dy: f64) {
        for p in &mut self.points {
            (p.x, p.y) = (p.x + dx, p.y + dy);
        }
    }
}
