# tinyweb

A tiny HTML and CSS rendering engine in safe Rust. `no_std` (it needs `alloc`), no unsafe code in
the engine itself, and it draws into any `&mut [u32]` framebuffer.

It was written for [TinyOS](https://github.com/vbs-0/tinyos) as its own browser engine, and lives in its
own folder with its own workspace so it can be used, and published, on its own.

```rust
let mut page = tinyweb::Page::parse(html, &mut resources);
page.layout(width, &mut resources);                 // style + layout for a viewport width
page.paint(&mut canvas, 0, 0, width, height, scroll, &resources);
let link = page.link_at(x, y_in_page);              // Option<&str>
```

`Resources` is how the page asks its surroundings for things (external stylesheets, image sizes and
pixels); every method is optional.

## What works

- **HTML**: a forgiving tokenizer and tree builder (void elements, raw text elements, entities,
  implied end tags for `p`, `li`, `dt`/`dd`, `tr`/`td`, `option`, synthesised `html`/`head`/`body`).
- **CSS**: type, class, id, attribute, `:first-child`/`:last-child`/`:link`/`:root`/`:empty` selectors
  with descendant, child and sibling combinators; specificity, `!important`, inheritance, `inline
  style=""`, `<style>` and linked sheets, `@media` on width, `vw`/`vh`, `em`/`rem`/`%`, colours
  (named, hex, `rgb()`/`rgba()`), shorthands for margin, padding, border, background and font.
- **Layout**: block and inline formatting with line breaking, margin collapsing, auto margins,
  `max-width`, lists with markers, `<br>`, `<hr>`, form controls as boxes, and tables with column
  widths from their content, `colspan`, `cellpadding`, `cellspacing` and `border`.
- **Painting**: rectangles, borders, backgrounds with alpha, text (bold, italic, underline,
  line-through) in a built-in 8x8 bitmap font, images, link hit-testing.
- **Images**: PNG (all colour types and bit depths, interlaced or not, `tRNS` transparency), GIF
  (interlaced, transparent) and JPEG (baseline, progressive, grayscale, CMYK) decode to pixels in
  the crate. `tinyweb::Images` is a ready-made cache an embedder feeds bytes into; `data:` URLs
  decode inline.
- **URLs**: resolving relative references the way a browser does.

Real pages render: Hacker News (tables, external CSS) looks like Hacker News.

## What does not, yet

JavaScript; `position`, floats, flexbox and grid (they fall back to normal flow, so modern layouts
are wrong); generated content (`::before`/`::after`); web fonts and anti-aliased proportional text
(the font is a fixed-width bitmap); forms that submit. Those are the roadmap, in roughly that
order after fonts.

## Developing

```sh
cargo test                                           # parser, cascade, layout and URL tests
python compare_decode.py                             # decoders against PIL, pixel by pixel
cargo run --release --example render -- pages/hello.html out.png 800   # a page to a PNG
cargo run --release --example dump -- pages/hello.html                 # the display list as text
```

The decoder comparison needs Pillow and pypng (`pip install pillow pypng`), regenerates nothing on
its own and compares the checked-in test images in `testdata/` against the reference implementation:
PNG and GIF must match exactly, JPEG must match except for the outermost pixel columns, where the
upsampling kernel is unspecified.

## Credits

Written with `robinson` (Matt Brubeck's "Let's build a browser engine" tutorial), NetSurf, Ladybird's
LibWeb and the HTML and CSS specifications as references. See [NOTICE.md](NOTICE.md).

Licensed under Apache-2.0 (see `LICENSE`).
