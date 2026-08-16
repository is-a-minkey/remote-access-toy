#!/usr/bin/env python3
"""Merge this repo's Android staging fragments into a generated Tauri project."""

from __future__ import annotations

import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ANDROID_NS = "http://schemas.android.com/apk/res/android"
ET.register_namespace("android", ANDROID_NS)


def android_attr(name: str) -> str:
    return f"{{{ANDROID_NS}}}{name}"


def add_permission(manifest: ET.Element, permission_name: str) -> None:
    for permission in manifest.findall("uses-permission"):
        if permission.get(android_attr("name")) == permission_name:
            return
    node = ET.Element("uses-permission")
    node.set(android_attr("name"), permission_name)
    insert_at = 0
    while insert_at < len(manifest) and manifest[insert_at].tag == "uses-permission":
        insert_at += 1
    manifest.insert(insert_at, node)


def add_service(application: ET.Element, service: ET.Element) -> None:
    service_name = service.get(android_attr("name"))
    if not service_name:
        raise ValueError("staged service is missing android:name")
    for existing in application.findall("service"):
        if existing.get(android_attr("name")) == service_name:
            application.remove(existing)
            break
    application.append(service)


def merge_manifest(base_dir: Path, staging_dir: Path) -> None:
    manifest_path = base_dir / "AndroidManifest.xml"
    tree = ET.parse(manifest_path)
    manifest = tree.getroot()
    application = manifest.find("application")
    if application is None:
        raise ValueError(f"{manifest_path} has no <application> element")

    fragment_text = (staging_dir / "AndroidManifest-additions.xml").read_text()
    # The staging file is documentation-heavy and includes prose comments. Strip
    # comments before parsing so explanatory text cannot make XML parsing fail.
    fragment_text = re.sub(r"<!--.*?-->", "", fragment_text, flags=re.DOTALL)
    fragment = ET.fromstring(f"<manifest xmlns:android='{ANDROID_NS}'>\n{fragment_text}\n</manifest>")

    for permission in fragment.findall("uses-permission"):
        name = permission.get(android_attr("name"))
        if name:
            add_permission(manifest, name)

    fragment_application = fragment.find("application")
    if fragment_application is not None:
        for service in fragment_application.findall("service"):
            add_service(application, service)

    ET.indent(tree, space="    ")
    tree.write(manifest_path, encoding="utf-8", xml_declaration=True)


def merge_strings(base_dir: Path, staging_dir: Path) -> None:
    strings_path = base_dir / "res" / "values" / "strings.xml"
    tree = ET.parse(strings_path)
    resources = tree.getroot()
    staged_tree = ET.parse(staging_dir / "strings-additions.xml")

    existing_names = {node.get("name") for node in resources.findall("string")}
    for staged in staged_tree.getroot().findall("string"):
        name = staged.get("name")
        if name in existing_names:
            for existing in resources.findall("string"):
                if existing.get("name") == name:
                    resources.remove(existing)
                    break
        resources.append(staged)

    ET.indent(tree, space="    ")
    tree.write(strings_path, encoding="utf-8", xml_declaration=True)


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: merge-android-staging.py <gen/android/app/src/main>", file=sys.stderr)
        return 2
    base_dir = Path(sys.argv[1]).resolve()
    repo_root = Path(__file__).resolve().parents[1]
    staging_dir = repo_root / "android-staging"
    merge_manifest(base_dir, staging_dir)
    merge_strings(base_dir, staging_dir)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
