"""SECURITY.md, the steward's cybersecurity policy, and the workflow that
attaches each release's software bills of materials, held to the sections and
commitments docs/spec/security.md asks of them.

The workflow is read as text: the checks need no YAML parser, and a workflow
reformatted so that one of them no longer matches fails here rather than
passing unread.
"""

import re
import unittest

import sbom

ROOT = sbom.ROOT
POLICY = (ROOT / "SECURITY.md").read_text()
INTRODUCTION = " ".join(POLICY.split("\n## ", 1)[0].split())
WORKFLOW = (ROOT / ".github/workflows/sbom.yml").read_text()


def section(heading):
    match = re.search(
        rf"^## {re.escape(heading)}\n(.*?)(?=^## |\Z)", POLICY, re.MULTILINE | re.DOTALL
    )
    if match is None:
        raise AssertionError(f"SECURITY.md has no section {heading!r}")
    return " ".join(match.group(1).split())


def job(name):
    match = re.search(
        rf"^  {name}:\n(.*?)(?=^  \S|\Z)",
        WORKFLOW.split("\njobs:\n", 1)[1],
        re.MULTILINE | re.DOTALL,
    )
    if match is None:
        raise AssertionError(f"the workflow has no job {name}")
    return match.group(1)


class Policy(unittest.TestCase):
    def assert_says(self, text, *facts):
        for fact in facts:
            self.assertTrue(fact in text, f"the policy does not say {fact!r}")

    # [spec:pgorm:def:security.steward/test]
    def test_names_the_steward_and_claims_no_compliance(self):
        scope = section("Scope and roles")
        self.assert_says(
            scope,
            "necessary-nu is pgorm's open-source software steward within Article 3(14)",
        )
        self.assert_says(scope, "It is not pgorm's manufacturer.")
        self.assert_says(
            scope,
            "makes a product, or a manufacturer that integrates pgorm, compliant with the CRA",
        )
        self.assertRegex(scope, r"Nothing this project publishes")
        for obligation in (
            "Article 13(5)",
            "Article 13(6)",
            "Article 13(8)",
            "Annex I, Part II, point 1",
        ):
            self.assert_says(scope, obligation)
        self.assertNotRegex(POLICY, r"(?i)necessary-nu is (pgorm's|the) manufacturer")

    # [spec:pgorm:req:security.policy/test]
    def test_documents_development_and_handling(self):
        self.assertTrue(POLICY.startswith("# Security policy\n"))
        self.assert_says(
            INTRODUCTION,
            "the cybersecurity policy necessary-nu keeps as pgorm's open-source software steward under Article 24(1)",
            "It is versioned with the code",
        )
        development = section("Secure development")
        for check in ("CodeQL", "cargo deny", "security/sqlmap", "security/generative"):
            self.assert_says(development, check)
        report = section("Report a vulnerability")
        self.assert_says(
            report, "https://github.com/necessary-nu/pgorm/security/advisories/new"
        )
        self.assert_says(report, "Article 15")
        handling = section("Handling a vulnerability")
        for step in (
            "Acknowledged and triaged.",
            "Documented.",
            "Addressed and remediated.",
            "Disclosed.",
            "Shared.",
        ):
            self.assert_says(handling, step)
        self.assert_says(handling, "three business days")
        self.assert_says(handling, "draft GitHub security advisory")
        self.assert_says(
            handling, "reported privately to that dependency's maintainers"
        )

    # [spec:pgorm:req:security.reporting/test]
    def test_reports_exploited_vulnerabilities_and_severe_incidents(self):
        reporting = section("Actively exploited vulnerabilities and severe incidents")
        for fact in (
            "Article 24(3)",
            "Article 14(1) and (7)",
            "Article 3(42)",
            "simultaneously to the CSIRT designated as coordinator and to ENISA",
            "single reporting platform",
            "within 24 hours",
            "within 72 hours",
            "within 14 days of a corrective or mitigating measure",
            "Article 14(5)",
            "Article 14(3)",
            "Article 14(4)",
            "within one month of the incident notification",
            "Article 14(8)",
            "Article 24 applies from 11 December 2027",
            "since 11 September 2026 (Article 71(2))",
            "from this policy's adoption",
        ):
            self.assert_says(reporting, fact)

    # [spec:pgorm:req:security.authorities/test]
    def test_cooperates_with_market_surveillance_authorities(self):
        authorities = section("Market surveillance authorities")
        self.assert_says(authorities, "Article 24(2)")
        self.assert_says(authorities, "reasoned request")
        self.assert_says(authorities, "a language the authority easily understands")
        self.assert_says(authorities, "on paper or electronically")
        self.assert_says(authorities, "[pgorm market surveillance]")
        self.assert_says(authorities, "not through the public issue tracker")

    # [spec:pgorm:req:security.advisories/test]
    def test_publishes_advisories(self):
        advisories = section("Security advisories")
        self.assert_says(
            advisories, "https://github.com/necessary-nu/pgorm/security/advisories"
        )
        for package in (
            "the Rust crates",
            "`pgorm` on PyPI",
            "`@necessary/pgorm` on npm",
        ):
            self.assert_says(advisories, package)
        for part in (
            "affected and the fixed versions",
            "severity",
            "remediate",
            "CVE identifier",
            "OSV",
        ):
            self.assert_says(advisories, part)

    # [spec:pgorm:req:security.support/test]
    def test_states_the_support_period(self):
        support = section("Supported versions")
        self.assert_says(
            support, "support period is the latest published release alone"
        )
        self.assert_says(support, "no fix is backported")
        self.assert_says(support, "Article 13(8)")
        self.assert_says(support, "at least five years")
        self.assert_says(support, "Article 13(19), Annex II, point 7")
        self.assert_says(support, "without warranty of any kind")
        self.assert_says(support, "paid support")
        self.assert_says(support, "`[pgorm support]`")

    # [spec:pgorm:req:security.sbom.release/test]
    def test_says_where_the_bills_of_materials_are(self):
        boms = section("Software bills of materials")
        for stem in ("pgorm-crates", "pgorm-python", "pgorm-npm"):
            self.assert_says(boms, f"`{stem}-<version>.cdx.json`")
        self.assert_says(boms, "python3 security/release/sbom.py write target/sbom")
        self.assert_says(boms, ".github/workflows/sbom.yml")


# [spec:pgorm:req:security.sbom.release/test]
class Workflow(unittest.TestCase):
    def test_runs_on_changes_and_on_publication(self):
        triggers = WORKFLOW.split("\non:\n", 1)[1].split("\npermissions:", 1)[0]
        self.assertIn("  pull_request:\n", triggers)
        self.assertIn("  release:\n    types: [published]\n", triggers)
        for path in (
            "'**/Cargo.toml'",
            "'**/Cargo.lock'",
            "'deny.toml'",
            "'pgorm-python/pyproject.toml'",
            "'pgorm-python/support.json'",
            "'pgorm-python/python/pgorm/DEPENDENCIES.json'",
            "'pgorm-napi/package.json'",
            "'pgorm-napi/support.json'",
            "'pgorm-napi/notices/DEPENDENCIES.json'",
            "'security/release/**'",
        ):
            self.assertIn(f"      - {path}\n", triggers)

    def test_writes_validates_and_retains(self):
        generate = job("generate")
        self.assertIn("python -m unittest discover -s security/release/tests", generate)
        self.assertIn("cyclonedx-python-lib[json-validation]", generate)
        self.assertIn(
            "python security/release/sbom.py write target/sbom --schema", generate
        )
        self.assertIn("uses: actions/upload-artifact@", generate)
        self.assertNotIn("permissions:", generate)
        self.assertNotIn("gh release", generate)

    def test_only_the_attaching_job_writes(self):
        self.assertIn("\npermissions:\n  contents: read\n", WORKFLOW)
        attach = job("attach")
        self.assertIn("    if: github.event_name == 'release'\n", attach)
        self.assertIn("    needs: generate\n", attach)
        self.assertRegex(attach, r"\n    permissions:\n      contents: write( +#.*)?\n")
        self.assertIn('gh release upload "$TAG" sbom/*.cdx.json --clobber', attach)
        self.assertIn("TAG: ${{ github.event.release.tag_name }}", attach)
        self.assertEqual(WORKFLOW.count("contents: write"), 1)
        self.assertNotRegex(WORKFLOW, r"run:.*\$\{\{")

    def test_pins_every_action_to_a_commit(self):
        actions = re.findall(r"uses: (\S+)", WORKFLOW)
        self.assertTrue(actions)
        for action in actions:
            self.assertRegex(action, r"^[\w.-]+/[\w./-]+@[0-9a-f]{40}$")


if __name__ == "__main__":
    unittest.main()
