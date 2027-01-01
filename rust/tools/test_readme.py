"""Check the README and GitHub Pages site against the public source bundle."""
from html.parser import HTMLParser
import posixpath
import re
import sys
import unittest
from urllib.parse import unquote, urlsplit
from xml.etree import ElementTree

sys.dont_write_bytecode = True
import source_bundle


class HeaderLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.media = []
        self.image_heights = {}

    def handle_starttag(self, tag, attrs):
        if tag == "img":
            image = dict(attrs)
            self.image_heights[image.get("src")] = image.get("height")
        for name, value in attrs:
            if name == "href":
                self.links.append(value or "")
            elif name == "src":
                self.media.append(value or "")
            elif name == "srcset":
                for item in (value or "").split(","):
                    self.media.append(item.split()[0] if item.strip() else "")


def prose(data):
    # PowerShell comments inside examples are not Markdown headings.
    return re.sub(r"^```.*?^```", "", data.decode("utf-8"), flags=re.M | re.S)


def broken_links(files):
    readme = prose(files["README.md"])
    html = HeaderLinks()
    html.feed(readme)
    html.close()
    # Inline links, including both destinations in [![badge](image)](target).
    urls = html.links + html.media + re.findall(r"\]\(([^\s)]*)\)", readme)
    media = set(html.media + re.findall(r"!\[[^\]]*\]\(([^\s)]*)\)", readme))
    for url in urls:
        link = urlsplit(url)
        if link.scheme or link.netloc:
            continue
        path = posixpath.normpath(unquote(link.path)) if link.path else "README.md"
        if not url or (url in media and not link.path):
            yield url
        elif path not in files:
            if url in media or not any(name.startswith(path + "/") for name in files):
                yield url
        elif link.fragment and path.endswith(".md"):
            headings = re.findall(r"^#{1,6} +(.+)$", prose(files[path]), re.M)
            anchors = {re.sub(r"[^\w -]", "", h.strip().lower()).replace(" ", "-") for h in headings}
            if unquote(link.fragment) not in anchors:
                yield url


class ReadmeTests(unittest.TestCase):
    def test_public_links_and_media(self):
        self.assertEqual(list(broken_links(source_bundle.collect(source_bundle.ROOT))), [])

    def test_readme_action_buttons_share_a_height(self):
        files = source_bundle.collect(source_bundle.ROOT)
        header = HeaderLinks()
        header.feed(prose(files["README.md"]))
        header.close()
        for button in ("start", "portable", "kofi", "coffee"):
            path = f"docs/media/{button}.svg"
            with self.subTest(button=button):
                # GitHub caps image height without upscaling smaller source graphics.
                self.assertEqual(header.image_heights.get(path), "42")
                svg = ElementTree.fromstring(files[path])
                self.assertEqual(svg.get("height"), "48")
                self.assertEqual(svg.find("{*}rect").get("rx"), "22.5")

    def test_pages_assets_and_anchors_work_below_a_project_path(self):
        files = source_bundle.collect(source_bundle.ROOT)
        page = files["docs/index.html"].decode()
        html = HeaderLinks()
        html.feed(page)
        html.close()
        ids = set(re.findall(r'\bid="([^"]+)"', page))
        for url in html.links + html.media:
            link = urlsplit(url)
            if link.scheme or link.netloc:
                continue
            if link.path:
                self.assertIn("docs/" + link.path, files)
            else:
                self.assertIn(link.fragment, ids)
        marks = [url for url in html.media if urlsplit(url).path == "site/mark.svg"]
        self.assertEqual(len(marks), 2)
        self.assertEqual(marks[0], marks[1])
        self.assertIn(marks[0], html.links)
        # These paths are resolved by the browser from CSS and the preview toggle.
        styles = files["docs/site/style.css"].decode()
        for asset in re.findall(r'url\("([^"]+)"\)', styles):
            self.assertIn("docs/site/" + asset, files)
        for theme in re.findall(r'data-theme="([^"]+)"', page):
            self.assertIn(f"docs/media/analysis-{theme}.png", files)
        self.assertEqual(files["docs/site/OFL-HostGrotesk.txt"], files["rust/fonts/OFL-HostGrotesk.txt"])

    def test_sponsors_match_the_repository_on_the_homepage_and_readme(self):
        files = source_bundle.collect(source_bundle.ROOT)
        funding = dict(re.findall(r"^(ko_fi|buy_me_a_coffee): (\w+)$",
                                  files[".github/FUNDING.yml"].decode(), re.M))
        for path in ("README.md", "docs/index.html"):
            html = HeaderLinks()
            html.feed(files[path].decode())
            html.close()
            self.assertIn("https://ko-fi.com/" + funding["ko_fi"], html.links)
            self.assertIn("https://buymeacoffee.com/" + funding["buy_me_a_coffee"], html.links)

    def test_missing_media_wrong_case_and_stale_headings(self):
        files = {
            "README.md": b"""## Try it!
[![Badge](https://example.org/badge)](#try-it) [Docs](docs/)
<a href="docs/guide.md#old"><img src="docs/Icon.png"></a>
<source srcset="docs/icon.png 1x, missing.png 2x"> ![Preview](docs)
[![Button](docs/icon.png)](missing.md)""",
            "docs/icon.png": b"",
            "docs/guide.md": b"## New\n```powershell\n# Old\n```\n",
        }
        self.assertCountEqual(broken_links(files), [
            "docs/guide.md#old", "docs/Icon.png", "missing.png", "missing.md", "docs",
        ])


if __name__ == "__main__":
    unittest.main()
