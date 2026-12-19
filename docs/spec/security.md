# Security policy and the Cyber Resilience Act

This chapter specifies what the pgorm project does about security, as distinct
from what the library does: the policy in `SECURITY.md`, the obligations its
steward has under the Cyber Resilience Act, Regulation (EU) 2024/2847 (the
CRA), and what each release publishes for the manufacturers who build pgorm
into their products. The CRA is cited as published in the Official Journal on
20 November 2024, by article, paragraph and point.

The CRA assigns obligations by role. A **manufacturer** develops a product
with digital elements, or has it developed, and markets it under its own name
(Art. 3(13)); it carries Art. 13's obligations, Art. 14's reporting and
Annex I's essential requirements. An **open-source software steward** is a
legal person, other than a manufacturer, whose purpose is to support on a
sustained basis the development of free and open-source software intended for
commercial activities, and which ensures that software's viability
(Art. 3(14), recital 19). A steward carries Art. 24 alone: a cybersecurity
policy, cooperation with market surveillance authorities, and Art. 14's
reporting to the extent it develops the software. The market surveillance
authorities supervise those obligations (Art. 52(3)); no administrative fine
applies to a steward (Art. 64(10)(b)). On 2026-12-19 the operator decided that
necessary-nu is pgorm's steward.

A manufacturer that integrates pgorm keeps its own obligations for its
product: due diligence over the components it integrates, free and
open-source ones included (Art. 13(5)); reporting a vulnerability it finds in
pgorm to pgorm's maintainers (Art. 13(6)); a support period of its own, at
least five years unless the product is expected to be in use for less
(Art. 13(8)); and a software bill of materials of its own product, covering at
least its top-level dependencies (Annex I, Part II, point 1). What this
chapter publishes serves that due diligence and discharges none of it.

| Obligation | Where pgorm meets it |
|---|---|
| A cybersecurity policy, documented in a verifiable manner (Art. 24(1)) | `SECURITY.md`, versioned in the repository (`security.policy`) |
| Voluntary reporting, and sharing vulnerability information with the open-source community (Art. 24(1), Art. 15) | the policy's handling and sharing sections (`security.policy`) |
| Notifying actively exploited vulnerabilities, and severe incidents on the steward's development systems (Art. 24(3), Art. 14(1), (3) and (8)) | the policy's reporting section (`security.reporting`) |
| Cooperating with market surveillance authorities, and giving them the policy on request (Art. 24(2)) | the policy's authorities section (`security.authorities`) |
| Information a manufacturer's own Art. 13 duties need: advisories, a support period, an SBOM | `security.advisories`, `security.support`, `security.sbom`, `security.sbom.release` |

## What the project does and does not claim

> [spec:pgorm:def:security.steward]
> `SECURITY.md`, this chapter and every document that names the CRA MUST
> describe necessary-nu as pgorm's open-source software steward within
> Art. 3(14) of Regulation (EU) 2024/2847, carrying the obligations Art. 24
> sets, and never as pgorm's manufacturer. They MUST NOT describe anything
> the project publishes, the policy, the advisories, the support period or
> the software bills of materials, as making a product, or the manufacturer
> that integrates pgorm, compliant with the CRA. Whether the CRA applies to a
> product, and which of its obligations, is that product's manufacturer's
> judgement, as `personal.boundary` leaves a program's law to the program.
> The policy records the CRA as this chapter cites it; an amendment, a
> delegated or implementing act or Commission guidance published since is the
> project's to follow before the policy names it.

## The policy

> [spec:pgorm:req:security.policy]
> `SECURITY.md` at the repository root MUST be pgorm's cybersecurity policy as
> Art. 24(1) describes it, documented in a verifiable manner by being
> versioned in the repository, so that what the policy said on any date is
> the commit history's answer and a change to it lands as any other change
> does. Under a heading of its own each, it MUST say: what the policy covers
> and the steward's role (`security.steward`); how pgorm is developed
> securely, by the checks every change passes and the security campaigns the
> repository runs; how a vulnerability is reported privately, through
> GitHub's private vulnerability reporting or by email, and acknowledged and
> triaged within stated times; how a report is documented (a draft GitHub
> security advisory, private until disclosure), addressed and remediated (a
> fix on `main`, a release); that a reporter MAY also notify the vulnerability
> voluntarily to a CSIRT designated as coordinator or to ENISA (Art. 15); how
> the steward shares what is learned about a vulnerability with the
> open-source community, reporting one found in a dependency to that
> dependency's maintainers and offering them the fix; and what
> `security.reporting`, `security.authorities`, `security.advisories`,
> `security.support` and `security.sbom` each require it to say.

> [spec:pgorm:req:security.reporting]
> The policy MUST commit the steward, to the extent it is involved in pgorm's
> development (Art. 24(3)), to notify each actively exploited vulnerability in
> pgorm it becomes aware of, one for which there is reliable evidence that a
> malicious actor has exploited it in a system without its owner's permission
> (Art. 3(42)), simultaneously to the CSIRT designated as coordinator and to
> ENISA, through the single reporting platform (Art. 14(1) and (7),
> Art. 16). The notification MUST follow the stages and deadlines Art. 14(2)
> sets: an early warning within 24 hours of becoming aware, a vulnerability
> notification within 72 hours, and a final report within 14 days of a
> corrective or mitigating measure being available. It MUST commit the
> steward likewise to notify a severe incident (Art. 14(5)) that affects the
> network and information systems it provides for pgorm's development, the
> repository, its CI and the credentials a release is published with, in
> Art. 14(4)'s stages (Art. 14(3)), and to inform pgorm's users of the
> incident and the mitigations they can apply (Art. 14(8)), through an
> advisory. The policy MUST state when the duty applies: Art. 24 applies from
> 11 December 2027, while Art. 14 has applied to manufacturers since
> 11 September 2026 (Art. 71(2)); the policy follows the process from its own
> adoption, whichever date governs a steward.

> [spec:pgorm:req:security.authorities]
> The policy MUST commit the steward to cooperate with a market surveillance
> authority, at its request, to mitigate the cybersecurity risks pgorm poses,
> and to give an authority that makes a reasoned request the policy and the
> records it keeps under it, in a language the authority can easily
> understand, on paper or electronically (Art. 24(2)). It MUST name the
> route by which an authority reaches the steward, which is not the public
> issue tracker.

> [spec:pgorm:req:security.advisories]
> A vulnerability fixed in pgorm MUST be disclosed, once a release carrying
> the fix is published, as a GitHub security advisory of the repository. The
> advisory MUST name each affected package by its ecosystem's name: the Rust
> crates, the `pgorm` Python distribution and the `@necessary/pgorm` npm
> packages; and give the affected and the fixed versions, a description, its
> impact and severity, and what a user does to remediate it, so that a
> manufacturer meets Annex I, Part II, points 2, 4 and 8 for its own product
> from it. The advisory MUST carry a CVE identifier, which GitHub assigns on
> request, so that it reaches the GitHub Advisory Database and OSV in
> machine-readable form. Disclosure MAY wait until users have had the chance
> to update, where publishing sooner would put them at more risk than it
> spares them (as Annex I, Part II, point 4 lets a manufacturer wait).

> [spec:pgorm:req:security.support]
> The policy MUST state pgorm's support period, the period during which a
> release's vulnerabilities are handled and fixed: the latest published
> release alone, whose support ends when the next release is published, with
> no fix backported to an earlier one. It MUST tell a manufacturer that this
> is not the support period Art. 13(8) asks of the manufacturer's product, at
> least five years or the product's expected time in use if that is shorter,
> which the manufacturer determines and keeps by taking each release or by
> fixing its own copy, and whose end date it states to its users
> (Art. 13(19), Annex II, point 7). It MUST say that pgorm is provided
> without warranty under its licences, which give no support, so support beyond
> the latest release, a longer support period among it, is had only under a
> paid support contract with necessary-nu, and how to ask for one.

## Software bills of materials

A software bill of materials is a formal record of the components of a
product and their supply-chain relationships (Art. 3(39)). The CRA asks a
manufacturer for one in a commonly used, machine-readable format, and leaves
the format to an implementing act the Commission may adopt (Art. 13(24));
pgorm writes CycloneDX 1.6 (ECMA-424), whose components are identified by
package URL and whose dependency graph is part of the format, so a scanner or
a manufacturer's own SBOM can take pgorm's components and edges as they
stand. pgorm distributes three things, and each release describes each.

> [spec:pgorm:req:security.sbom]
> `python3 security/release/sbom.py write <dir>` MUST write, from a git
> checkout and with no tool beyond Python's standard library, Cargo and git,
> one CycloneDX 1.6 JSON document for each of: the Rust crates, the root
> workspace's members that do not set `publish = false`, resolved with every
> feature for every platform, since the root lockfile is not committed and a
> dependent resolves its own; the Python wheels, `pgorm-python`'s committed
> lockfile with the features the wheel is built with, for the platforms
> `pgorm-python/support.json` names as release candidates; and the npm
> packages, `pgorm-napi`'s committed lockfile with the addon's default
> features, for the release platforms `pgorm-napi/support.json` names, the
> main package depending on each platform's. A document's subject is the
> distributed package, and its components are every package reachable from
> the distributed crates through normal and build dependencies,
> dev-dependencies excluded, each with its name, version, package URL,
> license, source and, for a registry package, the SHA-256 the lockfile
> records, and the dependency edges between them, a superset of the
> top-level dependencies Annex I, Part II, point 1 asks of a manufacturer. A
> license is the manifest's, else `deny.toml`'s `[[licenses.clarify]]`
> expression for the crate, else the bindings' notices' (`napi.notices`,
> `python.distribution`); a package with none of these is refused, as are a
> crate, wheel and npm package whose versions disagree. The output MUST be
> reproducible: one commit and one resolution write byte-identical
> documents, the timestamp being the commit's and the serial number derived
> from the content, and no path of the checkout appears in them.

> [spec:pgorm:req:security.sbom.release]
> A workflow MUST generate the three documents and validate each against
> CycloneDX 1.6's JSON schema on every pull request and every push to `main`
> that changes what they are generated from, retaining them as the run's
> artifact, and MUST attach them to each GitHub release when it is
> published, at the release's commit. Only the attaching job MAY write to
> the repository, and nothing else it does publishes. `SECURITY.md` MUST say
> where a release's documents are and how to generate them locally.
