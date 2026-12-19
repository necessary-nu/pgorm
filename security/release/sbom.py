"""Write or check the CycloneDX software bills of materials a release publishes.

    python3 security/release/sbom.py write <dir> [--schema]
    python3 security/release/sbom.py check [--schema]

`write` writes one CycloneDX 1.6 JSON document for each thing a release
distributes: the Rust crates, the Python wheels and the npm packages. `check`
generates them and holds them to the same invariants without writing.
`--schema` also validates each against CycloneDX 1.6's JSON schema, which
needs cyclonedx-python-lib; the workflow runs it as

    uv run --no-project --with 'cyclonedx-python-lib[json-validation]' \\
        python security/release/sbom.py write target/sbom --schema

Everything else is Python's standard library and Cargo. The documents read
the committed lockfiles of pgorm-python and pgorm-napi, and the root
workspace's lockfile as Cargo resolves it (it is not committed), so one commit
and one resolution write the same bytes.
"""

# [spec:pgorm:req:security.sbom]

import argparse
import hashlib
import json
import os
import subprocess
import sys
import tomllib
import uuid
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[2]
SPEC_VERSION = "1.6"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
REPOSITORY = "https://github.com/necessary-nu/pgorm"
PYTHON_NOTICES = ROOT / "pgorm-python/python/pgorm/DEPENDENCIES.json"
NAPI_NOTICES = ROOT / "pgorm-napi/notices/DEPENDENCIES.json"

# pgorm-python/support.json names a release candidate by platform alone,
# where pgorm-napi's names each platform's Rust target.
PYTHON_PLATFORMS = {
    "macos-arm64": "aarch64-apple-darwin",
    "linux-x86_64": "x86_64-unknown-linux-gnu",
}


class Refusal(Exception):
    pass


@dataclass(frozen=True)
class Target:
    """The Cargo graph one thing a release distributes is built from."""

    manifest: Path
    locked: bool
    features: tuple[str, ...]
    platforms: tuple[str, ...]


def read_json(path):
    return json.loads(path.read_text())


def read_toml(path):
    return tomllib.loads(path.read_text())


def git(*arguments):
    return subprocess.check_output(
        ["git", "-C", str(ROOT), *arguments], text=True
    ).strip()


def commit_time(commit):
    epoch = os.environ.get("SOURCE_DATE_EPOCH") or git(
        "log", "-1", "--format=%ct", commit
    )
    return datetime.fromtimestamp(int(epoch), UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def cargo_metadata(target):
    command = [
        "cargo",
        "metadata",
        "--format-version",
        "1",
        "--manifest-path",
        str(target.manifest),
        *target.features,
    ]
    if target.locked:
        command.append("--locked")
    for platform in target.platforms:
        command += ["--filter-platform", platform]
    return json.loads(subprocess.check_output(command, text=True))


def checksums(lockfile):
    return {
        (package["name"], package["version"], package.get("source")): package[
            "checksum"
        ]
        for package in read_toml(lockfile).get("package", [])
        if "checksum" in package
    }


def clarified_licenses():
    """deny.toml's `[[licenses.clarify]]` expressions, by crate."""
    result = {}
    for entry in read_toml(ROOT / "deny.toml").get("licenses", {}).get("clarify", []):
        name, _, version = entry["crate"].partition("@")
        result[(name, version or None)] = entry["expression"]
    return result


def notice_licenses():
    """The licenses the bindings' notices record, by name and version."""
    result = {}
    for path in (PYTHON_NOTICES, NAPI_NOTICES):
        for package in read_json(path)["packages"]:
            result.setdefault((package["name"], package["version"]), package["license"])
    return result


def license_of(package, clarified, notices):
    key = (package["name"], package["version"])
    license = (
        package["license"]
        or clarified.get(key)
        or clarified.get((package["name"], None))
        or notices.get(key)
    )
    if not license:
        raise Refusal(f"no license evidence for {package['name']} {package['version']}")
    return license


def vcs_purl(name, version, vcs_url):
    return f"pkg:cargo/{name}@{version}?vcs_url={quote(vcs_url, safe='/:')}"


def identity(package, commit):
    """The package URL of a Cargo package, and its source as the document records it."""
    name, version, source = package["name"], package["version"], package["source"]
    if source == CRATES_IO:
        return f"pkg:cargo/{name}@{version}", source
    if source and source.startswith("git+"):
        url, _, revision = source.partition("#")
        url = url.split("?", 1)[0]
        if not revision:
            raise Refusal(
                f"{name} {version} resolves from git without a commit: {source}"
            )
        return vcs_purl(name, version, f"{url}@{revision}"), f"{url}#{revision}"
    if source is None:
        manifest = Path(package["manifest_path"]).resolve()
        if not manifest.is_relative_to(ROOT):
            raise Refusal(f"{name} {version} is a path dependency outside the checkout")
        return vcs_purl(
            name, version, f"git+{REPOSITORY}.git@{commit}"
        ), "pgorm workspace"
    raise Refusal(f"{name} {version} comes from an unknown source: {source}")


def component(package, commit, lock, clarified, notices):
    purl, source = identity(package, commit)
    entry = {
        "type": "library",
        "bom-ref": purl,
        "name": package["name"],
        "version": package["version"],
        "licenses": [{"expression": license_of(package, clarified, notices)}],
        "purl": purl,
    }
    if package["description"]:
        entry["description"] = " ".join(package["description"].split())
    checksum = lock.get((package["name"], package["version"], package["source"]))
    if checksum:
        entry["hashes"] = [{"alg": "SHA-256", "content": checksum}]
    if package["repository"]:
        entry["externalReferences"] = [{"type": "vcs", "url": package["repository"]}]
    entry["properties"] = [{"name": "pgorm:cargo:source", "value": source}]
    return entry


def shipped_graph(metadata, roots):
    """Every package reachable from `roots` through normal and build dependencies."""
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    edges, pending, seen = {}, list(roots), set(roots)
    while pending:
        current = pending.pop()
        edges[current] = set()
        for dep in nodes[current]["deps"]:
            if not any(kind["kind"] in (None, "build") for kind in dep["dep_kinds"]):
                continue
            edges[current].add(dep["pkg"])
            if dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                pending.append(dep["pkg"])
    return edges


def cargo_part(target, roots_of, commit, clarified, notices):
    """A target's components and dependency edges, its roots' bom-refs, the
    version each root declares, and its lockfile's digest."""
    metadata = cargo_metadata(target)
    packages = {package["id"]: package for package in metadata["packages"]}
    roots = roots_of(metadata, packages)
    versions = {packages[root]["name"]: packages[root]["version"] for root in roots}
    lockfile = target.manifest.parent / "Cargo.lock"
    lock = checksums(lockfile)
    edges = shipped_graph(metadata, roots)
    refs = {}
    components = []
    for package_id in edges:
        entry = component(packages[package_id], commit, lock, clarified, notices)
        if entry["bom-ref"] in refs.values():
            raise Refusal(f"two packages resolve to {entry['bom-ref']}")
        refs[package_id] = entry["bom-ref"]
        components.append(entry)
    dependencies = [
        {"ref": refs[package_id], "dependsOn": sorted(refs[dep] for dep in deps)}
        for package_id, deps in edges.items()
    ]
    lock_digest = hashlib.sha256(lockfile.read_bytes()).hexdigest()
    root_refs = [refs[root] for root in roots]
    return components, dependencies, root_refs, versions, lock_digest


def member_named(name):
    def roots(metadata, packages):
        members = [
            package_id
            for package_id in metadata["workspace_members"]
            if packages[package_id]["name"] == name
        ]
        if len(members) != 1:
            raise Refusal(f"the workspace has no single {name} member")
        return members

    return roots


def publishable(metadata, packages):
    return sorted(
        package_id
        for package_id in metadata["workspace_members"]
        if packages[package_id]["publish"] != []
    )


def same_version(versions):
    distinct = sorted(set(versions.values()))
    if len(distinct) != 1:
        described = ", ".join(
            f"{name} {version}" for name, version in sorted(versions.items())
        )
        raise Refusal(f"the release's versions disagree: {described}")
    return distinct[0]


def subject(bom_ref, name, version, license, description, purl=None):
    entry = {"type": "library", "bom-ref": bom_ref, "name": name, "version": version}
    entry["description"] = description
    entry["licenses"] = [{"expression": license}]
    if purl:
        entry["purl"] = purl
    entry["externalReferences"] = [{"type": "vcs", "url": REPOSITORY}]
    return entry


def npm_purl(name, version):
    scope, _, base = name.partition("/")
    return (
        f"pkg:npm/{quote(scope)}/{base}@{version}"
        if base
        else f"pkg:npm/{name}@{version}"
    )


def document(main, components, dependencies, properties, commit):
    bom = {
        "bomFormat": "CycloneDX",
        "specVersion": SPEC_VERSION,
        "version": 1,
        "metadata": {
            "timestamp": commit_time(commit),
            "tools": {
                "components": [
                    {
                        "type": "application",
                        "name": "pgorm security/release/sbom.py",
                        "externalReferences": [{"type": "vcs", "url": REPOSITORY}],
                    }
                ]
            },
            "component": main,
            "properties": [
                {"name": name, "value": value}
                for name, value in [("pgorm:commit", commit), *properties]
            ],
        },
        "components": sorted(components, key=lambda entry: entry["bom-ref"]),
        "dependencies": sorted(dependencies, key=lambda entry: entry["ref"]),
    }
    content = json.dumps(bom, sort_keys=True).encode()
    serial = uuid.uuid5(
        uuid.NAMESPACE_URL, f"{REPOSITORY}/sbom/{hashlib.sha256(content).hexdigest()}"
    )
    return {
        "bomFormat": bom.pop("bomFormat"),
        "specVersion": bom.pop("specVersion"),
        "serialNumber": serial.urn,
        **bom,
    }


def crates(commit, clarified, notices):
    target = Target(ROOT / "Cargo.toml", False, ("--all-features",), ())
    components, dependencies, roots_refs, versions, lock = cargo_part(
        target, publishable, commit, clarified, notices
    )
    version = same_version(versions)
    license = read_toml(ROOT / "Cargo.toml")["package"]["license"]
    main = subject(
        "pgorm-rust-crates",
        "pgorm Rust crates",
        version,
        license,
        "The crates of pgorm's root workspace that do not set publish = false, "
        "with every feature, for every platform.",
    )
    dependencies.append({"ref": main["bom-ref"], "dependsOn": sorted(roots_refs)})
    properties = [
        ("pgorm:cargo-lock-sha256", lock),
        (
            "pgorm:scope",
            "normal and build dependencies of the published crates, every feature, every platform; the root lockfile is resolved when the release is cut",
        ),
    ]
    return (
        "pgorm-crates",
        version,
        document(main, components, dependencies, properties, commit),
    )


def python_wheels(commit, clarified, notices):
    pyproject = read_toml(ROOT / "pgorm-python/pyproject.toml")
    if pyproject["project"].get("dependencies"):
        raise Refusal(
            "the wheel declares Python dependencies, which this document does not record"
        )
    support = read_json(ROOT / "pgorm-python/support.json")
    unknown = [
        name for name in support["release_candidates"] if name not in PYTHON_PLATFORMS
    ]
    if unknown:
        raise Refusal(f"no Rust target known for the wheel platforms {unknown}")
    platforms = tuple(PYTHON_PLATFORMS[name] for name in support["release_candidates"])
    features = tuple(pyproject["tool"]["maturin"].get("features", ()))
    target = Target(
        ROOT / "pgorm-python/Cargo.toml",
        True,
        ("--features", ",".join(features)) if features else (),
        platforms,
    )
    components, dependencies, roots_refs, versions, lock = cargo_part(
        target, member_named(support["rust_crate"]), commit, clarified, notices
    )
    version = same_version(versions)
    distribution = pyproject["project"]["name"]
    purl = f"pkg:pypi/{distribution}@{version}"
    main = subject(
        purl,
        distribution,
        version,
        pyproject["project"]["license"],
        f"The {distribution} wheels for {', '.join(support['release_candidates'])}, "
        f"CPython {', '.join(support['python_versions'])}.",
        purl,
    )
    dependencies.append({"ref": purl, "dependsOn": sorted(roots_refs)})
    properties = [
        ("pgorm:cargo-lock-sha256", lock),
        ("pgorm:features", ",".join(features)),
        ("pgorm:platforms", ",".join(platforms)),
        (
            "pgorm:scope",
            "normal and build dependencies of the native module, for the release candidates' targets",
        ),
    ]
    return (
        "pgorm-python",
        version,
        document(main, components, dependencies, properties, commit),
    )


def npm_packages(commit, clarified, notices):
    package_json = read_json(ROOT / "pgorm-napi/package.json")
    for field in ("dependencies", "peerDependencies", "bundleDependencies"):
        if package_json.get(field):
            raise Refusal(
                f"the npm package declares {field}, which this document does not record"
            )
    support = read_json(ROOT / "pgorm-napi/support.json")
    releases = [entry for entry in support["platforms"] if entry["release"]]
    platforms = tuple(entry["rust_target"] for entry in releases)
    target = Target(ROOT / "pgorm-napi/Cargo.toml", True, (), platforms)
    components, dependencies, roots_refs, versions, lock = cargo_part(
        target, member_named(support["rust_crate"]), commit, clarified, notices
    )
    version = same_version({**versions, "package.json": package_json["version"]})
    name = support["npm_package"]
    if package_json["name"] != name:
        raise Refusal(f"package.json names {package_json['name']}, support.json {name}")
    license = package_json["license"]
    purl = npm_purl(name, version)
    platform_refs = []
    for entry in releases:
        platform_purl = npm_purl(entry["package"], version)
        platform_refs.append(platform_purl)
        components.append(
            {
                "type": "library",
                "bom-ref": platform_purl,
                "name": entry["package"],
                "version": version,
                "description": f"The native addon of {name} for {entry['platform']}.",
                "licenses": [{"expression": license}],
                "purl": platform_purl,
            }
        )
        dependencies.append({"ref": platform_purl, "dependsOn": sorted(roots_refs)})
    main = subject(
        purl,
        name,
        version,
        license,
        f"The {name} npm package and its platform packages for "
        f"{', '.join(entry['platform'] for entry in releases)}.",
        purl,
    )
    dependencies.append({"ref": purl, "dependsOn": sorted(platform_refs)})
    properties = [
        ("pgorm:cargo-lock-sha256", lock),
        ("pgorm:features", "default"),
        ("pgorm:platforms", ",".join(platforms)),
        (
            "pgorm:scope",
            "normal and build dependencies of the addon, for the release platforms' targets",
        ),
    ]
    return (
        "pgorm-npm",
        version,
        document(main, components, dependencies, properties, commit),
    )


def generate():
    """Each document as `(file name, document)`."""
    commit = git("rev-parse", "HEAD")
    clarified, notices = clarified_licenses(), notice_licenses()
    built = [
        make(commit, clarified, notices)
        for make in (crates, python_wheels, npm_packages)
    ]
    same_version({stem: version for stem, version, _ in built})
    return [(f"{stem}-{version}.cdx.json", bom) for stem, version, bom in built]


def render(bom):
    return json.dumps(bom, indent=2, ensure_ascii=False) + "\n"


def invariants(name, bom):
    """Refuse a document whose references or contents do not hold together."""
    text = render(bom)
    if str(ROOT) in text or quote(str(ROOT)) in text:
        raise Refusal(f"{name} names the checkout's path")
    refs = [entry["bom-ref"] for entry in bom["components"]]
    main = bom["metadata"]["component"]["bom-ref"]
    if len(set(refs)) != len(refs) or main in refs:
        raise Refusal(f"{name} repeats a bom-ref")
    known = {main, *refs}
    described = {entry["ref"] for entry in bom["dependencies"]}
    if described != known:
        raise Refusal(f"{name} gives no dependencies for {sorted(known - described)}")
    for entry in bom["dependencies"]:
        missing = set(entry["dependsOn"]) - known
        if missing:
            raise Refusal(
                f"{name}: {entry['ref']} depends on unknown {sorted(missing)}"
            )
    reached, pending = {main}, [main]
    edges = {entry["ref"]: entry["dependsOn"] for entry in bom["dependencies"]}
    while pending:
        for ref in edges[pending.pop()]:
            if ref not in reached:
                reached.add(ref)
                pending.append(ref)
    if reached != known:
        raise Refusal(
            f"{name} holds components its subject does not reach: {sorted(known - reached)}"
        )
    for entry in bom["components"]:
        if (
            not entry.get("purl")
            or not entry.get("version")
            or not entry.get("licenses")
        ):
            raise Refusal(
                f"{name}: {entry['bom-ref']} lacks a purl, a version or a license"
            )


def validate_schema(name, bom):
    try:
        from cyclonedx.schema import SchemaVersion
        from cyclonedx.validation.json import JsonStrictValidator
    except ImportError as error:
        raise Refusal(
            "--schema needs cyclonedx-python-lib: run under "
            "uv run --no-project --with 'cyclonedx-python-lib[json-validation]'"
        ) from error
    errors = JsonStrictValidator(SchemaVersion.V1_6).validate_str(render(bom))
    if errors is not None:
        raise Refusal(
            f"{name} does not validate against CycloneDX {SPEC_VERSION}: {errors}"
        )


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    commands = parser.add_subparsers(dest="command", required=True)
    write = commands.add_parser("write", help="write the documents into a directory")
    write.add_argument("directory", type=Path)
    write.add_argument(
        "--schema", action="store_true", help="validate against CycloneDX's schema"
    )
    check = commands.add_parser(
        "check", help="generate and check the documents without writing"
    )
    check.add_argument(
        "--schema", action="store_true", help="validate against CycloneDX's schema"
    )
    options = parser.parse_args()
    try:
        documents = generate()
        for name, bom in documents:
            invariants(name, bom)
            if options.schema:
                validate_schema(name, bom)
    except Refusal as refusal:
        sys.exit(f"sbom: {refusal}")
    if options.command == "write":
        options.directory.mkdir(parents=True, exist_ok=True)
        for name, bom in documents:
            (options.directory / name).write_text(render(bom))
            print(f"{options.directory / name}: {len(bom['components'])} components")
    else:
        for name, bom in documents:
            print(f"{name}: {len(bom['components'])} components")


if __name__ == "__main__":
    main()
