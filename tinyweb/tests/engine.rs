use tinyweb::layout::Item;
use tinyweb::{NoResources, Page};

fn render(html: &str, width: i32) -> Page {
    let mut page = Page::parse(html, &mut NoResources);
    page.layout(width, &mut NoResources);
    page
}

fn words(page: &Page) -> Vec<(i32, i32, String)> {
    page.display_list()
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { x, y, text, .. } => Some((*x, *y, text.to_string())),
            _ => None,
        })
        .collect()
}

#[test]
fn whitespace_between_inline_elements_is_one_space() {
    let page = render("<p><b><a href=x>Hacker News</a></b>\n    <a href=y>new</a></p>", 400);
    let w = words(&page);
    assert_eq!(w.len(), 3, "{w:?}");
    // 16px text: 8 px per character, so "Hacker News" ends at x + 88 and one space follows.
    assert_eq!(w[2].0 - w[1].0, 4 * 8 + 8, "{w:?}");
}

#[test]
fn text_wraps_at_the_viewport_width() {
    let page = render("<body style='margin:0'><p style='margin:0'>aaaa bbbb cccc dddd</p>", 80);
    let w = words(&page);
    assert_eq!(w.len(), 4);
    assert_eq!((w[0].0, w[1].0), (0, 40));
    assert!(w[2].1 > w[0].1, "the third word is on a new line: {w:?}");
}

#[test]
fn nested_lists_are_nested() {
    let page = render("<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul>", 400);
    let w = words(&page);
    let x = |name: &str| w.iter().find(|(_, _, t)| t == name).unwrap().0;
    assert!(x("b") > x("a"), "{w:?}");
    assert_eq!(x("a"), x("c"));
}

#[test]
fn links_can_be_found_by_position() {
    let page = render("<body style='margin:0'><p style='margin:0'><a href='/go'>click</a> not</p>", 300);
    assert_eq!(page.link_at(10, 5), Some("/go"));
    assert_eq!(page.link_at(100, 5), None);
}

#[test]
fn css_cascade_uses_specificity_and_importance() {
    let page = render(
        "<style>p { color: red } #a { color: blue } .b { color: green !important } </style><p id=a class=b style='color: yellow'>x</p>",
        300,
    );
    let color = page.display_list().items.iter().find_map(|i| if let Item::Text { color, .. } = i { Some(*color) } else { None }).unwrap();
    assert_eq!(color, 0xff00_8000, "!important beats the inline style and the id");
}

#[test]
fn media_queries_follow_the_viewport() {
    let html = "<style>p { color: black } @media (max-width: 500px) { p { color: red } }</style><p>x</p>";
    let color = |width| render(html, width).display_list().items.iter().find_map(|i| if let Item::Text { color, .. } = i { Some(*color) } else { None }).unwrap();
    assert_eq!(color(800), 0xff00_0000);
    assert_eq!(color(400), 0xffff_0000);
}

#[test]
fn tables_share_the_width() {
    let page = render("<body style='margin:0'><table width=100% cellspacing=0><tr><td>left</td><td>right</td></tr></table>", 400);
    let w = words(&page);
    assert!(w[1].0 > 100, "the second cell starts well to the right: {w:?}");
}

#[test]
fn urls_resolve_like_a_browser() {
    use tinyweb::url::resolve;
    assert_eq!(resolve("https://a.com/x/y.html", "z.html"), "https://a.com/x/z.html");
    assert_eq!(resolve("https://a.com/x/y.html", "../z"), "https://a.com/z");
    assert_eq!(resolve("https://a.com/x/y.html", "/top"), "https://a.com/top");
    assert_eq!(resolve("https://a.com/x/y.html", "//b.com/q"), "https://b.com/q");
    assert_eq!(resolve("https://a.com/x/y.html?q=1", "?r=2"), "https://a.com/x/y.html?r=2");
    assert_eq!(resolve("https://a.com/x/", "http://c.com"), "http://c.com");
}

#[test]
fn broken_markup_never_panics() {
    for html in ["", "<", "<<<>>>", "<p><b>unclosed", "</div></p></b>", "<a href='x", "<style>p{", "<table><td>x", "&#x110000; &bogus; &", "<ul><li><ul><li>"] {
        let _ = render(html, 200);
    }
}
