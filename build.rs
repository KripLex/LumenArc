type Color = [f64; 3];
fn mix(a: Color, b: Color, t: f64) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}
// Draw at the target resolution. The terminator, sun and north star
// are deliberately wider in the small Windows notification-area glyphs.
fn sample(x: f64, y: f64, size: u32) -> Option<[u8; 3]> {
    let r = x.hypot(y) / 0.965;
    if r > 1. {
        return None;
    }
    let small = size <= 24;
    let z = (1. - r * r).sqrt();
    let edge = (x - 1.22).hypot(y - 0.87) - 1.57;
    let sun = (x + 0.32).hypot(y + 0.23);
    let white = [255., 253., 227.];
    let day = mix(
        [255., 232., 112.],
        [250., 99., 26.],
        0.32 + 0.55 * y - 0.25 * x + 0.54 * (1. - z),
    );
    let night = mix(
        [66., 109., 247.],
        [19., 20., 88.],
        0.4 + 0.48 * y + 0.28 * x + 0.36 * (1. - z),
    );
    let mut c = if edge > 0. {
        mix(day, white, 0.65 * (-sun * sun * 7.).exp())
    } else {
        let sky = mix(night, [129., 112., 255.], 0.88 * (edge * 5.5).exp());
        mix(sky, [255., 153., 84.], 0.95 * (edge * 12.).exp())
    };
    c = mix(c, white, (-edge.abs() * 16.).exp());
    if edge.abs() < if small { 0.067 } else { 0.033 } || sun < if small { 0.249 } else { 0.223 } {
        c = white;
    }
    let star = |u: f64, v: f64, w: f64| {
        ((x - u).abs() / w).sqrt() + ((y - v).abs() / (1.27 * w)).sqrt() < 1.13
    };
    if star(0.43, 0.19, if small { 0.17 } else { 0.136 })
        || (!small && (star(0.13, 0.56, 0.053) || star(0.69, -0.16, 0.038)))
    {
        c = [238., 248., 255.];
    }
    c = mix(c, [210., 239., 255.], (r - 0.965) * 10.);
    Some(c.map(|v| v.round() as u8))
}

fn icon_frame(size: u32) -> Vec<u8> {
    let mut frame = Vec::new();
    let stride = size.div_ceil(32) * 4;
    for value in [40, size, 2 * size, 0x200001, 0, size * size * 4, 0, 0, 0, 0] {
        frame.extend(value.to_le_bytes());
    }
    let mut mask = vec![0u8; (stride * size) as usize];
    let coord = |v: u32| (v as f64 + 0.5) / (size as f64 * 2.) - 1.;
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            let mut n = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    if let Some(rgb) = sample(coord(4 * x + sx), -coord(4 * y + sy), size) {
                        for (i, c) in rgb.into_iter().enumerate() {
                            sum[i] += c as u32;
                        }
                        n += 1;
                    }
                }
            }
            if n == 0 {
                frame.extend([0; 4]);
                mask[(y * stride + x / 8) as usize] |= 0x80 >> (x % 8);
            } else {
                let [r, g, b] = sum.map(|c| (c / n) as u8);
                frame.extend([b, g, r, ((255 * n + 8) / 16) as u8]);
            }
        }
    }
    // The taskbar and tray request sizes up to 64 px at common Windows scales.
    // Keep those as DIB to avoid loading WindowsCodecs in the resident host.
    if size >= 96 {
        // Large ICO entries accept lossless PNG. Convert bottom-up BGRA to
        // top-down RGBA without resampling or changing any alpha values.
        let mut pixels = Vec::with_capacity((size * size * 4) as usize);
        for row in frame[40..].rchunks_exact(4 * size as usize) {
            for pixel in row.as_chunks::<4>().0 {
                pixels.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        let mut compressed = Vec::new();
        let mut encoder = png::Encoder::new(&mut compressed, size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        return compressed;
    }
    frame.extend(mask);
    frame
}

// Build the stand-alone adapters in a separate Cargo workspace. Keep the
// nested target outside the application's build lock and embed only the EXEs.
fn build_adapters(out: &std::path::Path) {
    let root = std::path::Path::new("src/peripherals/official");
    let target = out.join("adapter-build");
    let triple = std::env::var("TARGET").unwrap();
    let status = std::process::Command::new(std::env::var_os("CARGO").unwrap())
        .current_dir(root)
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .args([
            "build",
            "--release",
            "--locked",
            "--offline",
            "--target",
            &triple,
            "--target-dir",
        ])
        .arg(&target)
        .status()
        .expect("adapter build");
    assert!(status.success(), "official adapter compilation failed");
    for name in ["cherry-mx83.exe", "keychron-m6-1k.exe"] {
        std::fs::copy(
            target.join(&triple).join("release").join(name),
            out.join(name),
        )
        .unwrap();
    }
    println!("cargo:rerun-if-changed=src/peripherals/official");
}
fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    build_adapters(&out);
    let sizes = [16, 20, 24, 28, 32, 40, 48, 64, 96, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut frames = Vec::new();
    for n in sizes {
        let frame = icon_frame(n);
        if n == 256 {
            std::fs::write(out.join("LumenArc.png"), &frame).unwrap();
        }
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((frame.len() as u32).to_le_bytes());
        ico.extend(((6 + sizes.len() * 16 + frames.len()) as u32).to_le_bytes());
        frames.extend(frame);
    }
    ico.extend(frames);
    let file = out.join("LumenArc.ico");
    std::fs::write(&file, ico).unwrap();
    winresource::WindowsResource::new()
        .set_icon(file.to_str().unwrap())
        .set("ProductName", "晨昏线 · LumenArc")
        .set("InternalName", "LumenArc")
        .set("OriginalFilename", "LumenArc.exe")
        .set("FileDescription", "晨昏线 · LumenArc")
        .compile()
        .unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
