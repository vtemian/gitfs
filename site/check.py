"""Build GitFS with Hugo and verify links and benchmark results in the HTML."""

import csv
import json
import subprocess
from html.parser import HTMLParser
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from urllib.parse import urljoin, urlsplit
from xml.etree import ElementTree

ORIGIN = "https://gitfs.md"


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.canonical = None
        self.scheme = None
        self.canvas = None
        self.ids = set()
        self.links = []
        self.timings = {}
        self.trials = {}
        self.metric = None
        self.feed(path.read_text())
        self.close()

    def handle_starttag(self, tag, attrs):
        if tag == "meta" and ("name", "color-scheme") in attrs:
            self.scheme = dict(attrs).get("content")
        if tag == "meta" and ("name", "theme-color") in attrs:
            self.canvas = dict(attrs).get("content")
        if tag == "link" and ("rel", "canonical") in attrs:
            self.canonical = dict(attrs).get("href")
        for key, value in attrs:
            if key == "id":
                self.ids.add(value)
            if key in ("href", "src") and value:
                self.links.append(value)
            if tag == "tr" and key == "data-metric":
                self.metric = value
                self.timings[value] = []
                self.trials[value] = [json.loads(dict(attrs)[f"data-{name}"]) for name in ("python", "rust")]

    def handle_data(self, data):
        if self.metric and data.strip():
            self.timings[self.metric].append(data.strip())

    def handle_endtag(self, tag):
        if tag == "tr":
            self.metric = None


def check_timings(home, source):
    with source.open() as stream:
        rows = sorted(csv.DictReader(stream), key=lambda r: int(r["round"]))
    for metric in {r["metric"] for r in rows}:
        measured = [r for r in rows if r["metric"] == metric and r["round"] != "0"]
        trials = [
            [float(r["value"]) for r in measured if r["engine"] == engine]
            for engine in ("python", "development")
        ]
        if home.trials.get(metric) != trials:
            raise ValueError(f"Incorrect trial order or chart values for {metric}")
        python, rust = map(median, trials)
        unit = measured[0]["unit"]
        gain = f"{(1 - rust / python):.1%} less" if unit == "MiB" else f"{python / rust:.2f}×"
        expected = [f"{python:,.2f} {unit}", f"{rust:,.2f} {unit}", gain]
        if home.timings.get(metric, [])[1:] != expected:
            raise ValueError(f"Incorrect home page timings for {metric}, expected {expected}")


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
    check_timings(pages["/"], root / results[1:] / "python.csv")
    for stylesheet in ("site.css", "manual.css"):
        css = (root / stylesheet).read_text()
        if "color-scheme: dark;" not in css or f"background: {pages['/'].canvas};" not in css:
            raise ValueError(f"{stylesheet} does not match the site's dark canvas")
    for path, page in pages.items():
        if page.scheme != "dark" or page.canvas != pages["/"].canvas:
            raise ValueError(f"{path} does not share the homepage color scheme")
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
