#!/usr/bin/env python3
"""Packs the finished program for other AI apps and for the MCP registry.

  mcpb.py pack  <program> <windows|macos|linux> <out.mcpb>   one file to double-click in the Claude app
  mcpb.py list  <download address> <file.mcpb>...            prints server.json for the MCP registry
"""
import hashlib, json, pathlib, sys, zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
VERSION = next(l.split('"')[1] for l in (ROOT / "Cargo.toml").read_text().splitlines() if l.startswith("version"))
REPO = "https://github.com/qasimrazamalik-coder/seadive"
SITE = "https://qasimrazamalik-coder.github.io/seadive"
TOOLS = [
    ("screen_observe", "A picture of the screen with numbered controls"),
    ("screen_act", "Clicks, types, opens apps, uses the browser, files and the terminal, through the safety gate"),
    ("screen_ask", "Asks SeaDive's own AI about the screen"),
    ("run_task", "Hands a whole job to SeaDive"),
    ("task_status", "How far a job is"),
    ("stop", "Stops everything or one job"),
    ("speak", "Says a text out loud"),
    ("set_mode", "Do it, guide me, or practice only"),
]


def pack(program, system, out):
    name = "seadive.exe" if system == "windows" else "seadive"
    platform = {"windows": "win32", "macos": "darwin", "linux": "linux"}[system]
    manifest = {
        "manifest_version": "0.3",
        "name": "seadive",
        "display_name": "SeaDive",
        "version": VERSION,
        "description": "Eyes and hands on this computer, with a safety gate that asks you first.",
        "long_description": "Claude sees your screen, clicks, types, drives the browser and works with your files. SeaDive runs on this computer, asks you before payments, passwords and deleting, and can undo file changes. Free and open source.",
        "author": {"name": "Qasim Raza Malik", "url": "https://github.com/qasimrazamalik-coder"},
        "repository": {"type": "git", "url": REPO + ".git"},
        "homepage": SITE + "/",
        "documentation": SITE + "/mcp.html",
        "support": REPO + "/issues",
        "icon": "icon.png",
        "server": {
            "type": "binary",
            "entry_point": "server/" + name,
            "mcp_config": {"command": "${__dirname}/server/" + name, "args": ["mcp"], "env": {}},
        },
        "tools": [{"name": n, "description": d} for n, d in TOOLS],
        "keywords": ["computer-use", "desktop", "automation", "browser", "voice"],
        "license": "MIT OR Apache-2.0",
        "privacy_policies": [SITE + "/privacy.html"],
        "compatibility": {"platforms": [platform]},
    }
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.writestr("manifest.json", json.dumps(manifest, indent=2, ensure_ascii=False))
        for src, dst, mode in [(program, "server/" + name, 0o755), (ROOT / "assets/seadive-icon-512.png", "icon.png", 0o644),
                               (ROOT / "LICENSE-MIT", "LICENSE-MIT", 0o644), (ROOT / "LICENSE-APACHE", "LICENSE-APACHE", 0o644), (ROOT / "NOTICE", "NOTICE", 0o644)]:
            info = zipfile.ZipInfo(dst, (2026, 1, 1, 0, 0, 0))
            info.create_system, info.external_attr, info.compress_type = 3, (0o100000 | mode) << 16, zipfile.ZIP_DEFLATED
            z.writestr(info, pathlib.Path(src).read_bytes())


def listing(base, files):
    print(json.dumps({
        "$schema": "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json",
        "name": "io.github.qasimrazamalik-coder/seadive",
        "title": "SeaDive",
        "description": "Computer use for any AI: see the screen, click, type, browser and files, asks before risky steps.",
        "version": VERSION,
        "websiteUrl": SITE + "/",
        "repository": {"url": REPO, "source": "github"},
        "packages": [{"registryType": "mcpb", "identifier": base.rstrip("/") + "/" + pathlib.Path(f).name,
                      "fileSha256": hashlib.sha256(pathlib.Path(f).read_bytes()).hexdigest(), "transport": {"type": "stdio"}} for f in files],
    }, indent=2))


if __name__ == "__main__":
    if sys.argv[1:2] == ["pack"] and len(sys.argv) == 5:
        pack(*sys.argv[2:])
    elif sys.argv[1:2] == ["list"] and len(sys.argv) > 3:
        listing(sys.argv[2], sys.argv[3:])
    else:
        sys.exit(__doc__)
