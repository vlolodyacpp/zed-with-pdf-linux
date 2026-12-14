use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Page {
    pub fn middle(self) -> f32 {
        self.top + self.height / 2.
    }
}

#[derive(Default)]
pub struct DocumentLayout {
    pub pages: Vec<Page>,
    pub width: f32,
}

impl DocumentLayout {
    pub fn new(sizes: Vec<(f32, f32)>) -> Self {
        let mut top = 0.;
        let mut width = 0_f32;
        let pages = sizes
            .into_iter()
            .map(|(w, h)| {
                let page = Page {
                    top,
                    width: w,
                    height: h,
                };
                width = width.max(w);
                top += h + 12.;
                page
            })
            .collect();
        Self { pages, width }
    }

    pub fn page_at(&self, y: f32) -> usize {
        self.pages
            .partition_point(|page| page.top + page.height + 6. < y)
            .min(self.pages.len().saturating_sub(1))
    }

    pub fn visible(&self, y: f32, height: f32) -> Range<usize> {
        let start = self
            .pages
            .partition_point(|page| page.top + page.height < y);
        let end = self.pages.partition_point(|page| page.top <= y + height);
        start..end
    }
}

// The scrollbars use distances from the top left. Keep the reading position
// in document coordinates so changing the scale preserves the viewport center.
#[derive(Default, Clone, Copy)]
pub struct Axis {
    pub scale: f32,
    pub extent: f32,
    pub padding: f32,
    pub viewport: f32,
}

impl Axis {
    pub fn new(length: f32, first: f32, last: f32, viewport: f32, scale: f32) -> Self {
        let margin = |edge: f32| ((viewport - edge * scale) / 2.).max(10.);
        let padding = margin(first);
        let extent = (padding + length * scale + margin(last) - viewport).max(0.);
        Self {
            scale,
            extent,
            padding,
            viewport,
        }
    }

    pub fn center(self, offset: f32) -> f32 {
        (self.viewport / 2. - offset - self.padding) / self.scale
    }

    pub fn offset(self, center: f32) -> f32 {
        (self.viewport / 2. - center * self.scale - self.padding).clamp(-self.extent, 0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_the_reading_position() {
        for center in [306., 430.] {
            let before = Axis::new(612., 612., 612., 480., 2.);
            let after = Axis::new(612., 612., 612., 480., 3.);
            let old = before.center(before.offset(center));
            assert_eq!(after.center(after.offset(old)), center);
        }
        let fit = Axis::new(612., 612., 612., 900., 1.);
        assert_eq!(fit.extent, 0.);
        assert_eq!(fit.center(0.), 306.);
    }

    #[test]
    fn first_and_last_page_are_centered_when_zoomed_out() {
        let axis = Axis::new(1412., 800., 600., 1000., 0.5);
        assert_eq!(axis.center(0.), 400.);
        assert_eq!(axis.center(-axis.extent), 1112.);
        assert_eq!(axis.offset(-500.), 0.);
        assert_eq!(axis.offset(5000.), -axis.extent);
        let single = Axis::new(800., 800., 800., 1000., 0.5);
        assert_eq!(single.extent, 0.);
        assert_eq!(single.center(0.), 400.);
    }

    #[test]
    fn scrolling_across_pages_works_at_fit_and_after_zoom() {
        let layout = DocumentLayout::new(vec![(600., 800.), (800., 600.), (600., 800.)]);
        let fit = Axis::new(2224., 800., 800., 820., 1.);
        assert_eq!(layout.page_at(fit.center(0.)), 0);
        assert_eq!(layout.visible(410., 820.), 0..2);
        assert_eq!(layout.page_at(fit.center(-fit.extent)), 2);
        let zoom = Axis::new(2224., 800., 800., 820., 2.);
        let center = fit.center(-720.);
        assert_eq!(zoom.center(zoom.offset(center)), center);
        assert_eq!(layout.page_at(center), 1);
    }
}
