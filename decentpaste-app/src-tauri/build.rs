fn main() {
    // Android 15+ devices may use 16 KB memory pages; native libraries must be
    // aligned to 16 KB or the system shows a compatibility warning (and future
    // releases refuse to load them). NDK r27 still defaults to 4 KB.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        println!("cargo:rustc-link-arg=-Wl,-z,common-page-size=16384");
    }
    tauri_build::build()
}
