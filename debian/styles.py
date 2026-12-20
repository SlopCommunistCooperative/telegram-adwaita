"""Extract media rules for libadwaita 1.7, whose GTK cannot parse @media."""
from pathlib import Path
import sys
from textwrap import dedent

source = Path("data/resources")
out = Path(sys.argv[1])
css = (source / "style.css").read_text()
base, variants = css.split("@media (prefers-color-scheme: dark) {")
dark, contrast = variants.split("@media (prefers-contrast: more) {")
(out / "style.css").write_text(base.rstrip() + "\n")
for name, block in [("style-dark.css", dark), ("style-hc.css", contrast)]:
    # Top-level closing braces are unindented in the upstream stylesheet.
    rules, tail = block.split("\n}", 1)
    if tail.strip():
        raise ValueError(f"Unexpected CSS after {name}")
    (out / name).write_text(dedent(rules).strip() + "\n")

manifest = (source / "resources.gresource.xml").read_text()
entry = '<file compressed="true">style.css</file>'
if manifest.count(entry) != 1:
    raise ValueError("Missing or ambiguous base stylesheet")
styles = [entry.replace("style.css", name) for name in
          ("style.css", "style-dark.css", "style-hc.css")]
(out / "resources.gresource.xml").write_text(manifest.replace(entry, "\n    ".join(styles)))
