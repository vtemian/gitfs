"""Build GitFS with Hugo and verify links and benchmark results in the HTML."""

import csv
import subprocess
from html.parser import HTMLParser
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from urllib.parse import urljoin, urlsplit


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.ids = set()
        self.links = []
        self.timings = {}
        self.metric = None
        self.feed(path.read_text())
        self.close()

    def handle_starttag(self, tag, attrs):
        for key, value in attrs:
            if key == "id":
                self.ids.add(value)
            if key in ("href", "src") and value:
                self.links.append(value)
            if tag == "tr" and key == "data-metric":
                self.metric = value
                self.timings[value] = []

    def handle_data(self, data):
        if self.metric and data.strip():
            self.timings[self.metric].append(data.strip())

    def handle_endtag(self, tag):
        if tag == "tr":
            self.metric = None


def check_timings(home, source):
    with source.open() as stream:
        rows = [r for r in csv.DictReader(stream) if r["round"] != "0" and r["unit"] == "ms"]
    for metric in {r["metric"] for r in rows}:
        python, rust = (
            median(float(r["value"]) for r in rows if r["engine"] == engine and r["metric"] == metric)
            for engine in ("python", "development")
        )
        expected = [f"{python:,.2f}", f"{rust:,.2f}", f"{python / rust:.2f}×"]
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
    check_timings(pages["/"], root / results[1:] / "python.csv")
    for path, page in pages.items():
        for link in page.links:
            target = urlsplit(urljoin("https://gitfs.md" + path, link))
            if target.hostname != "gitfs.md":
                continue
            if target.path in pages:
                if target.fragment and target.fragment not in pages[target.path].ids:
                    raise ValueError(f"{path} links to missing section {link}")
            elif not (root / target.path.lstrip("/")).is_file():
                raise ValueError(f"{path} links to missing file {link}")
    print(f"Checked links on {len(pages)} pages")
