"""Save a web page and its stylesheets for offline rendering with tinyweb's `render` example.

    python scripts/snapshot.py https://example.com/ out/example
    cd tinyweb && cargo run --release --example render -- ../out/example/index.html ../out/example.png 1000 1400

Stylesheet links are rewritten to the saved files; images are left alone (the render shows their
placeholders). This is a looking glass for layout and CSS work, not a faithful archiver.
"""
import re
import sys
import urllib.parse
import urllib.request
from pathlib import Path

UA = "Mozilla/5.0 (X11; Linux x86_64) tinyweb-snapshot"


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": UA, "Accept-Encoding": "identity"})
    with urllib.request.urlopen(request, timeout=25) as response:
        return response.read()


def main():
    url, out = sys.argv[1], Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    html = fetch(url).decode("utf-8", "replace")
    count = 0

    def replace(match):
        nonlocal count
        tag = match.group(0)
        if not re.search(r"rel\s*=\s*[\"']?stylesheet", tag, re.I):
            return tag
        href = re.search(r"href\s*=\s*[\"']([^\"']+)[\"']", tag, re.I)
        if not href:
            return tag
        target = urllib.parse.urljoin(url, href.group(1).replace("&amp;", "&"))
        try:
            css = fetch(target).decode("utf-8", "replace")
        except Exception as error:  # a broken sheet should not stop the snapshot
            print("skip", target, error)
            return ""
        name = f"sheet{count}.css"
        count += 1
        # Imports and url() references are made absolute so the page can still find them.
        css = re.sub(r"url\(\s*['\"]?(?!data:|https?:|//)([^'\")]+)['\"]?\s*\)", lambda m: "url(" + urllib.parse.urljoin(target, m.group(1)) + ")", css)
        (out / name).write_text(css, encoding="utf-8")
        return f'<link rel="stylesheet" href="{name}">'

    html = re.sub(r"<link\b[^>]*>", replace, html, flags=re.I)
    (out / "index.html").write_text(html, encoding="utf-8")
    print("saved", out / "index.html", f"({len(html)} bytes, {count} stylesheets)")


main()
