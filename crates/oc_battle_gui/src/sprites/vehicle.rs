use std::path::Path;

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use oc_root::files::AssetDir;

pub const VEHICLES_PNG: &str = "vehicles.png";
pub const MUZZLE_FLASH_VEHICLE_PNG: &str = "muzzle_flash_vehicle.png";
/// Color of the `vehicles.png` turret pixel marking the barrel end (where the muzzle flash
/// starts). This pixel is made transparent before using the image.
pub const MUZZLE_MARKER: [u8; 4] = [255, 0, 255, 255];
const COLUMNS: u32 = 4;
const CHASSIS_COLUMN: u32 = 0;
const CHASSIS_SHADOW_COLUMN: u32 = 1;
const TURRET_COLUMN: u32 = 2;
const TURRET_SHADOW_COLUMN: u32 = 3;

#[derive(Debug, Resource)]
pub struct VehicleSprites {
    image: Handle<Image>,
    layout: Handle<TextureAtlasLayout>,
    muzzles: Vec<Option<Vec2>>,
    muzzle_flash: Handle<Image>,
}

impl VehicleSprites {
    pub fn init(
        sprites: &AssetDir,
        image: &Path,
        rows: u32,
        assets: &AssetServer,
        images: &mut Assets<Image>,
        atlas_layouts: &mut Assets<TextureAtlasLayout>,
    ) -> anyhow::Result<Self> {
        let mut rgba = image::open(image)?.into_rgba8();
        let (width, height) = rgba.dimensions();
        let frame_size = width / COLUMNS;
        anyhow::ensure!(
            frame_size > 0,
            "{} too small ({width}px wide, {COLUMNS} columns expected)",
            image.display()
        );
        let rows = rows.max(1);
        let muzzles = (0..rows)
            .map(|row| take_muzzle(&mut rgba, frame_size, row))
            .collect();

        // Must rebuild the image without the pink pixel
        let image = Image::new(
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba.into_raw(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );

        Ok(Self {
            image: images.add(image),
            layout: atlas_layouts.add(TextureAtlasLayout::from_grid(
                UVec2::splat(frame_size),
                COLUMNS,
                rows,
                None,
                None,
            )),
            muzzles,
            muzzle_flash: assets.load(sprites.join(MUZZLE_FLASH_VEHICLE_PNG)),
        })
    }

    pub fn chassis(&self, row: u8) -> Sprite {
        self.sprite(row, CHASSIS_COLUMN)
    }

    pub fn turret(&self, row: u8) -> Sprite {
        self.sprite(row, TURRET_COLUMN)
    }

    pub fn chassis_shadow(&self, row: u8) -> Sprite {
        self.sprite(row, CHASSIS_SHADOW_COLUMN)
    }

    pub fn turret_shadow(&self, row: u8) -> Sprite {
        self.sprite(row, TURRET_SHADOW_COLUMN)
    }

    /// Muzzle flash position (bottom center of the flash) relative to the turret sprite center
    pub fn muzzle(&self, row: u8) -> Option<Vec2> {
        self.muzzles.get(row as usize).copied().flatten()
    }

    pub fn muzzle_flash(&self) -> Sprite {
        Sprite::from_image(self.muzzle_flash.clone())
    }

    fn sprite(&self, row: u8, column: u32) -> Sprite {
        Sprite::from_atlas_image(
            self.image.clone(),
            TextureAtlas {
                layout: self.layout.clone(),
                index: (row as u32 * COLUMNS + column) as usize,
            },
        )
    }
}

/// Find the muzzle marker pixel in the turret frame of `row`, erase it (transparent) and return
/// its position relative to the frame center (bevy axes: y up), at the bottom center of the pixel.
fn take_muzzle(rgba: &mut image::RgbaImage, frame_size: u32, row: u32) -> Option<Vec2> {
    let (x0, y0) = (TURRET_COLUMN * frame_size, row * frame_size);
    if y0 + frame_size > rgba.height() {
        return None;
    }

    for y in 0..frame_size {
        for x in 0..frame_size {
            let pixel = rgba.get_pixel_mut(x0 + x, y0 + y);
            if pixel.0 == MUZZLE_MARKER {
                pixel.0 = [0, 0, 0, 0];
                let half = frame_size as f32 / 2.;
                return Some(Vec2::new(x as f32 + 0.5 - half, half - (y as f32 + 1.)));
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_take_muzzle() {
        // 2 rows of 4px frames
        let mut rgba = image::RgbaImage::new(4 * COLUMNS, 8);
        rgba.put_pixel(TURRET_COLUMN * 4 + 1, 4, image::Rgba(MUZZLE_MARKER));

        assert_eq!(take_muzzle(&mut rgba, 4, 0), None);
        assert_eq!(take_muzzle(&mut rgba, 4, 1), Some(Vec2::new(-0.5, 1.)));
        // Marker is erased
        assert_eq!(rgba.get_pixel(TURRET_COLUMN * 4 + 1, 4).0, [0, 0, 0, 0]);
        assert_eq!(take_muzzle(&mut rgba, 4, 1), None);
        // Out of image row
        assert_eq!(take_muzzle(&mut rgba, 4, 2), None);
    }
}
