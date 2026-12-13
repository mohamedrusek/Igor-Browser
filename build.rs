// Dokleja ikonę i manifest do .exe.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-env-changed=IGOR_BUILD");
    println!("cargo:rerun-if-env-changed=IGOR_UPDATE_REPO");
    let out = std::env::var("OUT_DIR").unwrap() + "/res.o";
    let ok = std::process::Command::new("x86_64-w64-mingw32-windres")
        .args(["-I", "assets", "assets/app.rc", "-O", "coff", "-o", &out])
        .status()
        .expect("brak windres (pakiet mingw-w64)")
        .success();
    assert!(ok, "windres się nie udał");
    println!("cargo:rustc-link-arg-bins={out}");
}
