//! Windows Explorer reads resources from the executable. Build the icon in
//! OUT_DIR so the source of truth stays in Rust on every platform.
#![forbid(unsafe_code)]

#[cfg(all(windows, feature = "desktop"))]
#[path = "src/brand.rs"]
mod brand;

fn main() {
    println!("cargo:rerun-if-changed=src/brand.rs");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    #[cfg(all(windows, feature = "desktop"))]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        windows_icon().expect("create Windows application resources");
    }
}

#[cfg(all(windows, feature = "desktop"))]
fn windows_icon() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, fs, path::PathBuf};

    // ICO supports PNG frames. The size byte 0 denotes 256 logical pixels.
    const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
    let mut header = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut payload = Vec::new();
    let directory = 6 + 16 * SIZES.len();
    for size in SIZES {
        let start = payload.len();
        let mut encoder = png::Encoder::new(&mut payload, size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut frame = encoder.write_header()?;
        frame.write_image_data(&brand::rgba(size as usize))?;
        frame.finish()?;
        header.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        header.extend(((payload.len() - start) as u32).to_le_bytes());
        header.extend(((directory + start) as u32).to_le_bytes());
    }
    header.extend(payload);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("sonde.ico");
    fs::write(&out, header)?;
    winresource::WindowsResource::new()
        .set("ProductName", "Sonde")
        .set("FileDescription", "Sonde Audio Analyzer")
        .set("OriginalFilename", "sonde.exe")
        .set("InternalName", "sonde")
        .set_icon(&out.to_string_lossy())
        .compile_for("sonde")?;
    Ok(())
}
