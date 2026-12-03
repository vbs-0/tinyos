//! `cargo run --example dump -- page.html [width]`: prints the display list, for debugging layout.
use tinyweb::layout::Item;
use tinyweb::{NoResources, Page};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let html = std::fs::read_to_string(&args[1]).expect("cannot read the page");
    let width: i32 = args.get(2).and_then(|w| w.parse().ok()).unwrap_or(800);
    let mut page = Page::parse(&html, &mut NoResources);
    page.layout(width, &mut NoResources);
    for item in &page.display_list().items {
        match item {
            Item::Rect { x, y, w, h, color } => println!("rect  {x},{y} {w}x{h} {color:08x}"),
            Item::Text { x, y, text, size, color, .. } => println!("text  {x},{y} size {size} {color:08x} {text:?}"),
            Item::Image { x, y, w, h, src, .. } => println!("image {x},{y} {w}x{h} {src}"),
        }
    }
    println!("height {}", page.height());
}
