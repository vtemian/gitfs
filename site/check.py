"""Build GitFS with Hugo and verify links and benchmark results in the HTML."""

import csv
import json
import re
import subprocess
from html.parser import HTMLParser
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from urllib.parse import urljoin, urlsplit
from xml.etree import ElementTree


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.ids = set()
        self.links = []
        self.anchors = []
        self.canonicals = []
        self.stylesheets = []
        self.meta = {}
        self.title = ""
        self.text = []
        self.in_title = False
        self.headings = 0
        self.in_schema = False
        self.schema = ""
        self.timings = {}
        self.trials = {}
        self.metric = None
        self.feed(path.read_text())
        self.close()

    def handle_starttag(self, tag, attrs):
        data = dict(attrs)
        if tag in ("p", "pre", "code", "div"):
            self.text.append("\n")
        if tag == "script":
            self.in_schema = data.get("type") == "application/ld+json"
        if tag == "title":
            self.in_title = True
        if tag == "h1":
            self.headings += 1
        if tag == "a" and "href" in data:
            self.anchors.append(data["href"])
        if tag == "link" and data.get("rel") == "canonical":
            self.canonicals.append(data["href"])
        if tag == "link" and data.get("rel") == "stylesheet":
            self.stylesheets.append(urlsplit(data["href"]).path)
        if tag == "meta":
            self.meta[data.get("name") or data.get("property")] = data.get("content")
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
        self.text.append(data)
        if self.in_schema:
            self.schema += data
        if self.in_title:
            self.title += data
        if self.metric and data.strip():
            self.timings[self.metric].append(data.strip())

    def handle_endtag(self, tag):
        if tag in ("p", "pre", "code", "div"):
            self.text.append("\n")
        if tag == "script":
            self.in_schema = False
        if tag == "title":
            self.in_title = False
        if tag == "tr":
            self.metric = None


def check_examples(pages):
    # Join syntax highlighting spans before checking commands and inline prose.
    # Look for commands at shell boundaries, including inside inline code.
    # In prose, match subcommands, flags or a repository and mount point.
    command = re.compile(
        r"(?:^|[;&|(])[ \t]*(?:\$ )?(?:sudo )?(?:\S*/)?gitfs[ \t]+\S+"
        r"|(?<![\w./])gitfs[ \t]+(?:status\b|sync\b|search\b|-\S+|\S+[ \t]+\S+)",
        re.MULTILINE,
    )
    for path, page in pages.items():
        if path.startswith(("/docs/", "/guides/", "/templates/memory-md/")):
            if match := command.search("".join(page.text)):
                raise ValueError(f"GitFS command on {path}: {match.group()}")


def check_search(root, pages):
    domain = "https://gitfs.md"
    missing = Page(root / "404.html")
    if (missing.meta.get("robots") != "noindex" or missing.canonicals
            or not {"/", "/docs/", "/guides/", "/blog/"}.issubset(missing.anchors)):
        raise ValueError("Missing or indexable error page")
    if f"Sitemap: {domain}/sitemap.xml" not in (root / "robots.txt").read_text():
        raise ValueError("Missing sitemap in robots.txt")
    locations = [n.text for n in ElementTree.parse(root / "sitemap.xml").findall("{*}url/{*}loc")]
    if sorted(locations) != sorted(domain + path for path in pages):
        raise ValueError(f"Sitemap mismatch: {locations}")
    directory = (root / "llms.txt").read_text()
    if directory != (root / "llm.txt").read_text() or not directory.startswith("# GitFS\n\n> "):
        raise ValueError("Both LLM directory paths must serve the same GitFS overview")
    entries = [line for line in directory.splitlines() if f"]({domain}/" in line]
    expected = [
        f"- [{page.title}]({domain}{path}): {page.meta['description']}"
        for path, page in pages.items()
    ]
    if sorted(entries) != sorted(expected):
        raise ValueError("The LLM directory must match every page's URL, title and description exactly once")
    if any("/llms.txt" not in page.links for page in pages.values()):
        raise ValueError("Missing link to /llms.txt")
    feed = ElementTree.parse(root / "blog/index.xml")
    articles = [domain + p for p in pages if p.startswith("/blog/") and p != "/blog/"]
    if not articles or sorted(articles) != sorted(item.text for item in feed.findall("channel/item/link")):
        raise ValueError("Blog feed must include every article once")
    if "/blog/index.xml" not in pages["/blog/"].anchors:
        raise ValueError("Missing RSS link in blog")
    titles = set()
    descriptions = set()
    for path, page in pages.items():
        if (page.meta.get("color-scheme") != "dark" or "/site.css" not in page.stylesheets
                or page.meta.get("theme-color") != pages["/"].meta["theme-color"]):
            raise ValueError(f"Missing shared dark theme on {path}")
        if page.canonicals != [domain + path] or page.meta.get("og:url") != domain + path:
            raise ValueError(f"Incorrect canonical URL on {path}")
        if not page.title or page.title in titles or page.headings != 1:
            raise ValueError(f"Check title and H1 on {path}")
        titles.add(page.title)
        description = page.meta.get("description")
        if (not description or description in descriptions or page.meta.get("og:description") != description
                or page.meta.get("og:title") != page.title):
            raise ValueError(f"Check metadata on {path}")
        descriptions.add(description)
        if path.startswith("/blog/") and path != "/blog/":
            post = json.loads(page.schema)
            if (post["@type"] != "BlogPosting" or post["mainEntityOfPage"] != domain + path
                    or post["headline"] + " · GitFS" != page.title
                    or path not in pages["/blog/"].anchors or page.meta.get("og:type") != "article"):
                raise ValueError(f"Missing blog entry or incorrect structured data on {path}")

    # A sitemap entry is no substitute for an ordinary link from the site.
    reached = {"/"}
    pending = ["/"]
    while pending:
        path = pending.pop()
        for href in pages[path].anchors:
            target = urlsplit(urljoin(domain + path, href))
            if target.hostname == "gitfs.md" and target.path in pages and target.path not in reached:
                pending.append(target.path)
                reached.add(target.path)
    if missing := pages.keys() - reached:
        raise ValueError(f"No link path from the homepage to {missing}")


def check_memory_results(root, source):
    data = root / "data/writable-ioctl"
    search = (root / "blog/search-agent-memory-after-a-write/index.html").read_text()
    fuse = (root / "blog/fuse-security-capability/index.html").read_text()

    def rows(name):
        path = data / f"{name}.csv"
        if path.read_bytes() != (source / path.name).read_bytes():
            raise ValueError(f"Stale blog download {path.name}")
        with path.open() as stream:
            return list(csv.DictReader(stream))

    def require(article, value):
        if value not in article:
            raise ValueError(f"Missing measured result in blog: {value}")

    ext4 = rows("ioctl-ext4")
    for case in ("rewrite", "stdin", "single", "same10", "rename", "batch10", "batch100"):
        first = [int(r["first_ns"]) for r in ext4 if r["case"] == case and int(r["round"])]
        if len(first) != 80:
            raise ValueError(f"Incomplete search results for {case}")
        ns = median(first)
        require(search, f"{ns / 1000:.2f} µs" if ns < 1e6 else f"{ns / 1e6:.2f} ms")

    for name in ("ioctl-ext4", "pair-ext4", "pair-pin", "pair-tmpfs"):
        samples = [int(r["on_ns"]) - int(r["off_ns"]) for r in rows(name)
                   if int(r["round"]) and r["case"] in ("rewrite", "single", "stdin")]
        delta = f"{median(samples) / 1000:.2f} µs".replace("-", "−")
        require(search if name == "ioctl-ext4" else fuse, delta)

    for row in rows("requests"):
        if row["mount"] == "indexed":
            for key in ("write", "security_capability", "search_xattr", "search_ioctl"):
                require(fuse, f">{int(row[key]):,}</td>")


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


def check_options(repo):
    # Documentation changes skip the Rust tests that compare the manual with the built-in help.
    source = (repo / "src/options.rs").read_text().split("#[cfg(test)]")[0]

    def names(pattern):
        return set(re.findall(r'"(\w+)"', "".join(re.findall(pattern, source, re.DOTALL))))

    # Options with a default have a table row. Aliases and the remaining flags appear in prose.
    tabled = names(r"\bopt\(\s*&\[(.*?)\]") | names(r'\bflag\(\s*&\[([^\]]*)\],\s*"[^"]*",?\s*\)\s*\.default\(')
    listed = tabled | names(r"(?:flag|aliases)\(\s*&\[(.*?)\]")
    manual = (repo / "docs/arguments.md").read_text()
    rows = set(re.findall(r"`(\w+)`", "".join(re.findall(r"^\| (`[^|]+) \|", manual, re.MULTILINE))))
    if not tabled or tabled == listed or rows != tabled:
        raise ValueError(f"Mount option tables differ in docs/arguments.md and src/options.rs: {rows ^ tabled}")
    if missing := listed - set(re.findall(r"`(\w+)`", manual)):
        raise ValueError(f"Mount options missing from docs/arguments.md: {missing}")


with TemporaryDirectory() as output:
    site = Path(__file__).resolve().parent
    check_options(site.parent)
    subprocess.run(["hugo", "-s", site, "-d", output, "--panicOnWarning"], check=True)
    root = Path(output)
    pages = {
        "/" + path.relative_to(root).as_posix().removesuffix("index.html"): Page(path)
        for path in root.glob("**/index.html")
    }
    if "/" not in pages or "/docs/" not in pages:
        raise ValueError("Missing home page or documentation")
    check_search(root, pages)
    check_examples(pages)
    template = "/templates/memory-md/"
    for path in (template, "/guides/codex-memory/", "/guides/claude-code-memory/"):
        if path not in pages["/guides/"].anchors or path not in pages["/docs/agent-memory/"].anchors:
            raise ValueError(f"Missing guide link to {path}")
    note = template + "memory.md"
    if note not in pages[template].anchors:
        raise ValueError("Missing memory.md template or download")
    example = (root / note[1:]).read_text()
    if example != (site / "static" / note[1:]).read_text() or example not in (site.parent / "docs/agent-memory.md").read_text():
        raise ValueError("Download and walkthrough must use the same note")
    mount_guide = "/guides/mount-git-repository/"
    if mount_guide not in pages["/"].anchors or mount_guide not in pages["/guides/"].anchors:
        raise ValueError("Missing mount guide in homepage or guide directory")
    # Keep inbound links from the original manual, including bookmarks.
    for chapter, fragments in {
        "": "chapters",
        "usage/": "sharing-notes",
        "arguments/": "fuse-and-logging agent-search",
        "mounts/": "linux-mount local-example checking-and-requesting-sync shutdown-and-recovery",
        "how-it-works/": "checkout-and-cache-invalidation",
        "examples/": "wordpress linux-kernel git-lfs search-a-shared-notebook",
        "filesystem/": "working-files snapshots restore-a-deleted-file permissions-and-limits",
        "synchronization/": "when-does-gitfs-push check-a-push two-writers when-the-remote-is-unavailable after-a-failed-unmount",
    }.items():
        path = "/docs/" + chapter
        if missing := set(fragments.split()) - pages[path].ids:
            raise ValueError(f"Missing legacy sections on {path}: {missing}")
    guide = pages["/docs/usage/"]
    for path in ("/", "/docs/", "/docs/usage/"):
        if "/docs/agent-memory/" not in pages[path].anchors:
            raise ValueError(f"Missing agent memory guide link on {path}")
    for section in ("installation", "ubuntu", "linux", "macos", "build-from-source", "agent-memory"):
        if section not in guide.ids:
            raise ValueError(f"Missing installation guide section {section}")
    readme = (site.parent / "README.md").read_text()
    archives = re.findall(r"\((https://github.com/vtemian/gitfs/releases/download/[^)]+\.tar\.gz)\)", readme)
    if not archives or not set(archives).issubset(guide.links):
        raise ValueError("Installation guide is missing release downloads from the README")
    # macOS installers ship separately from the Linux release in Cargo.toml.
    installer = re.compile(
        r"https://github\.com/vtemian/gitfs/releases/download/macos-v(?P<version>\d+\.\d+\.\d+)/"
        r"GitFS-(?P=version)-macos-arm64\.pkg"
    )
    package = next((url for url in guide.anchors if installer.fullmatch(url)), None)
    if not package or f"({package})" not in readme or package + ".sha256" not in guide.anchors:
        raise ValueError("Missing or inconsistent macOS installer and checksum links")
    brew = "brew install --cask vtemian/tap/gitfs"
    if brew not in readme or brew not in "".join(guide.text):
        raise ValueError("Missing Homebrew install command in the README or installation guide")
    for path in ("/", "/docs/"):
        page = pages[path]
        if brew not in "".join(page.text) or not {package, "/docs/usage/#macos"}.issubset(page.anchors):
            raise ValueError(f"Missing macOS guide, cask or installer on {path}")
    results = "/docs/benchmarks/"
    if results not in pages or results not in pages["/"].links:
        raise ValueError("Missing benchmark report or home page link")
    for data in ("python.csv", "stable.csv"):
        source = site.parent / "benchmarks" / "writable" / data
        if data not in pages[results].links or (root / results[1:] / data).read_bytes() != source.read_bytes():
            raise ValueError(f"Missing or outdated benchmark download {data}")
    check_timings(pages["/"], root / results[1:] / "python.csv")
    check_memory_results(root, site.parent / "benchmarks/memory/results/writable-ioctl")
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
