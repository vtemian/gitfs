"""Build GitFS with Hugo and verify links across the generated HTML."""

import subprocess
from html.parser import HTMLParser
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urljoin, urlsplit
from xml.etree import ElementTree

ORIGIN = "https://gitfs.pages.dev"


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.canonical = None
        self.ids = set()
        self.links = []
        self.feed(path.read_text())
        self.close()

    def handle_starttag(self, tag, attrs):
        if tag == "link" and ("rel", "canonical") in attrs:
            self.canonical = dict(attrs).get("href")
        for key, value in attrs:
            if key == "id":
                self.ids.add(value)
            if key in ("href", "src") and value:
                self.links.append(value)


with TemporaryDirectory() as output:
    site = Path(__file__).resolve().parent
    subprocess.run(["hugo", "-s", site, "-d", output, "--panicOnWarning"], check=True)
    root = Path(output)
    pages = {
        "/" + path.relative_to(root).as_posix().removesuffix("index.html"): Page(path)
        for path in root.glob("**/index.html")
    }
    if "/" not in pages or "/docs/" not in pages:
        raise ValueError("Missing home page or documentation")
    results = "/docs/benchmarks/"
    if results not in pages or results not in pages["/"].links:
        raise ValueError("Missing benchmark report or home page link")
    for data in ("python.csv", "stable.csv"):
        source = site.parent / "benchmarks" / "writable" / data
        if data not in pages[results].links or (root / results[1:] / data).read_bytes() != source.read_bytes():
            raise ValueError(f"Missing or outdated benchmark download {data}")
    sitemap = ElementTree.parse(root / "sitemap.xml")
    if {loc.text for loc in sitemap.findall(".//{*}loc")} != {ORIGIN + path for path in pages}:
        raise ValueError("Sitemap does not match the Pages site")
    for path, page in pages.items():
        if page.canonical != ORIGIN + path:
            raise ValueError(f"{path} has unexpected canonical URL {page.canonical}")
        for link in page.links:
            target = urlsplit(urljoin(ORIGIN + path, link))
            if target.hostname != urlsplit(ORIGIN).hostname:
                continue
            if target.path in pages:
                if target.fragment and target.fragment not in pages[target.path].ids:
                    raise ValueError(f"{path} links to missing section {link}")
            elif not (root / target.path.lstrip("/")).is_file():
                raise ValueError(f"{path} links to missing file {link}")
    print(f"Checked links on {len(pages)} pages")
