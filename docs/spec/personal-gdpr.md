# The GDPR regime

This chapter is the regime ([personal-data.md](personal-data.md),
`personal.regime`) of the General Data Protection Regulation, Regulation (EU)
2016/679, and of the UK GDPR, the United Kingdom's retained version of it as
amended since, the Data (Use and Access) Act 2025 among the amendments. Both are
one crate, `pgorm-gdpr`, since they share their articles' numbers and most of
their words; where the UK's differs, the UK regime says so.

| Article | What the regime declares or writes |
|---|---|
| Art. 6(1), lawful basis; Art. 7, consent | each activity's `basis` (`gdpr.activity`), and the gate consent asks for |
| Art. 9, special categories | each category's `special`, each activity's Art. 9(2) condition (`gdpr.category`, `gdpr.activity`) |
| Art. 10, criminal convictions and offences | each category's `criminal`, each activity's authority for it |
| Art. 17(3), exceptions to erasure | each hold's `ground` (`gdpr.hold`) |
| Art. 18, restriction | each continuing activity's `restricted` ground |
| Art. 19, telling recipients | the recipients each erasure and choice names |
| Art. 20, portability | the export's portable fields (`gdpr.portable`) |
| Art. 21, objection | each activity's `direct_marketing`, and its gate |
| Art. 22, automated decisions | each activity's `automated` ground |
| Art. 30(1) and (2), records of processing | `gdpr::Records` and `gdpr::ProcessorRecords` (`gdpr.records`, `gdpr.processor-records`) |
| Chapter V, transfers | each recipient's transfers and their safeguards (`gdpr.recipient`) |

pgorm applies the regime's facts, checks them, enforces the gates its checks
ask for and writes its reports; whether the GDPR applies to a program, and
whether a basis, a condition or a ground is the right one, is the program's
(`personal.boundary`). A subject's objection to direct marketing is an opt-out
of a gated activity, which every statement under the activity is held to
(`personal.gated`), and Art. 21(3)'s absolute right is why such an activity
must be gated. A withdrawal of consent (Art. 7(3)) is an opt-out of an `opt_in`
activity, and the choices' history, each with its statement, is what lets the
controller show the consent (Art. 7(1)).

> [spec:pgorm:def:gdpr.regime]
> The crate `pgorm-gdpr` MUST define the regimes `Gdpr`, named `gdpr`, and
> `UkGdpr`, named `uk_gdpr`, and the derives `gdpr::Recipient`,
> `gdpr::Activity`, `gdpr::Category` and `gdpr::Hold`, each reading the
> attributes `#[gdpr(..)]` and `#[uk_gdpr(..)]` and implementing
> `Under<Gdpr>` from the first and `Under<UkGdpr>` from the second, or from
> the first where the declaration gives no `#[uk_gdpr]`, so a declaration
> the two laws read alike is written once. A declaration with `#[uk_gdpr]`
> alone carries no `Gdpr` facts, and an inventory applying `Gdpr` refuses it
> as a declaration without them (`personal.regime-checks`). A derive given
> neither attribute declares the facts it would with no keys, which for a
> category is the record that the program reviewed it and found it neither
> special nor criminal.

> [spec:pgorm:def:gdpr.recipient]
> `gdpr::Recipient` MUST take the keys `transfers = [("US",
> StandardClauses), ..]`, for each of the recipient's `countries` the regime
> counts a third country, the safeguard the transfer rests on; and
> `organisation = <safeguard>`, for a recipient that is an international
> organisation, the safeguard of the transfer to it. Under `Gdpr` a third
> country is one outside the European Economic Area, and a safeguard is one
> of `Adequacy` (Art. 45), `BindingCorporateRules` (Art. 46(2)(b) and Art.
> 47), `StandardClauses` (Art. 46(2)(c)), `CodeOfConduct` (Art. 46(2)(e)),
> `Certification` (Art. 46(2)(f)), `AuthorisedClauses` (Art. 46(3)(a)) and
> `Derogation` (Art. 49); under `UkGdpr` a third country is one outside the
> United Kingdom, and a safeguard is one of `Adequacy`, a country UK
> regulations approve transfers to, `BindingCorporateRules`, `Idta`, the
> UK's international data transfer agreement, `Addendum`, its addendum to
> the EU's standard clauses, and `Derogation`. Which countries are the
> European Economic Area is the crate's data, the members' ISO 3166-1 codes
> as its release knew them.

> [spec:pgorm:def:gdpr.activity]
> `gdpr::Activity` MUST take the keys `basis`, the activity's lawful basis
> under Art. 6(1), one of `Consent`, `Contract`, `LegalObligation`,
> `VitalInterests`, `PublicTask` and `LegitimateInterests`, points (a) to
> (f), and under `#[uk_gdpr]` also `RecognisedLegitimateInterest`, point
> (ea) of the UK GDPR's Art. 6(1); `special`, the condition of Art. 9(2)
> under which it processes a special category, one of `ExplicitConsent`,
> `Employment`, `VitalInterests`, `NotForProfit`, `MadePublic`,
> `LegalClaims`, `SubstantialPublicInterest`, `HealthOrSocialCare`,
> `PublicHealth` and `ArchivingOrResearch`, points (a) to (j); `criminal`,
> the authority under which it processes data of criminal convictions and
> offences (Art. 10), `OfficialAuthority` or `AuthorisedByLaw("..")` naming
> the law; `direct_marketing`, whether it processes the data for direct
> marketing (Art. 21(2)); `automated`, for an activity whose core
> `automated_decisions` names any, the ground of Art. 22(2) its decisions
> rest on, `Contract`, `AuthorisedByLaw("..")` naming the law, or
> `ExplicitConsent`, points (a) to (c); and `restricted`, for an activity
> that continues under restriction (`when_restricted = continue`), the
> ground of Art. 18(2) on which it does, `Consent`, `LegalClaims`,
> `OthersRights` or `PublicInterest`. `basis` and `direct_marketing` are
> required.

> [spec:pgorm:def:gdpr.category]
> `gdpr::Category` MUST take the keys `special`, the special category of
> Art. 9(1) the category is: `RacialOrEthnicOrigin`, `PoliticalOpinions`,
> `ReligiousOrPhilosophicalBeliefs`, `TradeUnionMembership`, `Genetic`,
> `Biometric` (processed to identify a person uniquely), `Health` and
> `SexLifeOrOrientation`; and `criminal`, which makes it personal data
> relating to criminal convictions and offences or related security
> measures (Art. 10). A category with neither is ordinary personal data.

> [spec:pgorm:def:gdpr.hold]
> `gdpr::Hold` MUST take the key `ground`, the exception of Art. 17(3) the
> hold rests on: `Expression`, `LegalObligation` (point (b), a task in the
> public interest's and official authority's included), `PublicHealth`,
> `ArchivingOrResearch` and `LegalClaims`, points (a) to (e). `ground` is
> required. The inventory's evidence hold (`personal.evidence`) is a hold as
> any other, and the program gives it the ground its records are kept on.

> [spec:pgorm:req:gdpr.checks]
> What the regime's facts cannot mean MUST NOT compile, worded by the
> regime and held by compile-fail snapshots, the regime reading the core's
> keys on the same declaration from its `#[pgorm(..)]` attribute:
>
> - an activity without a `basis` or `direct_marketing`;
>   `RecognisedLegitimateInterest` under `#[gdpr]`;
> - an activity whose `basis` is `Consent` and whose gate is not `opt_in`,
>   since the consent is what the gate records and its withdrawal must stop
>   the processing (Art. 7(3)); and a `direct_marketing` activity whose gate
>   is `none`, since a subject's objection to it must end it (Art. 21(3));
> - an activity with automated decisions and no `automated`, or whose
>   `automated` is `ExplicitConsent` and whose gate is not `opt_in`; an
>   `automated` on an activity with none;
> - an activity continuing under restriction without `restricted`, or whose
>   `restricted` is `Consent` and whose gate is not `opt_in`;
> - a recipient's transfer naming a country its `countries` does not list,
>   or one the regime does not count a third country, and a country of the
>   recipient's the regime counts a third country with no transfer;
> - a hold without a `ground`; a category both `special` and `criminal`;
> - as constants the compiler evaluates as the crate compiles
>   (`personal.regime-checks`), a special category one of whose activities
>   names no Art. 9(2) condition; a criminal category one of whose
>   activities names no Art. 10 authority; and a special category one of
>   whose activities makes automated decisions under an Art. 9(2) condition
>   other than `ExplicitConsent` or `SubstantialPublicInterest`, points (a)
>   and (g), the two Art. 22(4) allows.

> [spec:pgorm:req:gdpr.records]
> `gdpr::Records::of(&inventory)` MUST return the database's share of the
> record of processing activities a controller keeps (Art. 30(1)),
> generated from the declarations under the regime the inventory applies,
> `Gdpr` or `UkGdpr`, or each where it applies both: for each activity a
> field of the inventory serves and that is not performed as processor, its
> name and label, its purposes (point (b)), its lawful basis and any Art.
> 9(2) condition, Art. 10 authority or Art. 22(2) ground, the categories of
> data subjects whose fields it processes, and the categories of personal
> data with each one's label, special or criminal kind and source (point
> (c)), its recipients with their kinds (point (d)), the recipients' transfers
> and their safeguards (point (e)), each category's retention as its time
> limit for erasure (point (f)), and the tables and columns holding each
> category. A category erased by pseudonymisation MUST be recorded as kept
> pseudonymised, since pseudonymised data is still personal data (Art. 4(5),
> Recital 26). `Records` MUST implement `serde::Serialize` and `Display`,
> the latter a Markdown document of one section per activity. The
> controller's name and contact details (point (a)) and its security
> measures (point (g)) are the organisation's to add, and `Records` holds
> neither.

> [spec:pgorm:req:gdpr.processor-records]
> `gdpr::ProcessorRecords::of(&inventory, &[Customer])` MUST return the
> database's share of the record a processor keeps (Art. 30(2)), one section
> per customer the program gives, a customer being a controller it acts
> for, held under the customer's scope (`personal.processor-report`): the
> customer's name and contact details as the program gives them (point
> (a)); the categories of processing carried out on its behalf, the
> activities performed as processor with their purposes and categories
> (point (b)); the recipients' transfers and their safeguards (point (c));
> and nothing of the security measures (point (d)), which are the
> organisation's. It MUST implement `serde::Serialize` and `Display`, as
> `Records` does.

> [spec:pgorm:req:gdpr.portable]
> `gdpr::portable(&export)` MUST return the fields of a `SubjectExport` the
> subject may take elsewhere under Art. 20(1): those whose category's source
> is the subject and each of whose activities rests on consent or a contract
> (Art. 6(1)(a) and (b)), the data being held in a database and so processed
> by automated means, as a `SubjectExport` of those fields alone.

A request under Art. 15(1) reaches through the export to each field's
purposes, categories, recipients, retention and source, to the disclosures
recorded of the subject (point (c)), and to each activity's automated decisions
and their Art. 22 ground (point (h)); the meaningful information about the
logic involved that point (h) also asks for is the program's to give.
