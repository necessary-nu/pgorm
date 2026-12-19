# The CCPA regime

This chapter is the regime ([personal-data.md](personal-data.md),
`personal.regime`) of the California Consumer Privacy Act, as the California
Privacy Rights Act amended it, California Civil Code §1798.100 and the sections
after it, and the regulations the California Privacy Protection Agency adopts
under it. Its crate is `pgorm-ccpa`. A consumer is a natural person resident in
California, and the Act's personal information includes what relates to a
household, so a subject may identify either.

| Section | What the regime declares or writes |
|---|---|
| §1798.140, business purposes, sale and sharing | each activity's purposes, `sold` and `shared` (`ccpa.activity`) |
| §1798.140, categories and sensitive personal information | each category's `category` and `sensitive` (`ccpa.category`) |
| §1798.100, notice at collection and retention | each category's retention, and `ccpa::Disclosures` (`ccpa.disclosures`) |
| §1798.105, deletion and its exceptions | the erasure, and each hold's `exception` (`ccpa.hold`) |
| §1798.110, §1798.115, the right to know | the export, and `ccpa::Disclosures` |

pgorm applies the regime's facts, checks them and writes its report; whether the
Act applies to a business, whether an activity sells or shares, and whether an
exception applies, are the program's (`personal.boundary`). The opt-out of sale
and sharing and the limit on sensitive personal information's use are rights
this regime records the facts of and does not enforce.

> [spec:pgorm:def:ccpa.regime]
> The crate `pgorm-ccpa` MUST define the regime `Ccpa`, named `ccpa`, and the
> derives `ccpa::Activity`, `ccpa::Category` and `ccpa::Hold`, each reading
> the attribute `#[ccpa(..)]` and implementing `Under<Ccpa>`.

> [spec:pgorm:def:ccpa.activity]
> `ccpa::Activity` MUST take the keys `business_purposes`, the business
> purposes of §1798.140's definition the activity serves: `Auditing`,
> `Security`, `Debugging`, `ShortTermTransient`, `PerformingServices`,
> `AdvertisingAndMarketing` (not cross-context behavioral advertising),
> `InternalResearch` and `QualityAndSafety`; `commercial_purposes = ["..",
> ..]`, its commercial purposes, each described; `sold` and `shared`, whether
> it sells the personal information it processes, or shares it for
> cross-context behavioral advertising, as §1798.140 defines selling and
> sharing; `recipients = [("..", ServiceProvider), ..]`, each of the
> activity's `recipients` and whether it is a `ServiceProvider`, a
> `Contractor` or a `ThirdParty`; and `infers`, whether the activity
> processes sensitive personal information to infer characteristics about
> a consumer, the line §1798.121 draws around the right to limit its use.
> `sold` and `shared` are required, and so is at least one business or
> commercial purpose: each is a fact a business discloses, and a default
> would be a disclosure it did not make.

> [spec:pgorm:def:ccpa.category]
> `ccpa::Category` MUST take the keys `category`, the category of
> §1798.140(v)(1) the category's personal information falls under, by
> subparagraphs (A) to (K): `Identifiers`, `CustomerRecords`,
> `ProtectedClassifications`, `Commercial`, `Biometric`, `InternetActivity`,
> `Geolocation`, `Sensory`, `Professional`, `Education` and `Inferences`;
> `sensitive`, the kind of sensitive personal information of §1798.140(ae)
> it is: `GovernmentIdentifier`, `AccountCredentials`, `PreciseGeolocation`,
> `RacialOrEthnicOrigin`, `CitizenshipOrImmigrationStatus`,
> `ReligiousOrPhilosophicalBeliefs`, `UnionMembership`,
> `CommunicationContents`, `Genetic`, `Neural`, `Biometric` (processed to
> identify a consumer uniquely), `Health` and `SexLifeOrOrientation`, which
> is how a category falls under subparagraph (L) of §1798.140(v)(1),
> sensitive personal information, beside its (A) to (K) term; and
> `retention_criteria = ".."`, the criteria by which its retention is
> determined, for a category retained until erasure, whose length of time
> the business cannot state (§1798.100(a)(3)). `category` is required, since
> §1798.130 has a business describe its categories by those subparagraphs'
> terms.

> [spec:pgorm:def:ccpa.hold]
> `ccpa::Hold` MUST take the key `exception`, the exception of §1798.105(d)
> the hold rests on: `Transaction`, completing a transaction, providing a
> good or service or performing a contract, paragraph (1); `Security`,
> security and integrity, (2); `Debugging`, (3); `FreeSpeech`, free speech or
> another legal right, (4); `CalEcpa`, the California Electronic
> Communications Privacy Act, (5); `Research`, (6); `InternalUses`, solely
> internal uses aligned with the consumer's expectations, (7); and
> `LegalObligation`, (8). `exception` is required.

> [spec:pgorm:req:ccpa.checks]
> What the regime's facts cannot mean MUST NOT compile, worded by the
> regime and held by compile-fail snapshots: an activity without a business
> or commercial purpose, or not stating `sold` and `shared`; an activity's
> `recipients` that does not name each of its `#[pgorm(..)]` recipients
> exactly once, the regime reading them from that attribute; a category
> without a `category`; a hold without an `exception`; and, as constants the
> compiler evaluates as the crate compiles (`personal.regime-checks`), a
> sensitive category one of whose activities does not state `infers`, and a
> category retained until erasure without `retention_criteria`.

> [spec:pgorm:req:ccpa.disclosures]
> `ccpa::Disclosures::of(&inventory)` MUST return what the declarations say
> of the disclosures a business makes at collection and in its privacy
> policy: for each category, by its §1798.140(v)(1) term, its label, its
> sources by category of source, the business and commercial purposes of
> the activities processing it, the categories of recipients it is disclosed
> to with each one's kind, whether it is sold or shared and to which
> recipients, and its retention, the length of time its period states or its
> `retention_criteria` (§1798.100(a)(3)); and for sensitive personal
> information, each kind, its purposes, and whether an activity processes it
> to infer characteristics. A category erased by pseudonymisation MUST be
> reported as kept pseudonymised, since a pseudonymised field is not
> deidentified as §1798.140 defines it. `Disclosures` MUST implement
> `serde::Serialize` and `Display`, the latter a Markdown document of one
> section per category. The notice, the policy and the links they carry are
> the business's to write.

A request to know reaches through the export to the specific pieces of
information a business holds about a consumer, and the categories, sources,
purposes and recipients reach each field through its category. A request to
delete is the erasure; telling the business's service providers, contractors and
third parties of it is the business's, from the `ErasureReport`.
