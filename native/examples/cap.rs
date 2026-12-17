// Screen capture diagnostics: cargo run --example cap
fn main() {
    let monitors = xcap::Monitor::all().expect("Monitor::all");
    for m in &monitors {
        println!("name={:?} primary={:?}", m.name(), m.is_primary());
        println!("  x={:?} y={:?} w={:?} h={:?} scale={:?}", m.x(), m.y(), m.width(), m.height(), m.scale_factor());
        let t = std::time::Instant::now();
        match m.capture_image() {
            Ok(img) => println!("  capture OK {}x{} in {:?}", img.width(), img.height(), t.elapsed()),
            Err(e) => println!("  capture ERR {e:?}"),
        }
    }
}
