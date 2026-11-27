use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 1e-6 {
        ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (ax + t * vx);
    let dy = py - (ay + t * vy);
    (dx * dx + dy * dy).sqrt()
}

fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let out = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

fn render_void_icon_rgba(sz: u32) -> Vec<u8> {
    let mut out = vec![0u8; (sz * sz * 4) as usize];
    let inv = 1.0 / (sz as f32);
    let aa = (2.2 / sz as f32).max(0.006);

    for y in 0..sz {
        for x in 0..sz {
            let nx = ((x as f32 + 0.5) * inv) * 2.0 - 1.0;
            let ny = ((y as f32 + 0.5) * inv) * 2.0 - 1.0;

            let d_box = sd_rounded_box(nx, ny, 0.90, 0.90, 0.40);
            let box_cov = ((aa - d_box) / (2.0 * aa)).clamp(0.0, 1.0);
            if box_cov <= 0.001 {
                continue;
            }

            // Luxury obsidian squircle background with subtle center pearl mist
            let rad = (nx * nx + (ny + 0.12) * (ny + 0.12)).sqrt();
            let glow = (1.0 - (rad / 1.05).clamp(0.0, 1.0)).powi(2);
            let mut r = 9.0 + glow * 26.0;
            let mut g = 9.0 + glow * 26.0;
            let mut b = 12.0 + glow * 32.0;

            // Subtle crisp 1px glass inner border
            let border_band = (1.0 - ((d_box + 0.045).abs() / (aa * 1.45)).clamp(0.0, 1.0)) * 0.24;
            r += border_band * 220.0;
            g += border_band * 220.0;
            b += border_band * 235.0;

            // Geometric VOID "V" monogram (bold outer V + delicate inner acoustic slit)
            let d_left = dist_to_segment(nx, ny, -0.44, -0.42, 0.0, 0.46);
            let d_right = dist_to_segment(nx, ny, 0.44, -0.42, 0.0, 0.46);
            let d_v = d_left.min(d_right);
            let half_thick = 0.125;
            let v_cov = ((half_thick + aa - d_v) / (2.0 * aa)).clamp(0.0, 1.0);

            // Soft bloom halo behind the "V"
            let v_halo = (-((d_v - half_thick).max(0.0) * 5.2).powi(2)).exp() * 0.22;
            r += v_halo * 210.0;
            g += v_halo * 210.0;
            b += v_halo * 230.0;

            // Subtle inner architectural groove along top arms for Hi-Fi precision look
            let d_groove_l = dist_to_segment(nx, ny, -0.44, -0.42, -0.13, 0.20);
            let d_groove_r = dist_to_segment(nx, ny, 0.44, -0.42, 0.13, 0.20);
            let groove = ((0.022 + aa * 0.7 - d_groove_l.min(d_groove_r)) / (aa * 1.4))
                .clamp(0.0, 1.0)
                * 0.38;

            let v_lum = 248.0 * (1.0 - groove);
            r = r * (1.0 - v_cov) + v_lum * v_cov;
            g = g * (1.0 - v_cov) + v_lum * v_cov;
            b = b * (1.0 - v_cov) + (v_lum + 4.0).min(255.0) * v_cov;

            let idx = ((y * sz + x) * 4) as usize;
            out[idx] = r.clamp(0.0, 255.0).round() as u8;
            out[idx + 1] = g.clamp(0.0, 255.0).round() as u8;
            out[idx + 2] = b.clamp(0.0, 255.0).round() as u8;
            out[idx + 3] = (box_cov * 255.0).round() as u8;
        }
    }
    out
}

fn build_ico_bytes(sizes: &[u32]) -> Vec<u8> {
    let mut entries_data: Vec<Vec<u8>> = Vec::with_capacity(sizes.len());
    for &sz in sizes {
        let rgba = render_void_icon_rgba(sz);
        let mask_row_bytes = ((sz + 31) / 32) * 4;
        let xor_bytes = sz * sz * 4;
        let and_bytes = mask_row_bytes * sz;
        let mut dib = Vec::with_capacity((40 + xor_bytes + and_bytes) as usize);

        // BITMAPINFOHEADER (40 bytes)
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(sz as i32).to_le_bytes());
        dib.extend_from_slice(&((sz * 2) as i32).to_le_bytes()); // height * 2 (XOR + AND)
        dib.extend_from_slice(&1u16.to_le_bytes()); // planes
        dib.extend_from_slice(&32u16.to_le_bytes()); // bit count
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&xor_bytes.to_le_bytes());
        dib.extend_from_slice(&0i32.to_le_bytes());
        dib.extend_from_slice(&0i32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());

        // Bottom-up BGRA XOR bitmap
        for y in (0..sz).rev() {
            for x in 0..sz {
                let i = ((y * sz + x) * 4) as usize;
                dib.push(rgba[i + 2]); // B
                dib.push(rgba[i + 1]); // G
                dib.push(rgba[i]);     // R
                dib.push(rgba[i + 3]); // A
            }
        }

        // Bottom-up 1-bit AND mask
        for y in (0..sz).rev() {
            let mut row = vec![0u8; mask_row_bytes as usize];
            for x in 0..sz {
                let a = rgba[((y * sz + x) * 4 + 3) as usize];
                if a == 0 {
                    row[(x / 8) as usize] |= 0x80 >> (x % 8);
                }
            }
            dib.extend_from_slice(&row);
        }

        entries_data.push(dib);
    }

    let count = sizes.len() as u16;
    let mut ico = Vec::new();
    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes()); // type 1 = ICON
    ico.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6u32 + (sizes.len() as u32) * 16;
    for (idx, &sz) in sizes.iter().enumerate() {
        let data_len = entries_data[idx].len() as u32;
        ico.push(if sz >= 256 { 0 } else { sz as u8 });
        ico.push(if sz >= 256 { 0 } else { sz as u8 });
        ico.push(0); // palette colors
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // color planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        ico.extend_from_slice(&data_len.to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data_len;
    }

    for data in entries_data {
        ico.extend_from_slice(&data);
    }
    ico
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = out_dir.join("void_app.ico");
    let rc_path = out_dir.join("void_app.rc");
    let ico_bytes = build_ico_bytes(&[256, 64, 48, 32, 16]);
    if fs::write(&ico_path, &ico_bytes).is_err() {
        return;
    }

    // Also save a copy in assets/void.ico for shortcuts/packaging
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    let _ = fs::write(manifest_dir.join("assets").join("void.ico"), &ico_bytes);

    let escaped_ico = ico_path.to_string_lossy().replace('\\', "/");
    let rc_content = format!("1 ICON \"{escaped_ico}\"\n");
    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        let res_obj = out_dir.join("void_app_res.o");
        if let Ok(status) = Command::new("windres")
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&res_obj)
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bins={}", res_obj.display());
            }
        }
    } else if target_env == "msvc" {
        let res_lib = out_dir.join("void_app.res");
        if let Ok(status) = Command::new("rc.exe")
            .arg("/fo")
            .arg(&res_lib)
            .arg(&rc_path)
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bins={}", res_lib.display());
            }
        }
    }
}
