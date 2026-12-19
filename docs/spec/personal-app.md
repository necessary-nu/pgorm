# The Australian Privacy Principles regime

This chapter is the regime ([personal-data.md](personal-data.md),
`personal.regime`) of the Australian Privacy Principles, Schedule 1 to the
Privacy Act 1988 (Cth), as the Privacy and Other Legislation Amendment Act 2024
amended them. Its crate is `pgorm-app`, and its regime `Apps`. The Act calls the
data personal information and the program an APP entity; it has no right to
erasure, but APP 11.2 has an entity destroy or de-identify personal information
it no longer needs for any purpose the principles permit, which is what the
sweep and the erasure do.

| Principle | What the regime declares or writes |
|---|---|
| APP 1, the privacy policy, automated decisions among it | `app::PolicyFacts` (`app.policy`), from each activity's `automated_decisions` |
| APP 3, collection, sensitive information among it | each category's `sensitive` and collection facts (`app.category`) |
| APP 6, use and disclosure | each activity's `purpose` (`app.activity`) |
| APP 7, direct marketing | each activity's `direct_marketing`, and its gate |
| APP 8, cross-border disclosure | each recipient's `overseas` (`app.recipient`) |
| APP 11.2, destruction and de-identification | the sweep and the erasure, and each hold's `reason` (`app.hold`) |
| APP 12, access; APP 13, correction | the export, and the recipients a correction is passed to |

pgorm applies the regime's facts, checks them, enforces the gates its checks
ask for and writes its report; whether the principles apply to an entity, an
exemption among them (a small business's, an employee record's), and whether an
exception applies, are the program's (`personal.boundary`). APP 13's correction
is an ordinary update, whose recipients `personal.recipients` names for APP
13.4. APP 7's opt-out is an activity's `opt_out` gate, which every statement
under the activity is held to (`personal.gated`).

> [spec:pgorm:def:app.regime]
> The crate `pgorm-app` MUST define the regime `Apps`, named `app`, and the
> derives `app::Recipient`, `app::Activity`, `app::Category` and
> `app::Hold`, each reading the attribute `#[app(..)]` and implementing
> `Under<Apps>`.

> [spec:pgorm:def:app.recipient]
> `app::Recipient` MUST take the key `overseas = [("US", ReasonableSteps),
> ..]`, for each of the recipient's `countries` other than Australia, the
> ground of its disclosure there: `ReasonableSteps`, the steps APP 8.1 asks,
> or one of the exceptions APP 8.2 gives, `SimilarLaw`, `Consent`,
> `AuthorisedByLaw`, `PermittedGeneralSituation`, and for an agency
> `InternationalAgreement`, an international agreement relating to
> information sharing to which Australia is a party, and `Enforcement`, an
> enforcement body's activities. A recipient in Australia alone takes no
> key.

> [spec:pgorm:def:app.activity]
> `app::Activity` MUST take the keys `purpose`, the ground on which the
> activity uses or discloses the data it processes under APP 6: `Primary`,
> its purposes being a primary purpose of the data's collection, or for a
> secondary purpose `Consent` (APP 6.1(a)), `Expected(Related)` or
> `Expected(DirectlyRelated)` (APP 6.2(a), a purpose the individual would
> reasonably expect, related or directly related to the primary purpose),
> `AuthorisedByLaw` (APP 6.2(b), required or authorised by or under an
> Australian law or a court or tribunal order), `PermittedGeneralSituation`
> (APP 6.2(c)), `PermittedHealthSituation` (APP 6.2(d)) and `Enforcement`
> (APP 6.2(e)); and `direct_marketing`, whether it uses or discloses the
> data for direct marketing (APP 7). Both are required: each is a fact the
> entity states, and a default would be one it did not. The kinds of
> decision a program makes with the activity's data are the core's
> `automated_decisions` (`[spec:pgorm:def:personal.activity]`), which the
> privacy policy describes from 10 December 2026 (APPs 1.7 to 1.9).

> [spec:pgorm:def:app.category]
> `app::Category` MUST take the keys `sensitive`, the kind of sensitive
> information of the Act's s 6(1) the category is: information or an opinion
> about an individual's `RacialOrEthnicOrigin`, `PoliticalOpinions`,
> `PoliticalAssociation`, `ReligiousBeliefs`, `PhilosophicalBeliefs`,
> `ProfessionalOrTradeAssociation`, `TradeUnion`,
> `SexualOrientationOrPractices` or `CriminalRecord`; `Health` information;
> or the genetic and biometric kinds the definition goes on to list,
> `Genetic`, `BiometricForVerification` and `BiometricTemplate`;
> `sensitive_collection`, for sensitive information, the ground of its
> collection under APP 3.3 and 3.4, `Consent` or `Exception("..")` naming
> the exception; and `collected_from`, for a category whose source is a
> third party, why it is not collected from the individual (APP 3.6),
> `Consent`, `AuthorisedByLaw` (required or authorised by or under an
> Australian law or a court or tribunal order) or `Impracticable`
> (unreasonable or impracticable).

> [spec:pgorm:def:app.hold]
> `app::Hold` MUST take the key `reason`, the reason APP 11.2 does not ask
> the data destroyed or de-identified: `RequiredByLaw`, an Australian law or
> a court or tribunal order requiring it kept, or `CommonwealthRecord`.
> `reason` is required.

> [spec:pgorm:req:app.checks]
> What the regime's facts cannot mean MUST NOT compile, worded by the
> regime and held by compile-fail snapshots, the regime reading the core's
> keys on the same declaration from its `#[pgorm(..)]` attribute:
>
> - an activity without `purpose` or `direct_marketing`; an activity whose
>   `purpose` is `Consent` and whose gate is not `opt_in`, since the
>   consent is what the gate records; and a `direct_marketing` activity
>   whose gate is `none`, since APP 7 lets an individual ask not to receive
>   it and that request must stop it;
> - a recipient's `overseas` naming a country its `countries` does not
>   list, or Australia, and a country of the recipient's other than
>   Australia with no ground;
> - a sensitive category without `sensitive_collection`; a category whose
>   source is a third party without `collected_from`; a hold without a
>   `reason`;
> - as constants the compiler evaluates as the crate compiles
>   (`personal.regime-checks`), a sensitive category one of whose
>   activities rests on `Expected(Related)`, since APP 6.2(a) allows a
>   secondary purpose for sensitive information only where it is directly
>   related; and a sensitive category one of whose activities is
>   `direct_marketing` and gated other than `opt_in`, since APP 7.4 allows
>   sensitive information to be used for direct marketing only with the
>   individual's consent.

> [spec:pgorm:req:app.policy]
> `app::PolicyFacts::of(&inventory)` MUST return what the declarations say
> of the privacy policy APP 1 asks for: the kinds of personal information
> the entity collects and holds, by category, and how, each category's
> source and the tables holding it (APP 1.4(a) and (b)); the purposes for
> which it collects, holds, uses and discloses them (APP 1.4(c)); whether it
> is likely to disclose them to overseas recipients and the countries, from
> the recipients' (APP 1.4(f) and (g)); which activities a subject's opt-out
> stops and which their consent starts, from the gates; and, for each kind
> of decision an activity's `automated_decisions` names, the kinds of
> personal information used in the program's operation (APPs 1.7 to 1.9).
> A category erased by pseudonymisation MUST be reported as kept, not
> de-identified, since a pseudonym is reasonably linked to its subject by
> whoever holds the key. `PolicyFacts` MUST implement `serde::Serialize` and
> `Display`, the latter Markdown. How an individual may seek access and
> correction, how to complain, and the policy itself are the entity's to
> write.
