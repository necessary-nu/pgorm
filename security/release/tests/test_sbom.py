"""The software bills of materials a release publishes, generated from this
checkout's Cargo graphs, held to what `security.sbom` says they record.

Run with `env PYTHONPATH=security/release python3 -m unittest discover -s
security/release/tests`. Cargo resolves the root workspace, which needs the
registry index; nothing else leaves the checkout.
"""

import hashlib
import json
import tomllib
import unittest

import sbom

ROOT = sbom.ROOT


def toml(path):
    return tomllib.loads((ROOT / path).read_text())


def names(bom):
    return {entry["name"] for entry in bom["components"]}


def subject_edges(bom):
    main = bom["metadata"]["component"]["bom-ref"]
    return next(
        entry["dependsOn"] for entry in bom["dependencies"] if entry["ref"] == main
    )


def lock_checksums(path):
    return {
        (package["name"], package["version"]): package["checksum"]
        for package in toml(path)["package"]
        if "checksum" in package
    }


def property_of(bom, name):
    return next(
        item["value"] for item in bom["metadata"]["properties"] if item["name"] == name
    )


# [spec:pgorm:req:security.sbom/test]
class GeneratedDocuments(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.documents = dict(sbom.generate())
        version = toml("Cargo.toml")["package"]["version"]
        cls.crates = cls.documents[f"pgorm-crates-{version}.cdx.json"]
        cls.wheel = cls.documents[f"pgorm-python-{version}.cdx.json"]
        cls.npm = cls.documents[f"pgorm-npm-{version}.cdx.json"]

    def test_one_cyclonedx_document_per_distribution(self):
        self.assertEqual(len(self.documents), 3)
        for name, bom in self.documents.items():
            with self.subTest(name):
                self.assertEqual(
                    (bom["bomFormat"], bom["specVersion"]), ("CycloneDX", "1.6")
                )
                self.assertRegex(bom["serialNumber"], r"^urn:uuid:[0-9a-f-]{36}$")
                sbom.invariants(name, bom)

    def test_same_commit_writes_same_bytes(self):
        again = dict(sbom.generate())
        self.assertEqual(again.keys(), self.documents.keys())
        for name, bom in self.documents.items():
            with self.subTest(name):
                self.assertEqual(sbom.render(again[name]), sbom.render(bom))

    def test_crates_are_the_publishable_members(self):
        published = []
        for member in toml("Cargo.toml")["workspace"]["members"]:
            package = toml(f"{member}/Cargo.toml")["package"]
            if package.get("publish", True) is not False:
                published.append(package["name"])
        edges = subject_edges(self.crates)
        self.assertEqual(
            sorted(ref.split("@")[0].removeprefix("pkg:cargo/") for ref in edges),
            sorted(published),
        )
        for unpublished in (
            "pgorm-test-support",
            "pgorm-guide-support",
            "pgorm-test-regime",
            "pgorm-test-regime-derive",
            "pgorm-bindings",
        ):
            self.assertNotIn(unpublished, names(self.crates))

    def test_top_level_dependencies_are_components(self):
        # Annex I, Part II, point 1 asks for at least the top-level
        # dependencies: every normal and build dependency pgorm declares,
        # optional ones included since the crates' document takes every
        # feature.
        manifest = toml("Cargo.toml")
        declared = set()
        for table in ("dependencies", "build-dependencies"):
            for key, value in manifest.get(table, {}).items():
                declared.add(
                    value.get("package", key) if isinstance(value, dict) else key
                )
        self.assertTrue(declared)
        self.assertEqual(declared - names(self.crates), set())

    def test_dev_dependencies_stay_out(self):
        dev_only = set(toml("Cargo.toml")["dev-dependencies"]) - {"pgorm"}
        for table in ("dependencies", "build-dependencies"):
            dev_only -= set(toml("Cargo.toml").get(table, {}))
        for name in ("pretty_assertions", "trybuild"):
            self.assertIn(name, dev_only)
            self.assertNotIn(name, names(self.crates))

    def test_bindings_follow_their_committed_lockfiles(self):
        for bom, workspace, notices in (
            (self.wheel, "pgorm-python", sbom.PYTHON_NOTICES),
            (self.npm, "pgorm-napi", sbom.NAPI_NOTICES),
        ):
            with self.subTest(workspace):
                lockfile = ROOT / workspace / "Cargo.lock"
                digest = hashlib.sha256(lockfile.read_bytes()).hexdigest()
                self.assertEqual(property_of(bom, "pgorm:cargo-lock-sha256"), digest)
                self.assertEqual(
                    json.loads(notices.read_text())["cargo_lock_sha256"], digest
                )
                checksums = lock_checksums(f"{workspace}/Cargo.lock")
                for entry in bom["components"]:
                    if (
                        entry["purl"].startswith("pkg:cargo/")
                        and "?" not in entry["purl"]
                    ):
                        self.assertEqual(
                            entry["hashes"],
                            [
                                {
                                    "alg": "SHA-256",
                                    "content": checksums[
                                        (entry["name"], entry["version"])
                                    ],
                                }
                            ],
                        )

    def test_release_builds_leave_out_turso(self):
        self.assertIn("turso_core", names(self.crates))
        for bom in (self.wheel, self.npm):
            self.assertNotIn("turso_core", names(bom))

    def test_subjects_are_the_distributed_packages(self):
        pyproject = toml("pgorm-python/pyproject.toml")
        version = toml("Cargo.toml")["package"]["version"]
        self.assertEqual(
            self.wheel["metadata"]["component"]["purl"],
            f"pkg:pypi/{pyproject['project']['name']}@{version}",
        )
        self.assertEqual(
            self.npm["metadata"]["component"]["purl"],
            f"pkg:npm/%40necessary/pgorm@{version}",
        )
        support = json.loads((ROOT / "pgorm-napi/support.json").read_text())
        released = sorted(
            sbom.npm_purl(entry["package"], version)
            for entry in support["platforms"]
            if entry["release"]
        )
        self.assertEqual(subject_edges(self.npm), released)
        self.assertEqual(
            property_of(self.npm, "pgorm:platforms"),
            ",".join(
                entry["rust_target"]
                for entry in support["platforms"]
                if entry["release"]
            ),
        )

    def test_licenses_come_from_the_evidence(self):
        clarified = {
            entry["crate"]: entry["expression"]
            for entry in toml("deny.toml")["licenses"]["clarify"]
        }
        by_name = {entry["name"]: entry for entry in self.crates["components"]}
        for crate, expression in clarified.items():
            self.assertEqual(by_name[crate]["licenses"], [{"expression": expression}])

    def test_git_and_workspace_packages_name_their_commit(self):
        commit = sbom.git("rev-parse", "HEAD")
        by_name = {entry["name"]: entry for entry in self.crates["components"]}
        self.assertIn(f"pgorm.git%40{commit}", by_name["pgorm"]["purl"])
        prqlc = toml("Cargo.toml")["dependencies"]["prqlc"]
        self.assertIn(f"prql.git%40{prqlc['rev']}", by_name["prqlc"]["purl"])


# [spec:pgorm:req:security.sbom/test]
class Refusals(unittest.TestCase):
    def test_a_package_without_license_evidence(self):
        package = {"name": "unlicensed", "version": "1.0.0", "license": None}
        with self.assertRaisesRegex(
            sbom.Refusal, "no license evidence for unlicensed 1.0.0"
        ):
            sbom.license_of(package, {}, {})

    def test_a_path_dependency_outside_the_checkout(self):
        package = {
            "name": "elsewhere",
            "version": "1.0.0",
            "source": None,
            "manifest_path": "/elsewhere/Cargo.toml",
        }
        with self.assertRaisesRegex(sbom.Refusal, "outside the checkout"):
            sbom.identity(package, "0" * 40)

    def test_versions_that_disagree(self):
        with self.assertRaisesRegex(
            sbom.Refusal, "versions disagree: a 1.0.0, b 1.0.1"
        ):
            sbom.same_version({"a": "1.0.0", "b": "1.0.1"})

    def test_a_dangling_dependency(self):
        bom = {
            "metadata": {"component": {"bom-ref": "main"}},
            "components": [
                {
                    "bom-ref": "a",
                    "purl": "pkg:cargo/a@1",
                    "version": "1",
                    "licenses": [{}],
                }
            ],
            "dependencies": [
                {"ref": "main", "dependsOn": ["a"]},
                {"ref": "a", "dependsOn": ["b"]},
            ],
        }
        with self.assertRaisesRegex(sbom.Refusal, "a depends on unknown"):
            sbom.invariants("dangling", bom)

    def test_a_component_its_subject_does_not_reach(self):
        bom = {
            "metadata": {"component": {"bom-ref": "main"}},
            "components": [
                {
                    "bom-ref": "a",
                    "purl": "pkg:cargo/a@1",
                    "version": "1",
                    "licenses": [{}],
                }
            ],
            "dependencies": [
                {"ref": "main", "dependsOn": []},
                {"ref": "a", "dependsOn": []},
            ],
        }
        with self.assertRaisesRegex(sbom.Refusal, "does not reach"):
            sbom.invariants("orphan", bom)


if __name__ == "__main__":
    unittest.main()
