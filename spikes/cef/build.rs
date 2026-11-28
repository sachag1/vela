// Incorpore le manifeste Windows dans l'exécutable (compatibilité Windows 10+
// exigée par Chromium, netteté sur les écrans à mise à l'échelle).
fn main() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/vela-shell/vela.exe.manifest");
    let manifest = manifest.canonicalize().expect("manifeste introuvable");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display().to_string().trim_start_matches(r"\\?\")
    );
}
