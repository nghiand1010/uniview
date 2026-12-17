// Capture the primary screen to a PNG file: cargo run --example shot -- out.png
fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "shot.png".into());
    let m = xcap::Monitor::all().unwrap().into_iter().find(|m| m.is_primary().unwrap_or(false)).unwrap();
    m.capture_image().unwrap().save(&out).unwrap();
    println!("saved {out}");
}
