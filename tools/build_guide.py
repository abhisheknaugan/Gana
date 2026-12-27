"""Build the documentation site from the project Markdown files."""
import argparse
import html
import posixpath
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
REPO = "https://github.com/abhisheknaugan/Gana"
PAGES = {
    "guide": "Getting started",
    "standalone-player": "Standalone player",
    "reference-world": "Reference world",
    "windows-setup": "Windows setup",
    "editor-design": "Editor",
    "asset-import": "Asset import",
    "architecture": "Architecture",
    "roadmap": "Roadmap",
    "v1-scope": "Version one scope",
    "v1-readiness-review": "V1 readiness review",
    "production-bottleneck-audit": "Production bottlenecks",
    "progress-workflows": "Progress tracking",
    "open-source-survey": "Open-source survey",
}
INLINE = re.compile(r"\x60([^\x60]+)\x60|\[([^\]]+)\]\(([^)]+)\)|\*\*([^*]+)\*\*")


def link_target(target, source):
    if re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target) or target.startswith("#"):
        return target
    path, sep, fragment = target.partition("#")
    resolved = posixpath.normpath(posixpath.join(posixpath.dirname(source), path))
    if resolved.startswith("docs/") and resolved[5:-3] in PAGES and resolved.endswith(".md"):
        url = resolved[5:-3] + ".html"
    else:
        url = REPO + "/blob/main/" + resolved
    return url + (sep + fragment if sep else "")


def inline(text, source):
    out, end = [], 0
    for match in INLINE.finditer(text):
        out.append(html.escape(text[end:match.start()]))
        code, label, target, bold = match.groups()
        if code is not None:
            out.append("<code>" + html.escape(code) + "</code>")
        elif label is not None:
            url = link_target(target, source)
            out.append('<a href="' + html.escape(url, quote=True) + '">' + html.escape(label) + "</a>")
        else:
            out.append("<strong>" + html.escape(bold) + "</strong>")
        end = match.end()
    return "".join(out) + html.escape(text[end:])


def markdown(text, source):
    lines = text.splitlines()
    out, sections = [], []
    i = 0
    while i < len(lines):
        line = lines[i].strip()
        if not line:
            i += 1
            continue
        if line.startswith("```"):
            code = []
            i += 1
            while i < len(lines) and not lines[i].strip().startswith("```"):
                code.append(lines[i])
                i += 1
            out.append("<pre><code>" + html.escape("\n".join(code)) + "</code></pre>")
            i += 1
            continue
        heading = re.match(r"^(#{1,6})\s+(.+)$", line)
        if heading:
            level, title = len(heading[1]), heading[2]
            slug = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-") or "section"
            if any(s[0] == slug for s in sections):
                slug += "-" + str(i)
            if level == 2:
                sections.append((slug, title))
            out.append(f'<h{level} id="{slug}">{inline(title, source)}</h{level}>')
            i += 1
            continue
        if line.startswith("|") and i + 1 < len(lines) and re.fullmatch(r"[| :\-]+", lines[i + 1].strip()):
            cells = lambda row: [inline(c.strip(), source) for c in row.strip().strip("|").split("|")]
            out.append('<div class="table-wrap"><table><thead><tr>' + "".join("<th>" + c + "</th>" for c in cells(line)) + "</tr></thead><tbody>")
            i += 2
            while i < len(lines) and lines[i].strip().startswith("|"):
                out.append("<tr>" + "".join("<td>" + c + "</td>" for c in cells(lines[i])) + "</tr>")
                i += 1
            out.append("</tbody></table></div>")
            continue
        if re.match(r"^-\s+", line):
            out.append("<ul>")
            while i < len(lines) and re.match(r"^-\s+", lines[i].strip()):
                out.append("<li>" + inline(lines[i].strip()[2:], source) + "</li>")
                i += 1
            out.append("</ul>")
            continue
        paragraph = [line]
        i += 1
        while i < len(lines) and lines[i].strip() and not re.match(r"^(#|```|\||-\s)", lines[i].strip()):
            paragraph.append(lines[i].strip())
            i += 1
        out.append("<p>" + inline(" ".join(paragraph), source) + "</p>")
    return "\n".join(out), sections


def render(name):
    source = f"docs/{name}.md"
    content, sections = markdown((ROOT / source).read_text(encoding="utf-8"), source)
    nav = "".join(f'<a href="{key}.html"' + (' aria-current="page"' if key == name else "") +
                  f'>{html.escape(label)}</a>' for key, label in PAGES.items())
    toc = "".join(f'<a href="#{slug}">{html.escape(title)}</a>' for slug, title in sections)
    return f'''<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{html.escape(PAGES[name])} · Gana</title><link rel="stylesheet" href="guide.css"></head>
<body><header><a class="brand" href="guide.html">Gana</a><nav aria-label="Project"><a href="guide.html">Documentation</a><a href="progress.html">Progress</a><a href="{REPO}">GitHub</a></nav></header>
<div class="layout"><aside><span class="eyebrow">Documentation</span><nav aria-label="Documentation">{nav}</nav></aside>
<main>{content}</main><aside class="toc"><span class="eyebrow">On this page</span><nav aria-label="Sections">{toc}</nav></aside></div>
<footer>Gana · Open-source game engine</footer></body></html>
'''


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    for name in PAGES:
        path = SITE / (name + ".html")
        content = render(name)
        if args.check:
            if not path.exists() or path.read_text(encoding="utf-8") != content:
                raise SystemExit(f"{path.name} is stale; run python tools/build_guide.py")
        else:
            path.write_text(content, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
