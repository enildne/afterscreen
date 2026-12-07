use afterscreen_protocol::input::InputSide;

use crate::geometry::{Point, Rect};

/// The edge of the sender's own screens the pointer leaves by (port of the Mac `InputEdge`).
/// Desktop coordinates, top left origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputEdge {
    pub side: InputSide,
    pub line: f32,
    pub start: f32,
    pub length: f32,
}

impl InputEdge {
    pub fn new(side: InputSide, line: f32, start: f32, length: f32) -> Self {
        Self { side, line, start, length }
    }

    /// The edge on `side`: the streamed (virtual) display's own, when nothing lies beyond it on that side.
    /// Else the edge of the physical screens; a virtual display beside or past it blocks that edge: then the edge of
    /// all the screens, the virtual one's included.
    pub fn at(side: InputSide, physical: &[Rect], virtual_screens: &[Rect]) -> Option<Self> {
        let extreme = |r: &Rect| match side {
            InputSide::Right => r.right(),
            InputSide::Left => r.left,
            InputSide::Top => r.top,
            InputSide::Bottom => r.bottom(),
        };
        let outermost = |screens: &[Rect]| -> Option<f32> {
            let values = screens.iter().map(extreme);
            match side {
                InputSide::Right | InputSide::Bottom => values.reduce(f32::max),
                _ => values.reduce(f32::min),
            }
        };
        let blocks = |v: &Rect, o: f32| match side {
            InputSide::Right => v.left >= o - 1.0,
            InputSide::Left => v.right() <= o + 1.0,
            InputSide::Top => v.bottom() <= o + 1.0,
            InputSide::Bottom => v.top >= o - 1.0,
        };
        let along = |r: &Rect| if side.runs_vertically() { (r.top, r.height) } else { (r.left, r.width) };
        // Whether any other screen lies beyond v on side, over some of its length
        let has_neighbour = |v: &Rect, all: &[Rect]| {
            all.iter().any(|r| {
                if r == v {
                    return false;
                }
                let beyond = match side {
                    InputSide::Right => r.left >= v.right() - 1.0,
                    InputSide::Left => r.right() <= v.left + 1.0,
                    InputSide::Top => r.bottom() <= v.top + 1.0,
                    InputSide::Bottom => r.top >= v.bottom() - 1.0,
                };
                let overlap = if side.runs_vertically() {
                    r.bottom().min(v.bottom()) - r.top.max(v.top)
                } else {
                    r.right().min(v.right()) - r.left.max(v.left)
                };
                beyond && overlap > 0.0
            })
        };

        let everything: Vec<Rect> = physical.iter().chain(virtual_screens.iter()).copied().collect();
        for v in virtual_screens {
            if has_neighbour(v, &everything) {
                continue;
            }
            let (start, length) = along(v);
            return Some(Self::new(side, extreme(v), start, length));
        }

        let mut screens: &[Rect] = physical;
        if let Some(outer) = outermost(physical) {
            if virtual_screens.iter().any(|v| blocks(v, outer)) {
                screens = &everything;
            }
        }
        if screens.is_empty() {
            screens = virtual_screens;
        }
        // Screens stacked along the edge make one edge: from the first to the last
        let o = outermost(screens)?;
        let at_edge: Vec<&Rect> = screens.iter().filter(|s| extreme(s) == o).collect();
        if at_edge.is_empty() {
            return None;
        }
        let first = at_edge.iter().map(|s| along(s).0).fold(f32::INFINITY, f32::min);
        let last = at_edge.iter().map(|s| along(s).0 + along(s).1).fold(f32::NEG_INFINITY, f32::max);
        Some(Self::new(side, o, first, last - first))
    }

    /// How far inside the edge `p` is; negative past it.
    pub fn depth(&self, p: Point) -> f32 {
        match self.side {
            InputSide::Right => self.line - p.x,
            InputSide::Left => p.x - self.line,
            InputSide::Top => p.y - self.line,
            InputSide::Bottom => self.line - p.y,
        }
    }

    fn across(&self, p: Point) -> f32 {
        if self.side.runs_vertically() { p.y } else { p.x }
    }

    fn within(&self, p: Point) -> bool {
        let a = self.across(p);
        a >= self.start && a < self.start + self.length
    }

    /// A move outward at the edge, on the screen that holds it. Any sideways part of the move does not matter.
    pub fn is_pushing(&self, p: Point, dx: f32, dy: f32) -> bool {
        if !self.within(p) {
            return false;
        }
        match self.side {
            InputSide::Right => dx > 0.0 && p.x >= self.line - 1.5,
            InputSide::Left => dx < 0.0 && p.x <= self.line + 1.5,
            InputSide::Top => dy < 0.0 && p.y <= self.line + 1.5,
            InputSide::Bottom => dy > 0.0 && p.y >= self.line - 1.5,
        }
    }

    /// 0..1 along the edge: down for right and left, across for top and bottom.
    pub fn fraction(&self, p: Point) -> f32 {
        ((self.across(p) - self.start) / self.length.max(1.0)).clamp(0.0, 1.0)
    }

    /// Just inside the edge, `fraction` of the way along it.
    pub fn point(&self, fraction: f32) -> Point {
        let a = self.start + fraction.clamp(0.0, 1.0) * (self.length - 1.0);
        match self.side {
            InputSide::Right => Point::new(self.line - 2.0, a),
            InputSide::Left => Point::new(self.line + 2.0, a),
            InputSide::Top => Point::new(a, self.line + 2.0),
            InputSide::Bottom => Point::new(a, self.line - 2.0),
        }
    }
}
