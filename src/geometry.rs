//! Framework-neutral geometry in UI-logical pixels: what the protocol, the
//! inventory and the image helpers share.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub(crate) const ORIGIN: Self = Self { x: 0.0, y: 0.0 };

    pub(crate) const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Size<T = f32> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    pub(crate) const fn new(width: T, height: T) -> Self {
        Self { width, height }
    }
}

impl From<Point> for gpui::Point<gpui::Pixels> {
    fn from(p: Point) -> Self {
        gpui::point(gpui::px(p.x), gpui::px(p.y))
    }
}

impl From<gpui::Point<gpui::Pixels>> for Point {
    fn from(p: gpui::Point<gpui::Pixels>) -> Self {
        Self::new(f32::from(p.x), f32::from(p.y))
    }
}

impl From<Size> for gpui::Size<gpui::Pixels> {
    fn from(s: Size) -> Self {
        gpui::size(gpui::px(s.width), gpui::px(s.height))
    }
}

impl From<gpui::Size<gpui::Pixels>> for Size {
    fn from(s: gpui::Size<gpui::Pixels>) -> Self {
        Self::new(f32::from(s.width), f32::from(s.height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub(crate) const fn new(origin: Point, size: Size) -> Self {
        Self {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        }
    }

    /// The overlap of both, `None` when they do not overlap.
    pub(crate) fn intersection(&self, other: &Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.width).min(other.x + other.width);
        let y1 = (self.y + self.height).min(other.y + other.height);
        (x1 > x0 && y1 > y0).then_some(Rect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }

    /// The smallest rectangle that holds both.
    pub(crate) fn union(&self, other: &Rect) -> Rect {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.width).max(other.x + other.width);
        let y1 = (self.y + self.height).max(other.y + other.height);
        Rect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersection_and_union() {
        let a = Rect::new(Point::new(0.0, 0.0), Size::new(10.0, 10.0));
        let b = Rect::new(Point::new(5.0, 5.0), Size::new(10.0, 10.0));
        assert_eq!(
            a.intersection(&b),
            Some(Rect::new(Point::new(5.0, 5.0), Size::new(5.0, 5.0)))
        );
        assert_eq!(a.union(&b), Rect::new(Point::ORIGIN, Size::new(15.0, 15.0)));
        let far = Rect::new(Point::new(20.0, 0.0), Size::new(1.0, 1.0));
        assert_eq!(a.intersection(&far), None);
        // Touching edges do not overlap.
        let edge = Rect::new(Point::new(10.0, 0.0), Size::new(1.0, 1.0));
        assert_eq!(a.intersection(&edge), None);
    }
}
