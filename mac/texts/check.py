"""Checks that every text of the app has an English version, and writes the two languages.

    check.py FOUND_FOLDER RESOURCES_FOLDER

FOUND_FOLDER holds what the Swift compiler lists with -emit-localized-strings. The texts of the
code are French; en.json gives their English version. The engine has its own in english.json.
"""
import json
import pathlib
import re
import sys

here = pathlib.Path(__file__).resolve().parent
found, resources = map(pathlib.Path, sys.argv[1:3])
english = json.loads((here / "en.json").read_text())

keys = set()
for file in found.glob("*.stringsdata"):
    for table in json.loads(file.read_text())["tables"].values():
        keys.update(entry["key"] for entry in table)
# What is only a value, a symbol or a number reads the same in both languages.
keys = {key for key in keys if re.search(r"[^\W\d_]{2}|T\d", re.sub(r"%(\d\$)?(@|l?ld|l?lu|l?f)", "", key))}

faults = [f"without English: {key}" for key in sorted(keys - english.keys())]
faults += [f"no longer used: {key}" for key in sorted(english.keys() - keys)]


def values(text):
    """Types of the values of a text, in their order: `%2$@` is the second one."""
    listed = re.findall(r"%(?:(\d)\$)?(@|lld|llu|lf|ld)", text)
    return {int(place) if place else i + 1: kind for i, (place, kind) in enumerate(listed)}


for key, text in english.items():
    known = values(key)
    if any(known.get(place) != kind for place, kind in values(text).items()):
        faults.append(f"other values in English: {key}")

# French that no translation goes through: `tr("…")` or a text of SwiftUI is missing.
names = json.loads((here.parent / "engine/src/english.json").read_text())["names"]
names = {name.replace("’", "'").lower() for name in names}
# Names of the system or of the app, and words that both languages share.
same = {"Lumen", "OK", "English", "AppleLanguages", "Mezzanine"}
accents = re.compile("[éèêàâçîïôùûœÉÀŒ’«]")
literal = re.compile(r'"((?:[^"\\]|\\.)*)"')
patterns = {re.sub(r"%(@|lld|lf)", "\0", key).replace("%%", "%") for key in keys}
for file in sorted((here.parent / "Sources").glob("*.swift")):
    for number, line in enumerate(file.read_text().splitlines(), 1):
        if line.lstrip().startswith("//") or "// not shown" in line:
            continue
        # A value may hold a text itself: the innermost literals are looked at first.
        plain = re.sub(r"\\\((?:[^()]|\((?:[^()]|\([^()]*\))*\))*\)", "\0", line)
        for match in literal.finditer(plain):
            text = match[1]
            # The keys of a dictionary are for the code.
            if plain[match.end():].startswith(":"):
                continue
            french = accents.search(text) or re.match(r"[A-ZÉÀ][a-zéè]", text)
            if not french or len(text) == 1 or text in patterns or text in same:
                continue
            if not all(part.replace("’", "'").lower() in names for part in text.removesuffix(" \0").split(" / ")):
                shown = text.replace("\0", "…")
                faults.append(f"{file.name}:{number}, not translated: {shown}")

# The measures of a layout come from the engine under a name of its own.
rules = (here.parent.parent / "src/scene/plan/arrange/rules.rs").read_text()
shown = (here.parent / "Sources/MeasuresView.swift").read_text()
for name in re.findall(r'figures\(\s*"([^"]+)"', rules) + re.findall(r'const [A-Z]+: &str = "([^"]+)"', rules):
    if f'"{name}": tr(' not in shown:
        faults.append(f"MeasuresView.swift, measure without a name: {name}")

if faults:
    print("\n".join(faults), file=sys.stderr)
    sys.exit(f"error: {len(faults)} texts to correct, see mac/texts/en.json")


def write(language, texts):
    folder = resources / f"{language}.lproj"
    folder.mkdir(parents=True, exist_ok=True)
    quote = lambda text: json.dumps(text, ensure_ascii=False)
    lines = [f"{quote(key)} = {quote(text)};" for key, text in sorted(texts.items())]
    (folder / "Localizable.strings").write_text("\n".join(lines) + "\n")
    (folder / "InfoPlist.strings").write_text('"CFBundleName" = "Lumen";\n')


write("en", english)
write("fr", {key: key for key in english})
print(f"{len(english)} texts in both languages")
