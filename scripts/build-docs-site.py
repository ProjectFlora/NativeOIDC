#!/usr/bin/env python3
"""Assemble the API reference site that GitHub Pages serves (Issue #507).

Usage:
  build-docs-site.py --commit SHA [--input DIR] [--output DIR] [--repo-root DIR]

The Docs workflow (.github/workflows/docs.yml, docs/api-references.md) builds
each reference with its own generator and stages it under <input>/<id>/. This
script checks the staged references, copies them into <output>/, and writes the
landing page. A reference whose start page is not its own index.html gets a
redirect there, so that every /<id>/ URL works.

Each reference lists pages that must exist. A generator can succeed and still
leave out a whole part of the API (Dokka hides generated sources by default,
for example), so the list names one page of every part. A missing or empty
page fails the build before the output directory is touched.

Standard library only, so it runs on every CI host and locally.
"""
import argparse
import html
import os
import re
import shutil
import sys
import tomllib
from typing import NamedTuple

REPOSITORY_URL = "https://github.com/ProjectFlora/NativeOIDC"
# Written into every site, and required before an existing output directory is
# replaced.
MARKER = ".native-oidc-docs-site"


class Reference(NamedTuple):
    """One generated reference, staged and published under `id`/."""
    id: str
    title: str
    description: str
    start: str
    required: tuple


REFERENCES = (
    Reference(
        "rust", "Rust",
        "The shared core, the UniFFI types, and the Windows module (rustdoc, built for Windows)",
        "native_oidc/index.html",
        ("native_oidc/ffi/index.html", "native_oidc/windows/index.html"),
    ),
    Reference(
        "swift", "Swift",
        "The iOS, iPadOS, and macOS package (DocC)",
        "documentation/nativeoidc/index.html",
        # The DocC pages render from the JSON under data/. The adapters exist
        # on one platform each, and the session comes from the UniFFI bindings.
        ("data/documentation/nativeoidc.json",
         "documentation/nativeoidc/iosauthorizationadapter/index.html",
         "documentation/nativeoidc/macosauthorizationadapter/index.html",
         "documentation/nativeoidc/ffiauthorizationsession/index.html"),
    ),
    Reference(
        "kotlin", "Kotlin",
        "The Android library (Dokka)",
        "index.html",
        ("native-oidc-android/net.projectflora.nativeoidc/index.html",
         "native-oidc-android/uniffi.native_oidc/index.html"),
    ),
    Reference(
        "dotnet", ".NET",
        "The Windows .NET wrapper (DocFX)",
        "index.html",
        ("api/ProjectFlora.NativeOidc.html",
         "api/ProjectFlora.NativeOidc.NativeOidcWindows.html"),
    ),
)

# Hand-written references, linked at the commit the site was built from.
REPOSITORY_FILES = (
    ("docs/windows-api.md", "Windows C ABI", "The C functions, the request and response fields, and the store callbacks"),
    ("native/windows/include/native_oidc_windows.h", "Windows C header", "The declarations, for C and C++"),
)


class SiteError(Exception):
    """A problem that makes the site unpublishable."""


def check_references(input_dir):
    """Raise SiteError naming every required page that is missing or empty."""
    problems = []
    for reference in REFERENCES:
        for page in (reference.start,) + reference.required:
            path = os.path.join(input_dir, reference.id, page)
            if not os.path.isfile(path):
                problems.append(f"{reference.id}: {page} does not exist")
            elif os.path.getsize(path) == 0:
                problems.append(f"{reference.id}: {page} is empty")
    if problems:
        raise SiteError("\n".join(problems))


def read_version(repo_root):
    """Return the crate version, which every package shares."""
    with open(os.path.join(repo_root, "Cargo.toml"), "rb") as handle:
        return tomllib.load(handle)["package"]["version"]


def redirect_page(title, target):
    """Return a page that sends the browser to the relative URL `target`."""
    title, target = html.escape(title), html.escape(target)
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta http-equiv="refresh" content="0; url={target}">
  <title>{title}</title>
</head>
<body>
  <p><a href="{target}">{title}</a></p>
</body>
</html>
"""


def landing_page(version, commit):
    """Return the site's start page."""
    version = html.escape(version)

    def item(url, title, description):
        return (f'    <li>\n      <a href="{html.escape(url)}">{html.escape(title)}</a>\n'
                f"      <p>{html.escape(description)}</p>\n    </li>")

    generated = "\n".join(item(f"{ref.id}/", ref.title, ref.description) for ref in REFERENCES)
    written = "\n".join(item(f"{REPOSITORY_URL}/blob/{commit}/{path}", title, description)
                        for path, title, description in REPOSITORY_FILES)
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>NativeOIDC API references</title>
  <style>
    :root {{ color-scheme: light dark; }}
    body {{ font-family: system-ui, sans-serif; line-height: 1.5; margin: 0 auto; max-width: 46rem; padding: 2rem 1rem; }}
    ul {{ list-style: none; padding: 0; }}
    li {{ border-top: 1px solid #8888; padding: 0.75rem 0; }}
    li a {{ font-size: 1.1rem; font-weight: 600; }}
    li p {{ margin: 0.25rem 0 0; }}
    code {{ overflow-wrap: anywhere; }}
  </style>
</head>
<body>
  <h1>NativeOIDC API references</h1>
  <p>Version {version}, built from commit
    <a href="{REPOSITORY_URL}/commit/{commit}"><code>{commit}</code></a>.</p>
  <p>This site follows the <code>main</code> branch, so it can describe changes
    that are not released yet. For the documentation of one release, download
    <code>NativeOIDC-Docs-&lt;version&gt;.zip</code> from
    <a href="{REPOSITORY_URL}/releases">its GitHub Release</a>.</p>
  <h2>Generated references</h2>
  <ul>
{generated}
  </ul>
  <h2>Windows C ABI</h2>
  <ul>
{written}
  </ul>
  <p><a href="{REPOSITORY_URL}/blob/{commit}/docs/README.md">Guides and other documentation</a></p>
</body>
</html>
"""


def build_site(input_dir, output_dir, version, commit):
    """Check the references in `input_dir` and write the site to `output_dir`."""
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise SiteError(f"commit `{commit}` is not a full 40-character SHA-1")
    source, target = os.path.realpath(input_dir), os.path.realpath(output_dir)
    try:
        overlap = os.path.commonpath((source, target)) in (source, target)
    except ValueError:  # Different Windows drives.
        overlap = False
    if overlap:
        raise SiteError(f"the output directory {target} overlaps the input directory {source}")
    check_references(input_dir)
    if os.path.exists(output_dir):
        # Only a site written by this script is replaced, never another
        # directory passed by mistake.
        if os.listdir(output_dir) and not os.path.isfile(os.path.join(output_dir, MARKER)):
            raise SiteError(f"the output directory {target} exists and is not a site this script wrote")
        shutil.rmtree(output_dir)
    os.makedirs(output_dir)
    _write(os.path.join(output_dir, MARKER), "Written by scripts/build-docs-site.py\n")
    for reference in REFERENCES:
        directory = os.path.join(output_dir, reference.id)
        shutil.copytree(os.path.join(input_dir, reference.id), directory)
        if reference.start != "index.html":
            # rustdoc writes no root page. DocC writes one that renders blank
            # below a base path, so it is replaced.
            start = reference.start.removesuffix("index.html")
            _write(os.path.join(directory, "index.html"),
                   redirect_page(f"NativeOIDC {reference.title} API reference", start))
    _write(os.path.join(output_dir, "index.html"), landing_page(version, commit))


def _write(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(text)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    parser.add_argument("--commit", required=True, help="full SHA of the commit the references were built from")
    parser.add_argument("--repo-root", default=root)
    parser.add_argument("--input", help="staged references (default: target/docs-site/references)")
    parser.add_argument("--output", help="site directory to write (default: target/docs-site/site)")
    args = parser.parse_args(argv)
    staging = os.path.join(args.repo_root, "target", "docs-site")
    output = args.output or os.path.join(staging, "site")
    try:
        build_site(args.input or os.path.join(staging, "references"), output,
                   read_version(args.repo_root), args.commit)
    except SiteError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    print(f"API reference site written to {output}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
