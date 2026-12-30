fn main() {
    theme_covers();
    theme_presets();
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/spitefy.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/spitefy.ico")
        .set("ProductName", "spitefy")
        .set("FileDescription", "spitefy - Native Desktop Spotify Client")
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 Madhav Dwivedi (GPL-3.0-only)",
        )
        .set("OriginalFilename", "spitefy.exe")
        .set("InternalName", "spitefy");
    res.compile()
        .expect("failed to compile Windows icon/version resources");
}

fn theme_presets() {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("assets/themes/presets");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    let mut out = String::from("&[\n");
    for p in entries {
        println!("cargo:rerun-if-changed={}", p.display());
        let id = p.file_stem().unwrap().to_string_lossy();
        out += &format!(
            "    ({id:?}, include_str!({:?})),\n",
            p.display().to_string()
        );
    }
    out += "]\n";
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("theme_presets.rs"),
        out,
    )
    .unwrap();
}

fn theme_covers() {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("assets/themes/covers");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    let mut out = String::from("&[\n");
    for p in entries {
        println!("cargo:rerun-if-changed={}", p.display());
        let id = p.file_stem().unwrap().to_string_lossy();
        out += &format!(
            "    ({id:?}, include_bytes!({:?}).as_slice()),\n",
            p.display().to_string()
        );
    }
    out += "]\n";
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("theme_covers.rs"),
        out,
    )
    .unwrap();
}
