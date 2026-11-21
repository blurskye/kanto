#!/usr/bin/env python3
"""Verify relocated package paths resolve for workspace and tooling builds.

Structural source check only: manifests, path dependencies, Dioxus/Tailwind and
asset inputs, and relative Rust includes. Never compiles, generates CSS or starts
a runtime. Run from the workspace root or via scripts/check-foundations.sh.
"""
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INCLUDE = re.compile(r'\b(?:include_str|include_bytes|include)!\s*\(\s*"([^"$]+)"')
DEPENDENCY_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")


def load(path):
    with path.open("rb") as stream:
        return tomllib.load(stream)


def path_entries(section):
    for name, value in section.items():
        if isinstance(value, dict) and "path" in value:
            yield name, value["path"]


def check_manifest(root, manifest, errors, counts):
    package = load(manifest)
    base = manifest.parent
    counts["manifests"] += 1
    build = package.get("package", {}).get("build")
    if build:
        if (base / build).is_file():
            counts["build_scripts"] += 1
        else:
            errors.append(f"{manifest.relative_to(root)}: build script {build} does not resolve")
    tables = [package.get(name, {}) for name in DEPENDENCY_TABLES]
    for target in package.get("target", {}).values():
        tables.extend(target.get(name, {}) for name in DEPENDENCY_TABLES)
    for table in tables:
        for name, path in path_entries(table):
            if (base / path / "Cargo.toml").is_file():
                counts["path_dependencies"] += 1
            else:
                errors.append(f"{manifest.relative_to(root)}: dependency {name} path {path} has no Cargo.toml")


def check_dioxus(root, config, errors, counts):
    base = config.parent
    document = load(config)
    application = document.get("application", {})
    counts["dioxus_configs"] += 1
    input_path = application.get("tailwind_input")
    if input_path:
        if (base / input_path).is_file():
            counts["tailwind_inputs"] += 1
        else:
            errors.append(f"{config.relative_to(root)}: tailwind_input {input_path} does not resolve")
    output_path = application.get("tailwind_output")
    if output_path and not (base / output_path).parent.is_dir():
        errors.append(f"{config.relative_to(root)}: tailwind_output {output_path} directory does not exist")
    for key in ("android_manifest", "android_main_activity"):
        value = application.get(key)
        if value and not (base / value).is_file():
            errors.append(f"{config.relative_to(root)}: {key} {value} does not resolve")
    icons = document.get("android", {}).get("icon", []) + document.get("bundle", {}).get("icon", [])
    for icon in icons:
        if not (base / icon).is_file():
            errors.append(f"{config.relative_to(root)}: android icon {icon} does not resolve")


def check_includes(root, directory, errors, counts):
    for source in sorted(directory.rglob("*.rs")):
        for match in INCLUDE.finditer(source.read_text(errors="replace")):
            value = match.group(1)
            if value.startswith("/"):
                continue
            counts["include_inputs"] += 1
            if not (source.parent / value).is_file():
                errors.append(f"{source.relative_to(root)}: include input {value} does not resolve")


def check(root):
    """Return every structural path failure below `root`; empty means coherent."""
    errors = []
    counts = {"manifests": 0, "build_scripts": 0, "path_dependencies": 0,
              "dioxus_configs": 0, "tailwind_inputs": 0, "include_inputs": 0}
    workspace = load(root / "Cargo.toml")["workspace"]
    for name, path in path_entries(workspace.get("dependencies", {})):
        if (root / path / "Cargo.toml").is_file():
            counts["path_dependencies"] += 1
        else:
            errors.append(f"Cargo.toml: workspace dependency {name} path {path} has no Cargo.toml")
    members = []
    for member in workspace["members"]:
        manifest = root / member / "Cargo.toml"
        if not manifest.is_file():
            errors.append(f"Cargo.toml: workspace member {member} has no Cargo.toml")
            continue
        members.append(manifest)
    for manifest in members:
        check_manifest(root, manifest, errors, counts)
        check_includes(root, manifest.parent, errors, counts)
        for config in sorted(manifest.parent.rglob("Dioxus.toml")):
            check_dioxus(root, config, errors, counts)
    return errors, counts


def main():
    errors, counts = check(ROOT)
    for error in errors:
        print(error, file=sys.stderr)
    if errors:
        print(f"Package layout check FAILED with {len(errors)} unresolved path(s).", file=sys.stderr)
        return 1
    summary = ", ".join(f"{value} {key}" for key, value in counts.items())
    print(f"Package layout resolves: {summary}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
