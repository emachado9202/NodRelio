//! Window and tray artwork use the same source as the packaged native icons.
use eframe::{egui::IconData, icon_data::from_png_bytes};

pub fn window() -> IconData {
    from_png_bytes(include_bytes!("../assets/icon-256.png")).expect("Invalid window icon")
}

pub fn tray() -> Vec<u8> {
    from_png_bytes(include_bytes!("../assets/icon-32.png"))
        .expect("Invalid tray icon")
        .rgba
}

#[test]
fn embedded_icons_have_alpha_and_correct_dimensions() {
    let icon = window();
    assert_eq!((icon.width, icon.height), (256, 256));
    for (pixels, size) in [(icon.rgba, 256), (tray(), 32)] {
        assert_eq!(pixels.len(), size * size * 4);
        assert_eq!(pixels[3], 0);
        assert_eq!(pixels[(size * size / 2 + size / 2) * 4 + 3], 255);
        assert!(pixels.as_chunks::<4>().0.contains(&[255; 4]));
    }
}
