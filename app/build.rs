// Incorpore dans l'exécutable le manifeste Windows (compatibilité Windows 10+,
// netteté sur les écrans à mise à l'échelle) et l'icône.
fn main() {
    println!("cargo:rerun-if-changed=vela.rc");
    println!("cargo:rerun-if-changed=assets/vela.ico");
    let version = |part: &str| std::env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap_or_else(|_| "0".into());
    let macros = [
        format!("VER_MAJOR={}", version("MAJOR")),
        format!("VER_MINOR={}", version("MINOR")),
        format!("VER_PATCH={}", version("PATCH")),
        format!("VER_TEXT=\"{}\"", env!("CARGO_PKG_VERSION")),
    ];
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    embed_resource::compile("vela.rc", &macros)
        .manifest_optional()
        .expect("icône");

    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/vela-shell/vela.exe.manifest");
    let manifest = manifest.canonicalize().expect("manifeste introuvable");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display().to_string().trim_start_matches(r"\\?\")
    );
}
