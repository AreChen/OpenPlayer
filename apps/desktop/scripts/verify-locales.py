"""Check desktop translations without normalizing duplicate JSON keys away."""
import json
from collections import Counter
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1] / "native/src/player"
PATTERN = re.compile(r"\{[^{}]+\}")


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key {key!r}")
        result[key] = value
    return result


def flatten(tree, prefix=""):
    for key, value in tree.items():
        path = prefix + key
        if not key or "." in key:
            raise ValueError(f"invalid key {path!r}")
        if isinstance(value, dict) and value:
            yield from flatten(value, path + ".")
        elif isinstance(value, str) and value.strip():
            yield path, value
        else:
            raise ValueError(f"expected non-empty label at {path}")


def load(path):
    try:
        return dict(flatten(json.loads(path.read_text("utf-8"), object_pairs_hook=unique)))
    except ValueError as error:
        raise SystemExit(f"{path.name} · {error}") from error


def verify_installer(tags):
    files = Path(__file__).resolve().parent
    languages = {"en-US": "English", "zh-CN": "SimpChinese", "zh-Hant": "TradChinese",
                 "es-ES": "Spanish", "pt-BR": "PortugueseBR", "ja-JP": "Japanese",
                 "ko-KR": "Korean", "de-DE": "German", "fr-FR": "French"}
    scripts = [files / "openplayer-windows.nsi", *files.glob("openplayer-*.nsh")]
    source = "\n".join(path.read_text("utf-8-sig") for path in scripts)
    registered = re.findall(r'^!insertmacro MUI_LANGUAGE "(\w+)"', source, re.M)
    if set(languages) != tags or Counter(registered) != Counter(languages.values()):
        raise SystemExit("Installer and desktop languages differ")
    groups = {lang.upper(): {} for lang in registered}
    for key, lang, text in re.findall(r'^LangString (\w+) \$\{LANG_(\w+)\} "(.+)"$', source, re.M):
        if lang not in groups or key in groups[lang] or not text.strip():
            raise SystemExit(f"Invalid installer translation {lang} {key}")
        groups[lang][key] = Counter(re.findall(r"\$\{\w+\}", text))
    if not groups["ENGLISH"] or any(group != groups["ENGLISH"] for group in groups.values()):
        raise SystemExit("Installer keys or placeholders differ between languages")
    print(f"{len(groups)} installer languages, {len(groups['ENGLISH'])} labels each")


def verify():
    directory = ROOT / "locale"
    en = load(directory / "en-US.json")
    tags = {path.stem for path in directory.glob("*.json")}
    names = "settings.appearance.languages."
    expected = {names + tag for tag in tags | {"system"}}
    if expected != {key for key in en if key.startswith(names)}:
        raise SystemExit("Language choices and JSON files differ")
    for tag in sorted(tags):
        texts = load(directory / f"{tag}.json")
        if texts.keys() != en.keys():
            raise SystemExit(f"{tag} · missing {en.keys()-texts.keys()} · extra {texts.keys()-en.keys()}")
        for key, text in texts.items():
            if Counter(PATTERN.findall(text)) != Counter(PATTERN.findall(en[key])) or re.search(
                    r"[{}]", PATTERN.sub("", text)):
                raise SystemExit(f"{tag} · placeholder mismatch in {key}")
            if key in expected and key != names + "system" and text != en[key]:
                raise SystemExit(f"{tag} · keep the native language name in {key}")
    verify_installer(tags)
    print(f"{len(tags)} languages, {len(en)} labels each")


if __name__ == "__main__":
    verify()
