"""Check the localized README links offline, optionally against a gh release view export."""
import argparse
import json
from pathlib import Path
import re
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[3]
RELEASES = "https://github.com/AreChen/OpenPlayer/releases"
LATEST = f"{RELEASES}/latest"
CHECKSUMS = f"{LATEST}/download/release-assets.json"
PACKAGES = ("x64-setup.exe", "arm64.dmg", "amd64.deb", "amd64.AppImage")
LINK = re.compile(r'(?:\]\(|(?:href|src|srcset)=")([^")]+)')
# GitHub renders the film inline when its attachment URL is a paragraph of its own.
FILM = re.compile(r"(?<=\n\n)https://github\.com/user-attachments/assets/[0-9a-f-]{36}(?=\n\n)")


def verify_links(path, text, pages):
    linked = set()
    for target in LINK.findall(text):
        url = urlsplit(target)
        if url.scheme == "https":
            continue
        dest = (path.parent / url.path).resolve() if url.path else path
        if not dest.is_relative_to(ROOT) or not dest.exists():
            raise SystemExit(f"{path}: broken local link {target}")
        if url.fragment:
            body = dest.read_text(encoding="utf-8")
            headings = {title.lower() for title in re.findall(r"^## (.+)$", body, re.M)}
            if url.fragment not in headings and f'<a name="{url.fragment}">' not in body:
                raise SystemExit(f"{path}: missing anchor {target}")
        if dest in pages and url.path:
            linked.add(dest)
    if linked != pages - {path}:
        raise SystemExit(f"{path}: language switcher should link to all other editions")


def verify(release):
    locales = {p.stem for p in (ROOT / "apps/desktop/native/src/player/locale").glob("*.json")}
    pages = {ROOT / "README.md", ROOT / "README.zh-CN.md"}
    translations = ROOT / "docs/readme"
    pages.update(translations / f"{tag}.md" for tag in locales - {"en-US", "zh-CN"})
    if set(translations.glob("*.md")) - pages:
        raise SystemExit("README translations do not match player locales")

    english = (ROOT / "README.md").read_text(encoding="utf-8")
    film = FILM.findall(english)
    if len(film) != 1:
        raise SystemExit("README.md: embed one GitHub video attachment on its own line")
    if release:
        data = json.loads(release.read_bytes())
        if data["isDraft"] or data["isPrerelease"]:
            raise SystemExit("Expected a stable release")
        version = data["tagName"].removeprefix("v")
        assets = {item["name"] for item in data["assets"] if item["state"] == "uploaded" and item["size"]}
        expected = {f"OpenPlayer_{version}_{suffix}" for suffix in PACKAGES} | {"release-assets.json"}
        if missing := expected - assets:
            raise SystemExit(f"Missing release assets: {missing}")

    for path in sorted(pages):
        text = path.read_text(encoding="utf-8")
        verify_links(path, text, pages)
        releases = {link for link in LINK.findall(text) if link.startswith(f"{RELEASES}/")}
        if releases != {LATEST, CHECKSUMS} or re.search(r"^## .*\b\d+\.\d+\.\d+\b", text, re.M):
            raise SystemExit(f"{path}: use the latest release and checksum links without pinning a version")
        # Keep the release asset check above, even though package filenames
        # are no longer repeated on every translated landing page.
        links = [Path(urlsplit(url).path).name for url in LINK.findall(text)]
        if "openplayer-cinema.gif" not in links or "openplayer-cinema.webp" not in links or "prefers-reduced-motion: reduce" not in text:
            raise SystemExit(f"{path}: missing animated banner or reduced-motion alternative")
        if FILM.findall(text) != film or "openplayer-film.mp4" in links:
            raise SystemExit(f"{path}: embed the same video as README.md without a separate film link")
        if text.count("\n## ") != english.count("\n## "):
            raise SystemExit(f"{path}: check section count")
    print(f"{len(pages)} README editions, latest release and SHA-256 links verified")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", type=Path, help="gh release view --json tagName,assets,isDraft,isPrerelease")
    verify(parser.parse_args().release)
