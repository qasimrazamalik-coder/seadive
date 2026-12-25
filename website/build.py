"""Builds the SeaDive website into website/out from docs/*.md.

    pip install markdown pymdown-extensions 'pygments>=2.20' && python website/build.py
"""
import html, json, re, shutil, subprocess
from pathlib import Path

import markdown

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "website" / "out"
SITE = "https://qasimrazamalik-coder.github.io/seadive/"
REPO = "https://github.com/qasimrazamalik-coder/seadive"
VERSION = re.search(r'^version = "(.+?)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
NAV = [
    ("Start", ["install", "faq", "troubleshooting", "feedback"]),
    ("Use", ["features", "bar", "models", "voice", "vault", "google", "phone", "mcp", "commands"]),
    ("Understand", ["components", "safety", "privacy", "comparison", "limits"]),
]
SHORT = dict(install="Install", faq="FAQ", troubleshooting="Troubleshooting", feedback="Feedback", features="Features", bar="Floating bar",
             models="Models", voice="Voice", vault="Vault", google="Gmail, Calendar, Drive", phone="Android phone", mcp="MCP and API", commands="Commands",
             components="How it works", safety="Safety", privacy="Privacy", comparison="Comparison", limits="Limits and roadmap")
AUTHOR = {"@type": "Person", "name": "Qasim Raza Malik", "url": "https://github.com/qasimrazamalik-coder"}


def updated(path):
    try:
        d = subprocess.run(["git", "log", "-1", "--format=%cs", "--", str(path)], cwd=ROOT, capture_output=True, text=True).stdout.strip()
    except OSError:
        d = ""
    return d or "2026-12-22"


def read(name):
    _, head, body = (ROOT / "docs" / f"{name}.md").read_text(encoding="utf-8").split("---\n", 2)
    meta = dict(re.findall(r'^(\w+): "(.*)"$', head, re.M))
    return meta["title"], meta["description"], body.strip()


def nested(body):
    """GitHub nests at 2 or 3 spaces; this library wants 4."""
    out, fenced = [], False
    for line in body.split("\n"):
        if line.startswith("```"):
            fenced = not fenced
        out.append(line if fenced else re.sub(r"^ {2,3}(?=\S)", "    ", line))
    return "\n".join(out)


def render(body):
    h = markdown.markdown(nested(body), extensions=["tables", "attr_list", "md_in_html", "pymdownx.superfences", "toc", "sane_lists"],
                          extension_configs={"pymdownx.superfences": {"css_class": "code"}, "pymdownx.highlight": {"use_pygments": False}})
    h = re.sub(r'(href=")(?!https?:|mailto:|#)([\w-]+)\.md', r"\1\2.html", h)
    h = h.replace("../assets/", "assets/")
    h = h.replace("<table>", '<div class="table" tabindex="0"><table>').replace("</table>", "</table></div>")
    return h.replace("<img ", '<img loading="lazy" ')


def ld(*items):
    return "".join(f'<script type="application/ld+json">{json.dumps(i, ensure_ascii=False).replace("</", "<\\/")}</script>\n' for i in items)


def page(file, title, desc, main, data="", kind="article"):
    url = SITE + ("" if file == "index.html" else file)
    t, d = html.escape(title, True), html.escape(desc, True)
    top = "".join(f'<a href="{n}.html">{SHORT[n]}</a>' for n in ["install", "features", "components", "faq", "feedback"])
    foot = "".join(f"<div><h2>{g}</h2>" + "".join(f'<a href="{n}.html">{SHORT[n]}</a>' for n in ns) + "</div>" for g, ns in NAV)
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{t}</title>
<meta name="description" content="{d}">
<meta name="robots" content="index, follow, max-snippet:-1, max-image-preview:large">
<meta name="author" content="Qasim Raza Malik">
<meta name="theme-color" content="#020c19">
<link rel="canonical" href="{url}">
<link rel="icon" type="image/svg+xml" href="assets/seadive-icon.svg">
<link rel="apple-touch-icon" href="assets/seadive-icon-192.png">
<link rel="alternate" type="text/plain" title="Facts for AI assistants" href="llms.txt">
<link rel="stylesheet" href="style.css">
<meta property="og:type" content="{'website' if kind == 'website' else 'article'}">
<meta property="og:site_name" content="SeaDive">
<meta property="og:title" content="{t}">
<meta property="og:description" content="{d}">
<meta property="og:url" content="{url}">
<meta property="og:image" content="{SITE}assets/social.png">
<meta property="og:image:width" content="1280">
<meta property="og:image:height" content="640">
<meta property="og:image:alt" content="SeaDive, an open-source computer-use agent">
<meta name="twitter:card" content="summary_large_image">
{data}</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<header><a class="brand" href="./"><img src="assets/seadive-icon.svg" alt="" width="34" height="34">Sea<b>Dive</b></a><nav aria-label="Main">{top}<a class="gh" href="{REPO}">GitHub</a></nav></header>
{main}
<footer><div class="cols">{foot}<div><h2>Project</h2><a href="{REPO}">Source code</a><a href="{REPO}/releases">Downloads</a><a href="{REPO}/blob/main/CHANGELOG.md">Changelog</a><a href="{REPO}/security/policy">Security</a><a href="llms.txt">llms.txt</a></div></div>
<p>SeaDive {VERSION} beta. Free under MIT or Apache-2.0. Made by <a href="https://github.com/qasimrazamalik-coder">Qasim Raza Malik</a>. Independent, and not connected to OpenAI.</p></footer>
</body>
</html>
"""


FORM = (ROOT / "website" / "form.html").read_text(encoding="utf-8")


def main():
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    shutil.copytree(ROOT / "assets", OUT / "assets")
    shutil.copy(ROOT / "website" / "style.css", OUT)
    pages, full = [], []

    software = {
        "@context": "https://schema.org", "@type": "SoftwareApplication", "@id": SITE + "#software", "name": "SeaDive",
        "description": "A free, open-source computer-use agent: it uses your screen, browser, files and terminal to carry out tasks you type or say.",
        "url": SITE, "image": SITE + "assets/social.png", "softwareVersion": VERSION,
        "applicationCategory": "UtilitiesApplication", "operatingSystem": "Windows, macOS, Linux",
        "featureList": ["Uses any app on Windows, macOS and Linux", "Floating bar on the desktop", "Browser control by page element", "MCP server for Claude Code, Codex and Cursor", "Encrypted password and 2FA vault", "Voice in English, Urdu and more", "Undo timeline for files", "Works with local and online AI models"],
        "screenshot": [SITE + f"assets/screenshot-{n}.png" for n in ("app", "bar", "film", "connect")],
        "downloadUrl": REPO + "/releases", "installUrl": SITE + "install.html", "sameAs": [REPO],
        "license": "https://opensource.org/license/mit", "isAccessibleForFree": True,
        "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"}, "author": AUTHOR,
    }
    video = {"@context": "https://schema.org", "@type": "VideoObject", "name": "SeaDive adds up a trip budget in a spreadsheet",
             "description": "A task typed into SeaDive's floating bar: it writes the total in a real spreadsheet, saves the file and shows the job again. The AI's answers were scripted.",
             "thumbnailUrl": SITE + "assets/screenshot-bar.png", "contentUrl": SITE + "assets/demo.mp4", "uploadDate": "2026-12-25T00:00:00+05:00", "duration": "PT38S"}
    code = {"@context": "https://schema.org", "@type": "SoftwareSourceCode", "name": "SeaDive", "codeRepository": REPO,
            "programmingLanguage": "Rust", "license": "https://opensource.org/license/mit", "author": AUTHOR}

    for _, names in NAV:
        for name in names:
            title, desc, body = read(name)
            h = render(body)
            if name == "feedback":
                h = h.replace("<!--FEEDBACK-FORM-->", FORM)
            url, date = f"{SITE}{name}.html", updated(ROOT / "docs" / f"{name}.md")
            data = [
                {"@context": "https://schema.org", "@type": "BreadcrumbList", "itemListElement": [
                    {"@type": "ListItem", "position": 1, "name": "SeaDive", "item": SITE},
                    {"@type": "ListItem", "position": 2, "name": SHORT[name], "item": url}]},
            ]
            if name == "faq":
                qa = re.findall(r"^## (.+?)\n+(.+?)(?=\n## |\Z)", body, re.M | re.S)
                data.append({"@context": "https://schema.org", "@type": "FAQPage", "mainEntity": [
                    {"@type": "Question", "name": q, "acceptedAnswer": {"@type": "Answer", "text": re.sub(r'href="(?!http)', f'href="{SITE}', render(a))}}
                    for q, a in qa]})
            elif name != "feedback":
                data.append({"@context": "https://schema.org", "@type": "TechArticle", "headline": title, "description": desc, "url": url,
                             "dateModified": date, "author": AUTHOR, "image": SITE + "assets/social.png", "about": {"@id": SITE + "#software"}})
            side = "".join(f"<p>{g}</p>" + "".join(
                f'<a href="{n}.html"{" aria-current=page" if n == name else ""}>{SHORT[n]}</a>' for n in ns) for g, ns in NAV)
            m = (f'<div class="doc"><nav class="side" aria-label="Documentation"><details><summary>All pages</summary>{side}</details><div class="wide">{side}</div></nav>'
                 f'<main id="main"><article>{h}</article><p class="meta">Updated {date}. <a href="{REPO}/blob/main/docs/{name}.md">Edit this page</a> or <a href="feedback.html">tell us what is wrong</a>.</p></main></div>')
            full_title = title if "SeaDive" in title else f"{title} | SeaDive"
            (OUT / f"{name}.html").write_text(page(f"{name}.html", full_title, desc, m, ld(*data)), encoding="utf-8")
            pages.append((name, title, desc, date))
            full.append(f"\n\n---\nSource: {url}\n\n{body.replace('<!--FEEDBACK-FORM-->', '')}")

    home = (ROOT / "website" / "home.html").read_text(encoding="utf-8").replace("{VERSION}", VERSION)
    site = {"@context": "https://schema.org", "@type": "WebSite", "name": "SeaDive", "url": SITE, "inLanguage": "en"}
    (OUT / "index.html").write_text(page(
        "index.html", "SeaDive: open-source computer-use agent for Windows, Mac and Linux",
        "SeaDive is a free, open-source AI agent that uses your computer for you. Local or cloud models, voice, browser control, password vault and an MCP server.",
        home, ld(site, software, code, video), "website"), encoding="utf-8")
    (OUT / "404.html").write_text(page("404.html", "Page not found | SeaDive", "This page does not exist.",
        '<main id="main" class="lost"><h1>This page is not here</h1><p>It may have moved. <a href="/seadive/">Go to the SeaDive home page</a>.</p></main>')
        .replace("index, follow, max-snippet:-1, max-image-preview:large", "noindex")
        .replace('href="style.css"', 'href="/seadive/style.css"').replace('"assets/', '"/seadive/assets/')
        .replace('href="./"', 'href="/seadive/"'), encoding="utf-8")

    urls = [(SITE, updated(ROOT / "website"))] + [(f"{SITE}{n}.html", d) for n, _, _, d in pages]
    (OUT / "sitemap.xml").write_text('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        + "".join(f"<url><loc>{u}</loc><lastmod>{d}</lastmod></url>\n" for u, d in urls) + "</urlset>\n", encoding="utf-8")
    facts = (ROOT / "website" / "llms-intro.md").read_text(encoding="utf-8").replace("{VERSION}", VERSION)
    links = "".join(f"\n## {g}\n\n" + "".join(f"- [{t}]({SITE}{n}.html): {d}\n" for n, t, d, _ in pages if n in ns) for g, ns in NAV)
    (OUT / "llms.txt").write_text(facts + links, encoding="utf-8")
    (OUT / "llms-full.txt").write_text(facts + "".join(full), encoding="utf-8")
    (OUT / ".nojekyll").write_text("")
    print(f"{len(pages) + 1} pages in {OUT}")


main()
