use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
enum IconStyle {
    AppMain,
    TraySynced,
    TraySyncing,
    TrayWarn,
    TrayPaused,
    OdstubFile,
}

#[derive(Clone, Copy)]
struct Rgba {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=vendor/yy-thunks");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icons_dir = manifest_dir.join("assets").join("icons");
    fs::create_dir_all(&icons_dir).expect("create icons dir");

    generate_all_icons(&icons_dir);

    let rc_path = manifest_dir.join("assets").join("app.rc");
    embed_resource::compile(&rc_path, embed_resource::NONE);

    configure_win_compat(&manifest_dir);
}

fn generate_all_icons(icons_dir: &Path) {
    let specs = [
        ("app_main.ico", IconStyle::AppMain),
        ("tray_synced.ico", IconStyle::TraySynced),
        ("tray_syncing.ico", IconStyle::TraySyncing),
        ("tray_warn.ico", IconStyle::TrayWarn),
        ("tray_paused.ico", IconStyle::TrayPaused),
        ("odstub_file.ico", IconStyle::OdstubFile),
    ];

    for (name, style) in specs {
        let path = icons_dir.join(name);
        let bytes = build_ico_bytes(style);
        fs::write(&path, bytes).expect("write ico file");
    }
}

fn build_ico_bytes(style: IconStyle) -> Vec<u8> {
    let img16 = render_icon_dib(16, style);
    let img32 = render_icon_dib(32, style);
    let images = [(16u8, img16), (32u8, img32)];

    let mut out = Vec::new();
    // ICONDIR header: reserved=0, type=1 (ICO), count=2
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());

    let mut offset = 6u32 + (images.len() as u32) * 16u32;

    for (size, data) in &images {
        out.push(*size);
        out.push(*size);
        out.push(0); // color count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bit count
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }

    for (_, data) in images {
        out.extend_from_slice(&data);
    }

    out
}

fn render_icon_dib(size: usize, style: IconStyle) -> Vec<u8> {
    let mut dib = Vec::new();
    let mask_stride = ((size + 31) / 32) * 4;
    let xor_size = size * size * 4;
    let and_size = mask_stride * size;

    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(size as i32).to_le_bytes());
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&((xor_size + and_size) as u32).to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0i32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());

    let mut pixels = vec![Rgba { r: 0, g: 0, b: 0, a: 0 }; size * size];

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / (size as f32);
            let ny = (y as f32 + 0.5) / (size as f32);
            pixels[y * size + x] = sample_pixel(nx, ny, style);
        }
    }

    // Bottom-up BGRA rows
    for y in (0..size).rev() {
        for x in 0..size {
            let p = pixels[y * size + x];
            dib.push(p.b);
            dib.push(p.g);
            dib.push(p.r);
            dib.push(p.a);
        }
    }

    // Bottom-up 1-bpp AND mask
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_stride];
        for x in 0..size {
            if pixels[y * size + x].a < 128 {
                row[x / 8] |= 1 << (7 - (x % 8));
            }
        }
        dib.extend_from_slice(&row);
    }

    dib
}

fn sample_pixel(x: f32, y: f32, style: IconStyle) -> Rgba {
    let transparent = Rgba { r: 0, g: 0, b: 0, a: 0 };

    if matches!(style, IconStyle::OdstubFile) {
        return sample_stub_icon(x, y);
    }

    let cloud_main = match style {
        IconStyle::TrayPaused => Rgba { r: 128, g: 138, b: 148, a: 255 },
        IconStyle::TrayWarn => Rgba { r: 30, g: 120, b: 214, a: 255 },
        _ => Rgba { r: 0, g: 120, b: 212, a: 255 },
    };

    let cloud_dark = match style {
        IconStyle::TrayPaused => Rgba { r: 95, g: 105, b: 115, a: 255 },
        _ => Rgba { r: 15, g: 82, b: 168, a: 255 },
    };

    let badge = sample_badge(x, y, style);
    if badge.a > 0 {
        return badge;
    }

    if in_cloud_front(x, y) {
        return cloud_main;
    }

    if in_cloud_back(x, y) {
        return cloud_dark;
    }

    transparent
}

fn in_cloud_front(x: f32, y: f32) -> bool {
    let c1 = dist_sq(x, y, 0.34, 0.56) <= 0.21 * 0.21;
    let c2 = dist_sq(x, y, 0.58, 0.50) <= 0.23 * 0.23;
    let c3 = dist_sq(x, y, 0.76, 0.60) <= 0.16 * 0.16;
    let base = x >= 0.28 && x <= 0.78 && y >= 0.54 && y <= 0.77;
    c1 || c2 || c3 || base
}

fn in_cloud_back(x: f32, y: f32) -> bool {
    let c1 = dist_sq(x, y, 0.42, 0.41) <= 0.22 * 0.22;
    let c2 = dist_sq(x, y, 0.68, 0.45) <= 0.19 * 0.19;
    let c3 = dist_sq(x, y, 0.24, 0.52) <= 0.17 * 0.17;
    c1 || c2 || c3
}

fn sample_badge(x: f32, y: f32, style: IconStyle) -> Rgba {
    let transparent = Rgba { r: 0, g: 0, b: 0, a: 0 };

    if matches!(style, IconStyle::AppMain) {
        return transparent;
    }

    let cx = 0.75;
    let cy = 0.76;
    let d2 = dist_sq(x, y, cx, cy);

    if d2 > 0.21 * 0.21 {
        return transparent;
    }

    if d2 > 0.17 * 0.17 {
        return Rgba { r: 255, g: 255, b: 255, a: 255 };
    }

    let white = Rgba { r: 255, g: 255, b: 255, a: 255 };

    match style {
        IconStyle::TraySynced => {
            let check1 = (x - 0.69).abs() < 0.05 && (y - (x + 0.08)).abs() < 0.035;
            let check2 = x >= 0.71 && x <= 0.85 && (y - (1.50 - x)).abs() < 0.035;
            if check1 || check2 {
                return white;
            }
            Rgba { r: 16, g: 137, b: 62, a: 255 }
        }
        IconStyle::TraySyncing => {
            let ring = d2 > 0.07 * 0.07 && d2 < 0.12 * 0.12;
            if ring && (x - cx).abs() > 0.025 {
                return white;
            }
            Rgba { r: 0, g: 153, b: 188, a: 255 }
        }
        IconStyle::TrayWarn => {
            let bar = (x - cx).abs() < 0.032 && y >= 0.66 && y <= 0.77;
            let dot = dist_sq(x, y, cx, 0.83) <= 0.032 * 0.032;
            if bar || dot {
                return Rgba { r: 40, g: 30, b: 0, a: 255 };
            }
            Rgba { r: 255, g: 185, b: 0, a: 255 }
        }
        IconStyle::TrayPaused => {
            let bar1 = (x - 0.70).abs() < 0.026 && (y - cy).abs() < 0.08;
            let bar2 = (x - 0.80).abs() < 0.026 && (y - cy).abs() < 0.08;
            if bar1 || bar2 {
                return white;
            }
            Rgba { r: 100, g: 100, b: 100, a: 255 }
        }
        _ => transparent,
    }
}

fn sample_stub_icon(x: f32, y: f32) -> Rgba {
    let transparent = Rgba { r: 0, g: 0, b: 0, a: 0 };
    let in_page = x >= 0.16 && x <= 0.84 && y >= 0.08 && y <= 0.92;

    if !in_page {
        return transparent;
    }

    let fold = x > 0.64 && y < 0.28 && (x - 0.64) > (y - 0.08);
    if fold {
        return transparent;
    }

    let border = x < 0.21 || x > 0.79 || y < 0.13 || y > 0.87;
    if border {
        return Rgba { r: 70, g: 120, b: 180, a: 255 };
    }

    let cx = (x - 0.10) * 1.15;
    let cy = (y - 0.06) * 1.15;
    if in_cloud_front(cx, cy) {
        return Rgba { r: 0, g: 120, b: 212, a: 255 };
    }

    Rgba { r: 245, g: 250, b: 255, a: 255 }
}

fn dist_sq(x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x1 - x2;
    let dy = y1 - y2;
    dx * dx + dy * dy
}

fn configure_win_compat(manifest_dir: &Path) {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let (arch_dir, subsystem) = match arch.as_str() {
        "x86_64" => ("x64", "/SUBSYSTEM:WINDOWS,5.02"),
        "x86" => ("x86", "/SUBSYSTEM:WINDOWS,5.01"),
        _ => return,
    };

    let vendor_root = manifest_dir.join("vendor").join("yy-thunks");
    let obj_path = find_thunk_obj(&vendor_root, arch_dir);

    if let Some(obj) = obj_path {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    } else {
        panic!(
            "YY_Thunks_for_WinXP.obj not found for {} under {}",
            arch_dir,
            vendor_root.display()
        );
    }

    println!("cargo:rustc-link-arg-bins={}", subsystem);
    println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");

    let libs = [
        "kernel32",
        "ntdll",
        "advapi32",
        "user32",
        "gdi32",
        "shell32",
        "comctl32",
        "ole32",
        "ws2_32",
        "crypt32",
        "oldnames",
    ];

    for lib in libs {
        println!("cargo:rustc-link-lib={}", lib);
    }
}

fn find_thunk_obj(dir: &Path, arch_dir: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_thunk_obj(&path, arch_dir) {
                return Some(found);
            }
            continue;
        }

        let name = path.file_name()?.to_string_lossy();
        let parent = path.parent()?.file_name()?.to_string_lossy();

        if name.eq_ignore_ascii_case("YY_Thunks_for_WinXP.obj")
            && parent.eq_ignore_ascii_case(arch_dir)
        {
            return Some(path);
        }
    }

    None
}
