//! The Vic application icon, embedded from the repository artwork.

use std::io::Cursor;

use egui::IconData;

const ICON_PNG: &[u8] = include_bytes!("../icon.png");

pub fn app_icon() -> IconData {
    decode_png(ICON_PNG).expect("embedded Vic icon must be a valid PNG")
}

fn decode_png(bytes: &[u8]) -> Result<IconData, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("无法读取图标：{error}"))?;

    let buffer_size = reader
        .output_buffer_size()
        .ok_or_else(|| "图标尺寸过大".to_owned())?;
    let mut buffer = vec![0u8; buffer_size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("无法解码图标：{error}"))?;

    let width = info.width;
    let height = info.height;
    let pixel_count = (width * height) as usize;
    let source_len = pixel_count * info.color_type.samples();
    if buffer.len() < source_len {
        return Err("图标像素数据不完整".to_owned());
    }

    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer[..source_len].to_vec(),
        png::ColorType::Rgb => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for pixel in buffer[..source_len].chunks_exact(3) {
                rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
            rgba
        }
        png::ColorType::Grayscale => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for value in &buffer[..source_len] {
                rgba.extend_from_slice(&[*value, *value, *value, 255]);
            }
            rgba
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(pixel_count * 4);
            for pixel in buffer[..source_len].chunks_exact(2) {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
            rgba
        }
        png::ColorType::Indexed => {
            return Err("图标调色板未能展开".to_owned());
        }
    };

    Ok(IconData {
        rgba,
        width,
        height,
    })
}
