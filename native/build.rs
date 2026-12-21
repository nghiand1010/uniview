fn main() {
    // Media Foundation (the GPU encoder) is loaded only when it is first used: without it the program would not
    // start at all on editions of Windows that lack it. codec_win::available() checks for it before that.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:mfplat.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
