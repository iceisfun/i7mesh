use egui::Context;
use image::{ImageFormat, RgbaImage};
use mesh_control::{ControlError, ScreenshotDto, ScreenshotParams};
use mesh_ui::widgets;
use serde_json::Value;
use std::io::Cursor;

/// Crops and encodes a picture of the whole window as asked.
pub(crate) fn deliver(ctx: &Context, full: RgbaImage, p: &ScreenshotParams) -> Result<Value, ControlError> {
    let internal = |e: &dyn std::fmt::Display| ControlError::new("internal", e.to_string());
    let mut img = full;
    if let Some(id) = &p.widget {
        let w = widgets::all(ctx).into_iter().find(|w| w.id == *id);
        let r = w.ok_or_else(|| ControlError::new("not_found", format!("there is no widget '{id}' on screen")))?.rect;
        let k = ctx.pixels_per_point();
        let clip = |v: f32, max: u32| (v * k).round().clamp(0.0, max as f32) as u32;
        let (x0, y0) = (clip(r.x, img.width()), clip(r.y, img.height()));
        let (x1, y1) = (clip(r.x + r.width, img.width()), clip(r.y + r.height, img.height()));
        if x1 <= x0 || y1 <= y0 {
            return Err(ControlError::new("not_visible", format!("'{id}' has no visible area")));
        }
        img = image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image();
    }
    let (width, height) = img.dimensions();
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).map_err(|e| internal(&e))?;
    let dto = match &p.path {
        Some(path) => {
            std::fs::write(path, &png).map_err(|e| ControlError::new("io", format!("{path}: {e}")))?;
            ScreenshotDto { width, height, png: None, path: Some(path.clone()) }
        }
        None => ScreenshotDto::encode(width, height, &png),
    };
    serde_json::to_value(dto).map_err(|e| internal(&e))
}
