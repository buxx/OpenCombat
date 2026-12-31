use std::error::Error;

use glam::Vec2;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use oc_root::geo::WorldVec2;
use oc_utils::d2::bounding_box;
use oc_utils::polygon::Polygon;

/// Transparent image of a polygon bounding box, filled with the pixels inside the polygon of
/// images placed in the world (see [`PolygonCanvas::paint`]). Permit to crop a polygon spanning
/// several map chunks without decoding them all at once.
pub struct PolygonCanvas {
    /// Position of the canvas, in world pixels
    origin: (u32, u32),
    image: RgbaImage,
    points: Vec<WorldVec2>,
}

impl PolygonCanvas {
    /// Canvas of the polygon bounding box, clamped to the world size (in pixels)
    pub fn new(points: &[WorldVec2], world: (u32, u32)) -> Result<Self, Box<dyn Error>> {
        let (min, max) = bounding_box(points.iter().map(|p| Vec2::from(*p)));

        let x0 = min.x.floor().max(0.0) as u32;
        let y0 = min.y.floor().max(0.0) as u32;
        let x1 = (max.x.ceil().max(0.0) as u32).min(world.0);
        let y1 = (max.y.ceil().max(0.0) as u32).min(world.1);

        if x0 >= x1 || y0 >= y1 {
            return Err("polygon lies outside the image".into());
        }

        Ok(Self {
            origin: (x0, y0),
            image: RgbaImage::from_pixel(x1 - x0, y1 - y0, Rgba([0, 0, 0, 0])),
            points: points.to_vec(),
        })
    }

    /// Intersection, in world pixels, of the canvas with a rectangle
    fn intersection(&self, origin: (u32, u32), size: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        let x0 = self.origin.0.max(origin.0);
        let y0 = self.origin.1.max(origin.1);
        let x1 = (self.origin.0 + self.image.width()).min(origin.0 + size.0);
        let y1 = (self.origin.1 + self.image.height()).min(origin.1 + size.1);
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    /// True if an image placed at `origin` (world pixels) of `size` covers part of the canvas
    pub fn intersects(&self, origin: (u32, u32), size: (u32, u32)) -> bool {
        self.intersection(origin, size).is_some()
    }

    /// Copy the pixels inside the polygon of `image`, placed at `origin` (world pixels)
    pub fn paint(&mut self, image: &DynamicImage, origin: (u32, u32)) {
        let Some((x0, y0, x1, y1)) = self.intersection(origin, image.dimensions()) else {
            return;
        };

        for y in y0..y1 {
            for x in x0..x1 {
                if Polygon::contains(
                    self.points.as_slice(),
                    WorldVec2::new(x as f32 + 0.5, y as f32 + 0.5),
                ) {
                    let pixel = image.get_pixel(x - origin.0, y - origin.1);
                    self.image
                        .put_pixel(x - self.origin.0, y - self.origin.1, pixel);
                }
            }
        }
    }

    pub fn into_image(self) -> RgbaImage {
        self.image
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32, value: u8) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            width,
            height,
            Rgba([value, value, value, 255]),
        ))
    }

    #[test]
    fn test_paint_polygon_spanning_two_images() {
        // Given: a 4x2 rectangle over two side by side 3x3 images
        let points = vec![
            WorldVec2::new(1., 0.),
            WorldVec2::new(5., 0.),
            WorldVec2::new(5., 2.),
            WorldVec2::new(1., 2.),
        ];
        let mut canvas = PolygonCanvas::new(&points, (6, 3)).unwrap();

        // When
        assert!(canvas.intersects((0, 0), (3, 3)));
        canvas.paint(&image(3, 3, 10), (0, 0));
        canvas.paint(&image(3, 3, 20), (3, 0));
        let canvas = canvas.into_image();

        // Then
        assert_eq!(canvas.dimensions(), (4, 2));
        let row: Vec<u8> = (0..4).map(|x| canvas.get_pixel(x, 1).0[0]).collect();
        assert_eq!(row, vec![10, 10, 20, 20]);
    }

    #[test]
    fn test_outside_polygon_is_transparent() {
        // Given: a triangle
        let points = vec![
            WorldVec2::new(0., 0.),
            WorldVec2::new(4., 0.),
            WorldVec2::new(0., 4.),
        ];
        let mut canvas = PolygonCanvas::new(&points, (4, 4)).unwrap();

        // When
        canvas.paint(&image(4, 4, 10), (0, 0));
        let canvas = canvas.into_image();

        // Then
        assert_eq!(canvas.get_pixel(0, 0).0, [10, 10, 10, 255]);
        assert_eq!(canvas.get_pixel(3, 3).0, [0, 0, 0, 0]);
    }
}
