// Capture a single window by exact title: cargo run --example winshot -- Uniview out.png
fn main() {
    let mut args = std::env::args().skip(1);
    let title = args.next().unwrap_or_else(|| "Uniview".into());
    let out = args.next().unwrap_or_else(|| "window.png".into());
    let w = xcap::Window::all()
        .unwrap()
        .into_iter()
        .find(|w| w.title().map(|t| t == title).unwrap_or(false) && !w.is_minimized().unwrap_or(true))
        .expect("window not found");
    w.capture_image().unwrap().save(&out).unwrap();
    println!("saved {out}");
}
