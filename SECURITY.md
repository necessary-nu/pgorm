# Security policy

This is pgorm's security policy, and the cybersecurity policy necessary-nu
keeps as pgorm's open-source software steward under Article 24(1) of the
Cyber Resilience Act, Regulation (EU) 2024/2847 (the CRA). It is versioned
with the code, so what it said on any date is in the repository's history.
Articles are cited from the CRA as published in the Official Journal on
20 November 2024.

## Scope and roles

The policy covers pgorm's Rust crates, the `pgorm` Python package, the
`@necessary/pgorm` npm package and its platform packages, code generation, SQL
construction and execution, and the security automation this repository
maintains. pgorm is free and open-source software, licensed MIT OR
Apache-2.0.

necessary-nu is pgorm's open-source software steward within Article 3(14) of
the CRA: it supports pgorm's development on a sustained basis, and carries the
obligations Article 24 gives a steward. It is not pgorm's manufacturer.

Nothing this project publishes, this policy, its advisories, its support
period or its software bills of materials, makes a product, or a manufacturer
that integrates pgorm, compliant with the CRA. A manufacturer that builds
pgorm into a product keeps its own obligations for that product: due
diligence over the components it integrates (Article 13(5)); reporting a
vulnerability it finds in pgorm to us, through the channels below
(Article 13(6)); its own support period (Article 13(8)); its own software bill
of materials (Annex I, Part II, point 1); and its own reporting under
Article 14. What follows is published to serve that due diligence. An
amendment to the CRA, a delegated or implementing act or Commission guidance
published since this policy last changed is ours to follow before the policy
names it.

## Secure development

- Every pull request is checked by CodeQL's security-extended queries over the
  workflows, JavaScript and TypeScript, Python and Rust; by the supply-chain
  audit, `cargo deny` over every committed lockfile against the RustSec
  advisory database and the policy in `deny.toml`, which also runs weekly,
  since a dependency can acquire an advisory without changing; by the Python
  and Node-API distribution builds, which install the packages and run their
  live suites against PostgreSQL; and by smoke runs of the security campaigns.
- The campaigns drive sqlmap against an HTTP adapter over pgorm's APIs
  (`security/sqlmap`), and run generated pgorm programs through the Python
  binding (`security/generative`); full runs are scheduled weekly.
- Commits go through a gate that runs the format, lint, type and unit checks
  `.config/nspec/config.styx` lists.
- The bindings' dependencies are locked by committed lockfiles, git
  dependencies are pinned to a commit and allowed one by one in `deny.toml`,
  workflow actions are pinned to a commit, and workflows run with read-only
  tokens unless a job needs more.

## Report a vulnerability

Please do not open a public issue for a suspected vulnerability. Use
[GitHub's private vulnerability reporting](https://github.com/necessary-nu/pgorm/security/advisories/new)
so maintainers can investigate and coordinate a fix without exposing users.
If that channel is unavailable, email `brendan@necessary.nu` with
`[pgorm security]` in the subject.

Include, where possible:

- the affected version or commit;
- the affected crate or binding;
- impact and the conditions required to exploit the issue;
- whether you know of the vulnerability being exploited;
- a minimal reproduction or proof of concept; and
- any suggested mitigation or fix.

Do not include secrets or personal data. Use a test system and stop if testing
could affect other users or data.

Reports about any part of pgorm the scope above names are welcome, and so are
vulnerabilities in an upstream dependency that materially affect pgorm;
include the upstream advisory or report when one exists. General support
questions, correctness bugs without a security impact, and findings that
require a deliberately unsafe use of raw SQL belong in the public issue
tracker instead.

You may also notify a vulnerability voluntarily to a CSIRT designated as
coordinator or to ENISA (Article 15 of the CRA). That does not replace a
report here; please tell us if you have made one.

Good-faith research that follows this policy, avoids privacy violations and
service disruption, and gives maintainers a reasonable opportunity to fix the
issue will not be treated as abusive activity by this project.

## Handling a vulnerability

- **Acknowledged and triaged.** We aim to acknowledge a report within three
  business days and provide an initial triage update within seven business
  days.
- **Documented.** Each report is recorded as a draft GitHub security advisory
  of this repository, private to the maintainers and the reporter until it is
  published. It records the assessment, the severity, the affected packages
  and versions, the fix and its disclosure. A vulnerability is not discussed
  in public issues or pull requests before it is disclosed, and its fix is
  developed privately, in the advisory's temporary private fork or another
  private branch.
- **Addressed and remediated.** The fix is made on `main` and released in the
  next pgorm version, for the crates, the Python package and the npm packages
  together. Remediation and disclosure timing depend on severity and release
  coordination.
- **Disclosed.** Please keep the report private until a fix or agreed
  mitigation is available. The fix is disclosed as an advisory (below). Credit
  is offered when requested and appropriate.
- **Shared.** A vulnerability we find in one of pgorm's dependencies is
  reported privately to that dependency's maintainers, by their own security
  policy, with our fix offered to them; where it affects pgorm, pgorm's
  advisory names it. Published advisories reach the GitHub Advisory Database
  and OSV, where the rest of the open-source community reads them.

## Actively exploited vulnerabilities and severe incidents

To the extent necessary-nu is involved in pgorm's development, it notifies
each actively exploited vulnerability in pgorm it becomes aware of, one for
which there is reliable evidence that a malicious actor has exploited it in a
system without its owner's permission (Article 3(42)), simultaneously to the
CSIRT designated as coordinator and to ENISA, through ENISA's single reporting
platform (Article 24(3), Article 14(1) and (7), Article 16), in three stages:

1. an early warning, within 24 hours of becoming aware of it;
2. a vulnerability notification, within 72 hours of becoming aware of it,
   with what is known of the vulnerability and the exploit, the corrective or
   mitigating measures taken, those users can take, and how sensitive the
   information is;
3. a final report, within 14 days of a corrective or mitigating measure being
   available, describing the vulnerability, its severity and impact, any
   malicious actor known to exploit it, and the security update that remedies
   it.

necessary-nu notifies in the same way a severe incident (Article 14(5)) that
affects the network and information systems it provides for pgorm's
development: the GitHub repository and organisation, the CI workflows, and the
credentials releases are published with (Article 14(3)). The stages are an
early warning within 24 hours, saying whether the incident is suspected of
being caused by unlawful or malicious acts, an incident notification within
72 hours, and a final report within one month of the incident notification
(Article 14(4)). The users affected, and where appropriate all users, are
informed of such an incident, and of an actively exploited vulnerability, and
of the measures they can take, through a published security advisory
(Article 14(8)).

Article 24 applies from 11 December 2027, while Article 14 has applied to
manufacturers since 11 September 2026 (Article 71(2)). This process applies
from this policy's adoption, whichever date governs a steward.

## Market surveillance authorities

necessary-nu cooperates with a market surveillance authority, at its request,
to mitigate the cybersecurity risks pgorm poses (Article 24(2)). On a reasoned
request it gives the authority this policy and the records kept under it, the
advisories, their drafts and the software bills of materials, in English or in
a translation into a language the authority easily understands, on paper or
electronically.

An authority reaches necessary-nu by email to `brendan@necessary.nu` with
`[pgorm market surveillance]` in the subject, not through the public issue
tracker.

## Security advisories

A fixed vulnerability is disclosed, once a release carrying the fix is
published, as a [GitHub security advisory](https://github.com/necessary-nu/pgorm/security/advisories)
of this repository. Each advisory names the affected packages by their
ecosystems' names, the Rust crates, `pgorm` on PyPI and `@necessary/pgorm` on
npm, and gives the affected and the fixed versions, a description, the impact
and severity, and what a user does to remediate the vulnerability. Each
carries a CVE identifier, which GitHub assigns on request, so the advisory
reaches the GitHub Advisory Database and OSV in machine-readable form.
Disclosure may wait until users have had the chance to update, where
publishing sooner would put them at more risk than it spares them.

## Supported versions

pgorm's support period is the latest published release alone. Security fixes
are made on `main` and released in the next pgorm version; a release's
support ends when the next release is published, and no fix is backported to
an earlier release. Upgrade to the latest version before reporting a
version-specific issue.

This is not the support period Article 13(8) of the CRA asks of a
manufacturer's product, at least five years or the product's expected time in
use if that is shorter. A manufacturer that integrates pgorm determines its
own, keeps it by taking each pgorm release or by fixing its own copy, and
states its end date to its users (Article 13(19), Annex II, point 7).

pgorm is provided as is, without warranty of any kind, under the MIT and
Apache-2.0 licences it is distributed under. The licences give no support, so
support beyond the latest release, a longer support period for a
manufacturer's product among it, is available only under a paid support
contract with necessary-nu: write to `brendan@necessary.nu` with
`[pgorm support]` in the subject.

## Software bills of materials

Each GitHub release carries, as assets, a CycloneDX 1.6 JSON software bill of
materials for each thing it distributes:

- `pgorm-crates-<version>.cdx.json`: the root workspace's crates that do not
  set `publish = false`, with every feature, for every platform, resolved when
  the release is cut;
- `pgorm-python-<version>.cdx.json`: the wheels, from `pgorm-python`'s
  committed lockfile, with the features the wheel is built with, for the
  platforms `pgorm-python/support.json` names as release candidates;
- `pgorm-npm-<version>.cdx.json`: the npm package and its platform packages,
  from `pgorm-napi`'s committed lockfile, with the addon's default features,
  for the release platforms `pgorm-napi/support.json` names.

Each lists every package the distributed crates reach through normal and build
dependencies, with its version, package URL, license, source and lockfile
checksum, and the dependency relationships between them. Generate them from a
git checkout with Python 3.11 or later and Cargo:

```sh
python3 security/release/sbom.py write target/sbom
```

One commit and one resolution write the same bytes. The release workflow,
`.github/workflows/sbom.yml`, also validates them against CycloneDX 1.6's JSON
schema, as this does:

```sh
uv run --no-project --with 'cyclonedx-python-lib[json-validation]' \
  python security/release/sbom.py write target/sbom --schema
```
