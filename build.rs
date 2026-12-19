use std::fs;

fn main() {
    const CSS_PATH: &str = "src/templates/style.css";
    const CSS_INPUTS: [&str; 3] = [CSS_PATH, "src/html.rs", "Cargo.lock"];
    println!("cargo:rerun-if-changed={CSS_PATH}");
    println!("cargo:rerun-if-changed=src/html.rs");
    println!("cargo:rerun-if-changed=Cargo.lock");

    let version = CSS_INPUTS
        .iter()
        .flat_map(|path| fs::read(path).expect("CSS input should exist before building Cheep"))
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    println!("cargo:rustc-env=CHEEP_CSS_VERSION={:016x}", version);

    for (name, path) in [
        ("HTMX", "static/htmx.min.js"),
        ("SSE", "static/sse.js"),
        ("COMPOSER", "src/templates/composer.js"),
        ("SHELL", "src/templates/shell-events.js"),
        ("REACTION", "src/templates/reaction-picker.js"),
    ] {
        println!("cargo:rerun-if-changed={path}");
        let version = fs::read(path)
            .expect("JavaScript asset should exist")
            .iter()
            .fold(0xcbf29ce484222325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
            });
        println!("cargo:rustc-env=CHEEP_{name}_VERSION={version:016x}");
    }
}
