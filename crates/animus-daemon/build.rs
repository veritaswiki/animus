#![forbid(unsafe_code)]

use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

const SHARED_FILES: [&str; 4] = ["tokens.css", "favicon.svg", "theme.js", "genui-policy.js"];

fn content_type_for(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".ico") {
        "image/x-icon"
    } else if lower.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

fn collect_public_files(
    base: &Path,
    dir: &Path,
    out: &mut Vec<(String, String)>,
) -> Result<(), Box<dyn Error>> {
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir)? {
        entries.push(entry?.path());
    }
    entries.sort();

    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name == "_headers" {
            continue;
        }
        let ft = fs::symlink_metadata(&path)?.file_type();
        if ft.is_symlink() {
            return Err(format!(
                "symlink forbidden in embedded web assets: {}",
                path.display()
            )
            .into());
        }
        let rel = path.strip_prefix(base)?;
        let rel_posix = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if ft.is_dir() {
            println!("cargo:rerun-if-changed=../../web/app/public/{rel_posix}");
            collect_public_files(base, &path, out)?;
        } else if ft.is_file() {
            let route = format!("/{rel_posix}");
            let src_rel = format!("/../../web/app/public/{rel_posix}");
            println!("cargo:rerun-if-changed=../../web/app/public/{rel_posix}");
            out.push((route, src_rel));
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let public_dir = manifest_dir.join("../../web/app/public");
    let shared_dir = manifest_dir.join("../../web/shared");

    println!("cargo:rerun-if-changed=../../web/app/public");
    println!("cargo:rerun-if-changed=../../web/shared");

    let mut assets: Vec<(String, String)> = Vec::new();
    collect_public_files(&public_dir, &public_dir, &mut assets)?;

    for shared_file in SHARED_FILES {
        let full = shared_dir.join(shared_file);
        let ft = fs::symlink_metadata(&full)?.file_type();
        if ft.is_symlink() || !ft.is_file() {
            return Err(format!("invalid or missing shared web asset: {}", full.display()).into());
        }
        println!("cargo:rerun-if-changed=../../web/shared/{shared_file}");
        let route = format!("/{shared_file}");
        let src_rel = format!("/../../web/shared/{shared_file}");
        if !assets.iter().any(|(r, _)| r == &route) {
            assets.push((route, src_rel));
        }
    }

    assets.sort_by(|a, b| a.0.cmp(&b.0));

    let mut generated =
        String::from("pub const EMBEDDED_WEB_ASSETS: &[(&str, &str, &[u8])] = &[\n");
    for (route, src_rel) in &assets {
        let mime = content_type_for(route);
        generated.push_str(&format!(
            "    ({route:?}, {mime:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {src_rel:?}))),\n"
        ));
    }
    generated.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(out_dir.join("web_app_assets.rs"), generated)?;
    Ok(())
}
