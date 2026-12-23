#!/usr/bin/env python3
"""Compare Bromine's Markdown rendering with GitHub's, README by README.

    ./scripts/markdown-parity.py <cache-dir> owner/repo [owner/repo ...]
    ./scripts/markdown-parity.py <cache-dir> path/to/file.md [...]

A repository's README and the HTML GitHub renders for it are downloaded once
with `gh` and kept in the cache directory. A local file is sent to GitHub's
Markdown API instead, so only pass files whose content may leave this machine.

Both renderings are reduced to the same outline (blocks, nesting, alignment,
inline styles, image sizes) and diffed. The HTML side is reduced here rather
than in Rust on purpose: two implementations that agree are evidence, one
compared with itself is not.
"""

import difflib
import re
import subprocess
import sys
from html.parser import HTMLParser
from multiprocessing.pool import ThreadPool
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent
VOID = {"br", "hr", "img", "input", "source", "wbr", "col"}
BLOCK = {
    "address", "article", "blockquote", "center", "dd", "details", "div", "dl",
    "dt", "figcaption", "figure", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "li",
    "ol", "p", "pre", "section", "summary", "table", "ul",
}  # fmt: skip
STYLES = [
    ("b", {"b", "strong"}),
    ("i", {"i", "em", "cite", "var", "dfn"}),
    ("code", {"code", "tt", "samp"}),
    ("kbd", {"kbd"}),
    ("del", {"s", "strike", "del"}),
    ("ins", {"ins"}),
    ("mark", {"mark"}),
    ("sup", {"sup"}),
    ("sub", {"sub"}),
]


class Node:
    def __init__(self, tag, attrs=()):
        self.tag, self.attrs, self.children = tag, dict(attrs), []

    def has_class(self, name):
        return name in (self.attrs.get("class") or "").split()


class Tree(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.root = Node("body")
        self.stack = [self.root]

    def handle_starttag(self, tag, attrs):
        node = Node(tag, attrs)
        self.stack[-1].children.append(node)
        if tag not in VOID:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        for index in range(len(self.stack) - 1, 0, -1):
            if self.stack[index].tag == tag:
                del self.stack[index:]
                return

    def handle_data(self, data):
        self.stack[-1].children.append(data)


def text_of(node):
    if isinstance(node, str):
        return node
    if node.tag == "br":
        return "\n"
    return "".join(text_of(child) for child in node.children)


def alignment(value):
    value = (value or "").strip().lower()
    return {"middle": "center"}.get(value, value) if value in (
        "left", "center", "middle", "right") else None  # fmt: skip


def bracket(align):
    return f"[{align}]" if align in ("center", "right") else ""


def length(value):
    match = re.match(r"\s*(\d+(?:\.\d+)?)\s*(%?)", value or "")
    if not match or float(match[1]) == 0:
        return "auto"
    return f"{float(match[1]):g}{match[2]}"


class Outline:
    def __init__(self):
        self.lines = []

    def emit(self, depth, text):
        self.lines.append("  " * depth + text.rstrip())

    # Inline content is collected as (style, text) pairs and `None` for a break.
    def flush(self, run, depth, context):
        out, space = [], True
        for item in run:
            if item is None:
                if out and out[-1] is not None and out[-1][1] == " ":
                    out.pop()
                elif out and out[-1] is not None and out[-1][1].endswith(" "):
                    out[-1] = (out[-1][0], out[-1][1][:-1])
                out.append(None)
                space = True
                continue
            style, text, image = item
            if image:
                out.append((style, text))
                if not text.endswith((" left>", " right>")):
                    space = False
                continue
            for piece in re.findall(r"[ \t\r\n]+|[^ \t\r\n]+", text):
                if piece.isspace() and piece != "\u00a0" and piece.strip(" \t\r\n") == "":
                    if not space:
                        out.append((style, " "))
                    space = True
                else:
                    out.append((style, piece))
                    space = False
        run.clear()
        floats = []
        while out and out[-1] and out[-1][1].endswith((" left>", " right>")):
            floats.insert(0, out.pop())
        if out and out[-1] is not None and out[-1][1] == " ":
            out.pop()
        out += floats
        if not out:
            return
        text, current = "", ""
        for item in out:
            if item is None:
                text += "\u23ce"
                continue
            if item[0] != current:
                current = item[0]
                text += "{" + current + "}"
            text += item[1]
        kind = f"H{context['heading']}" if context["heading"] else "P"
        self.emit(depth, f"{kind}{bracket(context['align'])} {text}")

    def style(self, context):
        parts = [name for name, tags in STYLES if tags & context["tags"]]
        if context["link"] is not None:
            href = unquote(context["link"])
            absolute = "://" in href or href.startswith("mailto:")
            parts.append(f"link={href.rstrip('/')}" if absolute else "link")
        return ",".join(parts)

    def walk(self, children, depth, context, run):
        for child in children:
            if isinstance(child, str):
                run.append((self.style(context), child, False))
                continue
            tag, attrs = child.tag, child.attrs
            if tag in ("svg", "video", "source", "clipboard-copy", "button"):
                continue
            if child.has_class("anchor") or child.has_class("sr-only"):
                continue
            if child.has_class("zeroclipboard-container"):
                continue
            if tag == "br":
                run.append(None)
            elif tag == "img":
                self.image(child, context, run)
            elif tag == "section" and "data-footnotes" in attrs:
                self.flush(run, depth, context)
                self.emit(depth, "FOOTNOTES")
                self.block(child.children, depth + 1, context)
            elif attrs.get("data-type") == "mermaid":
                # Drawn as a diagram on GitHub, shown as source here.
                target = next(c for c in self.descend(child) if "data-plain" in c.attrs)
                self.flush(run, depth, context)
                self.emit(depth, "CODE")
                for line in target.attrs["data-plain"].rstrip("\n").split("\n"):
                    self.emit(depth + 1, f"|{line}")
            elif child.has_class("markdown-alert"):
                self.flush(run, depth, context)
                kind = re.search(r"markdown-alert-(\w+)", attrs["class"].split(" ", 1)[1])
                self.emit(depth, f"ALERT {kind[1]}")
                body = [c for c in child.children if isinstance(c, str)
                        or not c.has_class("markdown-alert-title")]  # fmt: skip
                self.block(body, depth + 1, context)
            elif tag in BLOCK:
                self.flush(run, depth, context)
                self.element(child, depth, context, run)
                self.flush(run, depth, context)
            else:
                inner = dict(context, tags=context["tags"] | {tag})
                if tag == "a" and "href" in attrs:
                    # GitHub links every bare image to itself.
                    only = [c for c in child.children if not isinstance(c, str)]
                    bare = attrs.get("target") == "_blank" and [c.tag for c in only] == ["img"]
                    if not bare:
                        inner["link"] = attrs["href"]
                if tag == "q":
                    run.append((self.style(context), "\u201c", False))
                if "data-footnote-ref" in attrs:
                    # The stylesheet draws the brackets.
                    child.children = ["[", *child.children, "]"]
                self.walk(child.children, depth, inner, run)
                if tag == "q":
                    run.append((self.style(context), "\u201d", False))

    def image(self, node, context, run):
        attrs = node.attrs
        source = attrs.get("data-canonical-src") or attrs.get("src") or ""
        if not source or source.endswith("#gh-light-mode-only"):
            return
        side = (attrs.get("align") or "").lower()
        alt = (attrs.get("alt") or "").replace("\\", "\\\\").replace('"', '\\"')
        alt = alt.replace("\n", "\\n")
        height = length(attrs.get("height"))
        size = f"{length(attrs.get('width'))}x{'auto' if '%' in height else height}"
        side = f" {side}" if side in ("left", "right") else ""
        style = "" if context["link"] is None else self.style(dict(context, tags=set()))
        run.append((style, f'<image "{alt}" {size}{side}>', True))

    def block(self, children, depth, context):
        run = []
        self.walk(children, depth, context, run)
        self.flush(run, depth, context)

    def element(self, node, depth, context, run):
        tag, attrs = node.tag, node.attrs
        inner = dict(context)
        if alignment(attrs.get("align")):
            inner["align"] = alignment(attrs.get("align"))
        if re.fullmatch("h[1-6]", tag):
            inner["heading"] = tag[1]
            before = len(self.lines)
            self.block(node.children, depth, inner)
            if len(self.lines) == before:
                # An empty heading still draws the line under it.
                self.emit(depth, f"H{tag[1]}{bracket(inner['align'])}")
        elif tag == "pre":
            self.emit(depth, "CODE")
            code = text_of(node)
            for line in (code[:-1] if code.endswith("\n") else code).split("\n"):
                self.emit(depth + 1, f"|{line}")
        elif tag in ("ul", "ol"):
            self.list(node, depth, inner)
        elif tag == "blockquote":
            self.emit(depth, "QUOTE")
            self.block(node.children, depth + 1, inner)
        elif tag == "table":
            self.emit(depth, f"TABLE{bracket(inner['align'])}")
            self.rows(node, depth + 1, context, None)
        elif tag == "hr":
            self.emit(depth, "RULE")
        elif tag == "details":
            self.emit(depth, f"DETAILS {str('open' in attrs).lower()}")
            self.emit(depth + 1, "SUMMARY")
            summary = [c for c in node.children if not isinstance(c, str) and c.tag == "summary"]
            self.block(summary[0].children if summary else ["Details"], depth + 2, inner)
            rest = [c for c in node.children if c not in summary[:1]]
            self.block(rest, depth + 1, inner)
        elif tag == "dt":
            inner["tags"] = inner["tags"] | {"b", "i"}
            self.block(node.children, depth, inner)
        elif tag == "dd":
            self.emit(depth, "INDENT")
            self.block(node.children, depth + 1, inner)
        else:
            self.block(node.children, depth, inner)

    def list(self, node, depth, context):
        self.emit(depth, "LIST")
        level = context["lists"]
        inner = dict(context, lists=level + 1)
        number = int(node.attrs.get("start") or 1)
        for child in node.children:
            if isinstance(child, str):
                if child.strip():
                    self.block([child], depth + 2, inner)
                continue
            if child.tag != "li":
                self.block([child], depth + 2, inner)
                continue
            number = int(child.attrs.get("value") or number)
            if child.has_class("task-list-item"):
                box = next(c for c in self.descend(child) if c.tag == "input")
                marker = f"task {str('checked' in box.attrs).lower()}"
            elif node.tag == "ol":
                marker = number_text(number, level) + "."
            else:
                marker = f"bullet{min(level, 2)}"
            number += 1
            self.emit(depth + 1, f"ITEM {marker}")
            self.block(child.children, depth + 2, inner)

    def descend(self, node):
        for child in node.children:
            if not isinstance(child, str):
                yield child
                yield from self.descend(child)

    def rows(self, node, depth, context, align):
        for child in node.children:
            if isinstance(child, str):
                continue
            own = alignment(child.attrs.get("align")) or align
            if child.tag != "tr":
                self.rows(child, depth, context, own)
                continue
            self.emit(depth, "ROW")
            for cell in child.children:
                if isinstance(cell, str) or cell.tag not in ("td", "th"):
                    continue
                header = cell.tag == "th"
                spans = f"{cell.attrs.get('colspan') or 1}x{cell.attrs.get('rowspan') or 1}"
                self.emit(depth + 1, f"{cell.tag.upper()} {spans}")
                default = "center" if header else None
                inner = dict(
                    fresh(),
                    align=alignment(cell.attrs.get("align")) or own or default,
                    tags=context["tags"] | ({"b"} if header else set()),
                )
                self.block(cell.children, depth + 2, inner)


def number_text(number, level):
    if level == 0:
        return str(number)
    if level > 1:
        out = ""
        while number > 0:
            number, rest = divmod(number - 1, 26)
            out = chr(97 + rest) + out
        return out
    out = ""
    for value, digits in zip(
        (1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1),
        ("m", "cm", "d", "cd", "c", "xc", "l", "xl", "x", "ix", "v", "iv", "i"),
    ):
        while number >= value:
            out, number = out + digits, number - value
    return out


def fresh():
    return {"align": None, "heading": None, "tags": set(), "link": None, "lists": 0}


def github_outline(html):
    tree = Tree()
    tree.feed(html)
    outline = Outline()
    outline.block(tree.root.children, 0, fresh())
    return outline.lines


def normalize(lines):
    # GitHub re-encodes URLs; compare what they decode to.
    return [unquote(line).rstrip() for line in lines]


def run(*command, **options):
    return subprocess.run(command, capture_output=True, text=True, check=True, **options).stdout


def fetch(cache, target):
    if Path(target).is_file():
        source = Path(target)
        html = run("gh", "api", "markdown", "-f", "mode=gfm", "-F", f"text=@{source}")
        return source, html
    source = cache / f"{target.replace('/', '__')}.md"
    page = source.with_suffix(".html")
    for path, kind in ((source, "raw"), (page, "html")):
        if not path.exists():
            accept = f"Accept: application/vnd.github.{kind}"
            path.write_text(run("gh", "api", f"repos/{target}/readme", "-H", accept))
    return source, page.read_text()


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    cache = Path(sys.argv[1])
    cache.mkdir(parents=True, exist_ok=True)
    build = ["cargo", "build", "-q", "-p", "bromine-core", "--example", "markdown_outline"]
    subprocess.run(build, cwd=ROOT, check=True)
    outline = ROOT / "target/debug/examples/markdown_outline"

    def compare(target):
        source, html = fetch(cache, target)
        theirs = normalize(github_outline(html))
        ours = normalize(run(str(outline), str(source)).split("\n")[:-1])
        # Runs of equal lines are cheap to skip and slow to diff.
        if theirs == ours:
            return len(theirs), []
        diff = difflib.unified_diff(theirs, ours, "github", "bromine", lineterm="", n=0)
        return len(theirs), list(diff)[2:]

    total = 0
    targets = sys.argv[2:]
    with ThreadPool(4) as pool:
        for target, (lines, diff) in zip(targets, pool.imap(compare, targets)):
            changed = sum(line[0] in "+-" for line in diff)
            total += changed
            print(f"{changed:6} of {lines:6} lines differ  {target}", flush=True)
            for line in diff:
                print(f"    {line}")
    sys.exit(1 if total else 0)


if __name__ == "__main__":
    main()
