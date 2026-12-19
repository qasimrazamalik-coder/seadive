//! Shows the overlay for a while: `cargo run --example overlay_demo -- 400 300 "click Send" 1500`.
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let x = a.get(1).and_then(|v| v.parse().ok()).unwrap_or(400);
    let y = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(300);
    let label = a.get(3).cloned().unwrap_or_else(|| "click Send".into());
    let ms = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(1500);
    seadive::overlay::flash(x, y, &label, ms)
}
