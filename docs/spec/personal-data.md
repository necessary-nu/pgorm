# Personal data

This chapter covers personal data and other classified data: information
relating to an identified or identifiable person, its **subject**, and
information an organisation classifies because exposing, changing or keeping it
would harm it, whether or not it relates to anyone. A program declares, once,
in a privacy module of its own: its **subjects**, whose data it is; its
**recipients**, to whom the data goes; its **processing activities**, why it
processes the data, shared with whom, and whether a subject's choice gates it;
its **categories** of personal data, which activity each serves, how long it
is kept and what erasing it means; the **classified data** that relates to no
subject; the **holds** that keep data past a subject's erasure; and the
**classification scheme** its categories are levelled by. A field holding
personal or classified data names its category and nothing else, and a column
holding a subject's identifier says whose the row is by its type. Nothing is
written on a column that is neither.

From those declarations pgorm finds every row about a subject, exports and
erases it, records and enforces the subject's choices, records what was
disclosed to whom, erases what has outlived its retention, holds every
statement to the activity it runs for, returns and disposes of a customer's
data when its contract ends, reports the inventory, keeps classified values out
of the text it produces itself, and grants the access record its columns. The
declarations are compiled into the database too, through a generated migration
frozen as any other generated DDL is, so the export, erasure and choices a
program calls are the database functions a support engineer in `psql` or
another service calls, and there is one implementation of what erasing a
subject means.

No law shapes this chapter. A law's vocabulary, its lawful bases, its
sensitive kinds, its grounds for keeping data and the report it asks for, is a
**regime**: a crate of its own that adds its facts to the declarations, checks
them and writes its reports, and that never writes SQL (`personal.regime`).
Several regimes apply at once over one set of declarations, since one program
is often under several laws. pgorm's own regimes are the GDPR, with the UK
GDPR as its variant ([personal-gdpr.md](personal-gdpr.md)), the CCPA as the
CPRA amended it ([personal-ccpa.md](personal-ccpa.md)), and the Australian
Privacy Principles ([personal-app.md](personal-app.md)). Where this chapter
needs a word no law owns it follows ISO/IEC 29100's privacy framework, whose
PII principal is pgorm's subject and whose PII controller and processor are
the program, but keeps pgorm's names. ISO/IEC 27701:2025, redrafted as a
stand-alone management system standard, is cited by its Annex A controls.

| Concern | What pgorm does |
|---|---|
| Retention, disposal, and deletion at the end of processing (ISO/IEC 27701 A.1.4.6, A.1.4.8, A.1.4.9) | each category's retention, and the sweep that erases what outlived it (`personal.sweep`) |
| Access, a copy of the data, correction and erasure (A.1.3.7, A.1.3.9) | the export, the erasure and its holds, and the recipients a correction is passed to (`personal.export`, `personal.erase`, `personal.recipients`) |
| Consent, objection and opt-outs, and their records (A.1.2.4, A.1.2.5) | each activity's gate, the subject's choices as a history, and every statement held to them (`personal.gate`, `personal.choices`, `personal.gated`) |
| Purpose limitation (A.1.4.3) | a statement reads and writes only the fields whose categories serve its activity (`personal.purpose`) |
| Disclosure records, and passing erasures and withdrawals on (A.1.5.4, A.1.5.5) | the disclosure record, and the recipients each erasure and choice names (`personal.disclose`, `personal.recipients`) |
| A processor's records and the end of a contract (A.2.2.7, A.2.4.3) | the processor report per customer, and a scope's export and disposal (`personal.processor-report`, `personal.offboarding`) |
| Classification and labelling (A.3.5, A.3.6; ISO/IEC 27001 Annex A 5.12, 5.13; SOC 2 C1.1) | the program's classification scheme, and classified column comments (`personal.classification`, `personal.catalog`) |
| Records of processing (A.1.2.9), notices and privacy policies | the inventory report (`personal.report`), and each regime's own (`personal.regime-reports`) |
| Logging (A.3.25; ISO/IEC 27001 Annex A 8.15; the CRA's Annex I) | the access record's grants (`personal.access-record`) |
| Masking, pseudonymisation and test information (A.3.31; ISO/IEC 27001 Annex A 8.11, 8.33) | masking in pgorm's own output, pseudonymisation, and the Anonymizer labels (`personal.not-secret`, `personal.pseudonymise`, `personal.anonymizer`) |

## What pgorm does and does not do

pgorm supplies an inventory and the mechanics to act on it. Whether the
inventory is right, and whether the application around it meets the law or a
standard, are the application's.

> [spec:pgorm:def:personal.boundary]
> pgorm MUST be described, in this chapter, the regimes' chapters, the guide
> and the API reference, as supplying an inventory of the personal and
> classified data its entities and models hold and the mechanics to act on
> it, and never as making an application compliant with a law, a regulation,
> a standard or a certification: not the GDPR, the UK GDPR, the CCPA, the
> Australian Privacy Principles, the Cyber Resilience Act or the NIS2
> Directive, and not SOC 2, ISO/IEC 27001 or ISO/IEC 27701. What a program
> declares is its own judgement: which data is personal and whose, which data
> it classifies and at what level, which activity a statement runs for, which
> of its regimes' bases, kinds, grounds and exceptions apply, whether a law
> applies to it at all, and whether an exemption takes it out of one; pgorm
> and its regimes check that the declarations are complete and consistent,
> not that they are right, and hold each statement to the activity it names,
> not to the activity it should have named. A regime records its law as its
> release knew it, and a law changed since is the program's to follow before
> its regime does. Outside pgorm, and named so in the guide: backups and
> replicas, and how long they keep what an erasure removed; the server's own
> logs, `log_statement`'s among them, and the bound parameters they print,
> which `log_parameter_max_length` and `log_parameter_max_length_on_error`
> set to `0` keep out, and who may read the access record they hold; caches,
> search indexes, analytics and warehouse copies; files and objects the rows
> point to; telling the recipients of an erasure, a correction, a restriction
> or a withdrawal, whom pgorm names (`personal.recipients`); raw SQL and
> pgorm-query used directly, which no declaration reaches and no gate
> filters; who may read a column, which is the database's roles, column
> privileges and row-level security; how a subject makes a choice, a form, a
> link or a preference signal, and who is entitled to make it, a guardian's
> consent for a child's among them; a request's identity checks and
> deadlines; and the parts of a record, a notice or a policy only the
> organisation knows (`personal.report`).

## Declarations

The declarations are types, so the compiler checks every reference to them,
and they live in one module that every entity names them from. A subject type
wraps the identifier its values are; a recipient, an activity, a category and
a hold are unit structs whose derive holds their keys; a classification
scheme is an enum of its levels.

> [spec:pgorm:def:personal.subject]
> `#[derive(Subject)]` on a `ValueType` newtype MUST implement `Subject` for
> it, which makes the type the identifier of a kind of data subject: each of
> its values identifies one person, or one household where a regime counts a
> household's data personal. `#[pgorm(subject(name = "educator", label =
> "Educators", layer = ".."))]` gives the subject's name, by default the
> type's name in snake_case, of lowercase letters, digits and `_` and at most
> 52 bytes so that `unrestrict_<name>`, the longest name pgorm gives one,
> fits PostgreSQL's 63-byte identifiers; its label, the category of data
> subjects a record or a policy names, by default its name; and its layer,
> the schema the generated layer lives in, `pgorm_personal` by default, which
> a statement's gate reads the subject's choices from (`personal.gated`), so
> it is the subject's to know and not only the inventory's. The `ValueType`
> derive MUST pass over the `subject(..)` key and the `Subject` derive over
> `ValueType`'s keys.
>
> A field of a model whose type is a subject `S`, or an `Option<S>`, is a
> subject column of `S`: its row is linked to the person its value
> identifies, which the derive learns from the type's `Subject`
> implementation, however the type is spelled, so nothing is written on the
> field. A row whose subject column is `NULL` is linked to nobody by it, and
> an array of a subject's values links no row. A subject's home table is the
> inventory's table whose primary key is one subject column of it; a subject
> MAY have none, as one an external identity provider identifies has none.

A scope's columns are marked (`[spec:pgorm:def:scope.declare]`) because a
scope changes every statement on its table. A subject column changes nothing
pgorm builds, and says whom its row is about wherever it stands, a foreign key
as much as a primary key, so its type is the whole declaration.

> [spec:pgorm:def:personal.recipient]
> `#[derive(Recipient)]` on a unit struct MUST implement `Recipient`: a
> recipient, or a category of recipients, the data is disclosed to. Its keys
> are `name`, by default the type's name in snake_case; `label`; `kind`, one
> of `Processor`, a party processing the data on the program's behalf,
> `Controller`, one deciding its own purposes, and `ThirdParty`, any other;
> and `countries = ["..", ..]`, each the ISO 3166-1 alpha-2 code of a country
> the recipient receives or holds the data in, a code no country holds
> refused. `kind` and `countries` are required. The program's own hosting,
> where another party provides it, is a recipient of kind `Processor`, so
> every place the data goes is a recipient's country, and which country is a
> transfer, and what a transfer needs, is each regime's fact on the
> recipient: a country is outside one law's territory and inside another's.

> [spec:pgorm:def:personal.activity]
> `#[derive(Activity)]` on a unit struct MUST implement `Activity`: a
> processing activity, one entry of a record of processing. Its keys are
> `name`, its identifier in the catalog and the reports, by default the
> type's name in snake_case; `label`; `purposes = ["..", ..]`, the purposes
> it processes data for, at least one; `recipients = (Path, ..)`, the
> `Recipient`s it discloses the data to; `gate`, whether a subject's choice
> gates it (`personal.gate`): `opt_out`, processed unless the subject opted
> out, `opt_in`, processed only once the subject opted in, or `none`;
> `automated_decisions = ["..", ..]`, the kinds of decision a program makes,
> or substantially informs, with the activity's data that could
> significantly affect a person's rights or interests, empty for none;
> `when_restricted = continue`, which keeps the activity processing a
> restricted subject's data (`personal.restriction`), stopping it by default;
> and `processor`, which says the program performs the activity as a
> processor on behalf of the customer the data's scope names
> (`personal.processor-report`), as controller by default. `purposes`,
> `gate` and `automated_decisions` are required: each is a choice about the
> data, a gate's above all, since processing a subject did not choose is off
> by default only where the program says it is, and a default would be a
> choice the program did not make. The derive MUST implement `ScopeContext`
> for the activity, a context holding the activity and no scope
> (`personal.gated`). A regime adds its facts beside these
> (`personal.regime`).

> [spec:pgorm:def:personal.hold]
> `#[derive(Hold)]` on a unit struct MUST implement `Hold`: a reason a
> category's fields are kept past a subject's erasure until their period
> ends, a tax law's retention or a pending claim. Its keys are `name`, by
> default the type's name in snake_case, and `label`, which the reports and
> the erasure report name it by. A hold is a reason and nothing else: the
> period is its category's (`personal.retention-clock`), and what the reason
> is under a law, a GDPR ground, a CCPA exception or an Australian law
> requiring the record kept, is each regime's fact on it.

> [spec:pgorm:def:personal.classification]
> `#[derive(Classification)]` on a fieldless enum MUST implement
> `Classification`: the program's classification scheme, each variant one
> of its levels, ranked in the order they are written, lowest first. Its
> keys are the scheme's `name`, by default the enum's name in snake_case,
> and on each variant its `name`, by default the variant's in snake_case,
> and `label`. pgorm fixes no levels and gives none a meaning: `Public`,
> `Internal`, `Confidential` and `Restricted` are one organisation's
> scheme, and its rank orders the reports and nothing else.

> [spec:pgorm:def:personal.category]
> `#[derive(PersonalData)]` on a unit struct MUST implement `PersonalData`
> and `DataCategory`: a category of personal data, shared by every field
> that names it, each relating to a subject. Its keys are `name`, by default
> the type's name in snake_case, and `label`; `activity`, the activity
> processing it, or a parenthesised list of several; `retain`, how long its
> fields are kept: `until_erasure`, until the subject is erased or the
> program deletes the row, or `retain(for = <period>, from = <field>)`, a
> period of `days(n)`, `months(n)` or `years(n)` with `n` positive, counted
> from a clock (`personal.retention-clock`); `erase`, what erasing one of
> its fields does (`personal.erasure`): `null`, `replace(<literal>)`,
> `pseudonymise` or `delete_row`; `hold`, the `Hold` its fields are kept
> past a subject's erasure for until their period ends; `level`, the
> variant of the program's `Classification` it is classified at, written as
> its path, `Level::Restricted`; `source`, where its data comes from:
> `subject`, the default, for what the subject gave or their use of the
> service recorded, `derived`, for what the program inferred from other data
> (`personal.derived-consent`), or `third_party("..")`, naming the source;
> and `anon`, a PostgreSQL Anonymizer masking rule (`personal.anonymizer`).
> `activity`, `retain` and `erase` are required: each is a choice about the
> data, and a default would be a choice the program did not make.

> [spec:pgorm:def:personal.classified]
> `#[derive(ClassifiedData)]` on a unit struct MUST implement `DataCategory`
> alone: a category of classified data that relates to no subject, a
> credential's hash, a card number held under PCI DSS, a contract's price.
> Its keys are `name`, `label`, `level`, `anon` and `erase` as a personal
> category's, and `retain`: `until_deleted`, until the program deletes the
> row, or `retain(for = <period>, from = <field>)`. `retain` and `erase` are
> required. A classified field has no subject, so no export, erasure, gate
> or purpose reaches it; the sweep, masking, the catalog, the comments, a
> scope's export and disposal, the access record and the Anonymizer labels
> treat it as they treat a personal one, and no regime reads it. A value
> that must never be shown is a `Redacted<T>` as well
> (`personal.not-secret`).

> [spec:pgorm:def:personal.field]
> In the composite `Entity` derive a field keyed `#[pgorm(personal =
> Category)]` MUST declare its column personal data of that category, and
> one keyed `#[pgorm(classified = Category)]` classified data of a
> `ClassifiedData` category, its type kept as written in both
> (`personal.not-secret`). A personal field's subjects are found from its
> row by its link: the row's one subject column when it holds one, and
> otherwise the link `of` names. `of = <field>` names a subject column of the
> same model; `of = via(path::Entity)` the subject of the row in that entity
> a belongs-to relation of the model reaches, a row that MUST itself link
> exactly one subject; `of = any(<link>, ..)` relates the field to each
> subject its links name, exporting it to each and erasing it when any of
> them is erased; and `of = all(<field>, ..)` relates it to each subject
> its subject columns name, exporting it to each and erasing it only when
> the last of them is erased (`personal.erasure`). `of` on the container
> sets it for every personal field of the model that gives none. A subject
> column MAY itself be personal, naming the category whose erasure detaches
> or deletes its row, its subject its own value: a person's link to a row is
> personal data too, as an enrolment's `educator_id` is. `personal_label =
> ".."` names a personal or classified field in exports and the reports, by
> default the category's label and the field's name, `CV answer:
> qualifications`.

So `message.body`, its sender's words, is `#[pgorm(personal = MessageBody,
of = sender_id)]`: the row holds two subject columns of one subject, and only
the field knows which person it belongs to. A message's export reaches its
sender, and erasing the sender erases it; its recipient's own link to the row
is `recipient_id`, which may name a category of its own. A joint note between
a student and a teacher is `of = all(student_id, teacher_id)`, each a nullable
link personal in a category that erases to `NULL`: either may ask for it, and
it is gone once both are.

`any` takes a `via` link beside subject columns, since it erases the field on
any one subject's erasure and needs to know nothing of the others; `all` takes
subject columns of its own row alone, since it learns who is gone from the
links its row holds, which each erasure detaches, and a `via` link's subject
is detached on another row, by another table's erasure, in an order this row's
does not control. Either takes links of different subjects, `any(student_id,
teacher_id)`, since a field relating to two people does not need them to be
the same kind of person: each subject's functions reach the field by its own
link, and nothing else of the field depends on whose the others are.

> [spec:pgorm:req:personal.retention-clock]
> A category retained for a period MUST count it, on each row, from the
> row's clock: the model's field keyed `#[pgorm(retain_from)]` when it has
> one, the clock of every timed category on the model, and otherwise the
> field the category's `from` names. A clock MUST be a date, a timestamp or
> a timestamp with time zone, or an `Option` of one. A row whose clock is
> `NULL` has not started its period and is not swept, so a category kept for
> six years after a contract's end waits for the end. A model holding a
> field of a timed category, personal or classified, without a clock, which
> neither has a `retain_from` field nor the field the category's `from`
> names, a category naming no `from` included, MUST NOT compile, and neither
> MUST a model with two `retain_from` fields. A category retained
> `until_erasure` or `until_deleted` has no clock.

The period is the category's, since the category is the unit of a retention
policy; the clock is the table's, since only the table knows when its row
began. A category names the field most tables keep it in, `created_at`, and a
table keeping it elsewhere says so once.

> [spec:pgorm:sem:personal.erasure]
> Erasing a personal or classified field MUST do what its category's `erase`
> says: `null` writes `NULL`; `replace(v)` writes `v`; `pseudonymise`
> writes the value's keyed pseudonym (`personal.pseudonymise`), leaving
> `NULL` as it is; and `delete_row` deletes the row, whose reason to exist
> was the field. On one row each field is erased by its own category, and a
> row any of whose erased fields' categories deletes it is deleted rather
> than updated. A subject's erasure MUST NOT erase a field of a held
> category while its row's period runs: the field is kept and reported
> (`personal.erase`), and the sweep erases it when the period ends
> (`personal.sweep`).
>
> A subject's erasure MUST erase a field linked by `any` when one of its
> links names the subject. A field linked by `all` it MUST erase only when
> the row's every link of the `all` is `NULL` once the subject's own links
> on the row are erased, each such link being personal in a category that
> erases to `NULL`; otherwise the field is kept and reported as shared,
> naming the links still holding a subject, which is not a hold and ends
> with the last of them. A shared field of a held category that the last
> erasure reaches is held as any other.
>
> Whoever holds the key can test a guessed value against a pseudonym, so
> pseudonymised data stays linked to its subject, and the laws pgorm has
> regimes for still count it personal data. So pgorm MUST report a
> pseudonymised field as pseudonymised, never as erased, and `pseudonymise`
> is for a field whose equality must outlive its subject, a join's or a
> count's, not a way to anonymise or de-identify it.

> [spec:pgorm:req:personal.no-personal-data]
> A model whose table links a subject, by a subject column or by a
> belongs-to relation into a subject's home table, and that holds no
> personal field MUST say so with `#[pgorm(no_personal_data)]` on its
> container: the one line by which a program records that it reviewed the
> table and holds nothing in it personal beyond the link. Without it the
> table is a gap (`personal.completeness`); beside a personal field it MUST
> NOT compile. A classified field does not count as personal: a table
> linking a subject and holding classified fields alone says
> `no_personal_data` too. The table's columns are recorded as reviewed
> (`personal.catalog`), so a column added later changes the generated layer
> and is reviewed when its file is frozen (`personal.drift`).

> [spec:pgorm:req:personal.checks]
> What the declarations cannot mean MUST NOT compile, each refusal worded by
> pgorm, naming the model, the field and the category it reads, and each
> held by a compile-fail snapshot:
>
> - a `personal` key naming a type that is not `PersonalData`, a
>   `classified` key naming one that is not `DataCategory` or that is
>   `PersonalData`, an `of` naming a field that is not a subject column, and
>   an `of = via(E)` whose `E` the model is not `Related` to;
> - a personal field of a row holding no subject column and given no `of`,
>   and one of a row holding two or more subject columns, of one subject or
>   of several, given no `of`; and an `of` on a classified field;
> - an `any` or an `all` of fewer than two links or naming one link twice; a
>   `via` in an `all`; and a link of an `all` that is not nullable, or not
>   personal, or personal in a category that does not erase to `NULL`, a
>   `delete_row`, `replace` or `pseudonymise` link among them, since each
>   erasure must detach its own link for the last to find the others gone;
> - a field of a `null` category whose column is not nullable; of a
>   `replace` category whose literal does not convert into the field's type,
>   or whose column is unique, since every erased row would hold the one
>   value; and of a `pseudonymise` category whose column is not text;
> - a personal or classified key on a field that is `ignore`d, generated,
>   immutable (`[spec:pgorm:req:scope.immutable]`, a scope column's
>   included) or part of the primary key, unless its category deletes the
>   row, since erasure cannot write the column;
> - a subject column personal in a category that replaces or pseudonymises,
>   and a subject column classified;
> - `personal` or `classified` twice on one field or both on one, a timed
>   category's field without a clock (`personal.retention-clock`), and
>   `no_personal_data` beside a personal field (`personal.no-personal-data`);
> - an activity without a purpose, a `gate` or `automated_decisions`; a
>   recipient without a `kind` or `countries`, or naming a country code no
>   country holds; a category with a `hold` and no timed `retain`; a `level`
>   naming something that is not a variant of a `Classification`; and a
>   subject's, recipient's, activity's, hold's, category's, scheme's or
>   level's name pgorm would not take (`personal.subject`).
>
> A derive cannot see another's declaration, so a refusal reading one, a
> category's strategy from a model's field or a hold's presence from a
> category, MUST be a constant the compiler evaluates as the crate compiles,
> its message the derive's own.

> [spec:pgorm:def:personal.as-data]
> The declarations MUST also be data a program can build as it runs, as
> scopes are (`[spec:pgorm:def:scope.declare]`): `SubjectDef`,
> `RecipientDef`, `ActivityDef`, `HoldDef`, `ClassificationDef` and
> `CategoryDef`, the last personal or classified, hold a subject, a
> recipient, an activity, a hold, a scheme and a category with the keys their
> derives take, each derive's trait giving its own, and each of the
> recipient's, the activity's, the hold's and a personal category's regime
> facts (`personal.regime-facts`); a column's part is its `ColumnDef`'s,
> `subject` for a subject column, `personal` with the category and the
> `Link` its subjects are found by for a personal one, `classified` with the
> category for a classified one, and `retain_from` for a clock; and a
> `TableShape` (`[spec:pgorm:sem:schema.from-shape]`) records
> `no_personal_data` and `gated`. `TableShape::of::<E>()` MUST carry an
> entity's, so an entity and a table described as data reach an inventory by
> one path. What `personal.checks` and a regime's checks refuse at compile
> time a shape MUST be refused for when it reaches an inventory
> (`personal.inventory`), in the same words, since a shape built as the
> program runs has no compile time to be refused in.

## Regimes

A law is a vocabulary laid over the declarations: the GDPR asks each activity
for a lawful basis, the CCPA asks each category for its statutory category,
the APPs ask each activity whether it is a primary purpose of collection. The
laws do not share their vocabularies, they change on their own calendars, and
one program answers to several; so each is a regime, a crate of its own that
pgorm's core does not depend on, and the core holds only what every law reads
alike.

> [spec:pgorm:def:personal.regime]
> A regime MUST be a type implementing `pgorm::personal::Regime`, whose
> `NAME`, of lowercase letters, digits and `_`, names it in the catalog, the
> reports and its facts, in a crate of its own that depends on pgorm. It adds
> facts to recipients, activities, personal categories and holds through
> derives and an attribute namespace of its own, `#[derive(Activity,
> gdpr::Activity)] #[gdpr(basis = Contract)]`, each implementing `Under<R>`
> for the declaration; checks them (`personal.regime-checks`); and writes
> reports from an inventory, an export and an erasure report
> (`personal.regime-reports`). A subject and a classified category carry no
> regime's facts: a regime that needs facts on a subject is a change to this
> chapter. pgorm's own regimes are crates of its workspace beside the
> others, and a regime any other crate writes reaches an inventory by the
> same trait.

> [spec:pgorm:def:personal.regime-facts]
> A declaration's facts under a regime MUST be data as well as types:
> `Under<R>` gives them as one JSON object, its keys the regime's and their
> order its own, written the same on every machine, and a `RecipientDef`,
> an `ActivityDef`, a `HoldDef` and a personal `CategoryDef` hold a map from
> regime name to that object, so a declaration built as the program runs
> carries them as a derived one does (`personal.as-data`). A regime MUST read
> its facts back from that object, refusing one it cannot read in the words
> its derive refuses the declaration in, so a binding or a shape gives a
> regime its facts as JSON and is refused as Rust is. A regime's own traits
> MAY carry its facts typed as well, for its derives' constant checks.

> [spec:pgorm:req:personal.regime-checks]
> An inventory MUST name the regimes it applies as a type,
> `Inventory::<(Gdpr, Ccpa)>::new()`, `Inventory::new()` applying none, and
> `entity::<E>()` MUST NOT compile when a recipient, an activity, a personal
> category or a hold that `E`'s personal fields reach, through their
> categories and the categories' activities, holds and the activities'
> recipients, lacks one of those regimes' facts, refused by
> `#[diagnostic::on_unimplemented]` on `Under<R>` in pgorm's words,
> `` `Teaching` declares no facts of the regime `Ccpa` ``, naming the
> declaration and the regime. A regime's derive MUST refuse at compile time
> what its own facts cannot mean, in its own words, and a refusal reading
> another declaration's facts, a category's from its activities', or the
> core's keys on the same declaration, an activity's `gate` among them, MUST
> be a constant the compiler evaluates as the crate compiles, as a core one
> is (`personal.checks`). What only the whole inventory shows, `Regime::check`
> MUST be given at `build()`, which refuses with each regime's refusals,
> named by regime, in `PersonalError::Declaration`. A shape reaching an
> inventory MUST be refused for a missing regime's facts, and for what a
> regime's derive refuses, at `build()`, in the same words.

The compile-time refusal is the leaf trait's: the bounds walk a tuple of an
entity's categories, a tuple of each category's activities and its hold, a
tuple of each activity's recipients, and a tuple of regimes, and rustc names
the first `Under<R>` it cannot find, worded by its `on_unimplemented`, only
when no impl on the way is marked `#[diagnostic::do_not_recommend]`; with one
marked, it stops at the tuple and names no declaration.

> [spec:pgorm:req:personal.regime-sql]
> A regime MUST NOT write SQL: nothing a regime gives reaches a file pgorm
> writes, a statement pgorm sends or a function the layer creates, but its
> facts as JSON, which the core writes as literals of its own
> (`personal.catalog`). The layer's functions are the core's alone, so the
> functions a role is granted are the same under every regime, and a
> regime's release cannot change what a frozen file holds but by changing
> its facts, which the drift test then shows (`personal.drift`).

> [spec:pgorm:def:personal.regime-reports]
> A regime's reports MUST be values it computes from an `Inventory`, a
> `SubjectExport` or an `ErasureReport` and the facts they carry, and from
> what the program supplies that no declaration holds, a customer's name
> among it, and nothing else: a record of processing, a processor's record, a
> notice's or a policy's facts, the fields a subject may take elsewhere. Each
> MUST implement `serde::Serialize` and `Display`, the latter Markdown, as
> the inventory report does (`personal.report`), and holds what the
> declarations say and what the program supplied, and nothing the
> organisation alone knows. Reports computed from data alone are what a
> regime written in a binding's language writes too
> (`[spec:pgorm:req:bindings.personal-regimes]`).

> [spec:pgorm:sem:personal.regimes-several]
> Several regimes MUST apply to one inventory independently: each reads its
> own facts and no other regime's, a declaration carries any number of
> regimes' facts, and an inventory checks, catalogs and reports those of the
> regimes it names and no others, so a library's declarations may carry facts
> for regimes a program does not apply. Two regimes of one name in an
> inventory MUST be refused by `build()`.

## The inventory

Rust has no list of a program's types, so a program lists its entities once,
as it lists its migrations. The completeness check finds what the list holds
and cannot account for, and `verify` finds a table the list forgot, from the
database.

> [spec:pgorm:def:personal.inventory]
> `Inventory::<R, Cx>::new()` MUST start an empty inventory under the
> regimes `R` (`personal.regime-checks`) and the context `Cx`, `NoContext`
> by default, whose scopes its functions are held to
> (`personal.scoped-functions`); `entity::<E>()`, bounded by
> `ScopedIn<Cx>` (`[spec:pgorm:req:scope.compile]`), so a scoped entity
> joins only an inventory whose context holds its scopes, refused in the
> entity's own words, and `shape(TableShape)` add a table to it, a shape's
> scopes refused at `build()` when `Cx` does not hold them. `build()` MUST
> return the `Inventory` or refuse it with
> `Error::Personal(PersonalError::Declaration)` naming what it refuses,
> before anything is generated or sent: an inventory naming no function
> security (`personal.function-security`) or no evidence retention
> (`personal.evidence`); a table added twice; two subjects, recipients,
> activities, holds or categories of one name; subjects of two layers;
> categories levelled by two classification schemes; a subject with two home
> tables; a table scoped by a scope written by hand
> (`[spec:pgorm:def:scope.written]`), whose condition is pgorm-query's and
> no generated function can hold; a `via` whose relation is not a belongs-to
> of its table, whose target the inventory lacks, or whose target does not
> link exactly one subject; a pseudonymised column declared shorter than a
> pseudonym (`personal.pseudonymise`); a table holding fields of one
> subject's held category beside a category of the same subject that deletes
> the row; a cycle among the belongs-to relations of the tables erasure, the
> sweep or a disposal deletes from; a belongs-to relation into a table
> erasure, the sweep or a disposal deletes from whose `on_delete` is
> `Restrict`, `NoAction` or unset, since a row erasure leaves would reference
> a row it deletes; under `restrictable()`, a table holding a personal field
> that is not gated (`personal.restriction`); and what a regime's `check`
> refuses. A relation is exempt when every row it references from is deleted
> first by the same erasure: its column is the subject column through which
> its table's fields of a category deleting the row, with no hold, are
> erased. The sweep and a disposal have no such exemption, since their rows
> go by their clocks or their scope and not by a subject.
>
> `functions(security)` sets the layer's function security, `evidence(..)`
> the retention of its records (`personal.evidence`),
> `pgcrypto_schema(name)` the schema pgcrypto's functions are called in,
> `public` by default, `restrictable()` the restriction of processing
> (`personal.restriction`), and `access_record(role)` the role the access
> record grants to (`personal.access-record`). The declarations are compiled
> in every build, since the `Entity` derive asks of every field whether it is
> personal; the inventory is compiled with the `with-json` feature, which is
> on by default.

> [spec:pgorm:req:personal.completeness]
> `Inventory::completeness()` MUST list, as `Gap`s, what the inventory holds
> and cannot account for: a table that links a subject, by a subject column
> or by a belongs-to relation into a subject's home table, and holds neither
> a personal field nor `no_personal_data`; a belongs-to relation into a
> subject's home table whose column is not of the subject's type, which
> links the row to a person while its type says nothing of it; and, where
> any category names a `level`, a category naming none, since a scheme
> levels all of the data or says nothing of what it leaves out. An empty
> list is what a program's test asserts. A column added to a table that
> links a subject is not a gap: it changes the layer, and the drift test
> asks for a new file (`personal.drift`), whose review is the column's. A
> table the inventory lacks is `verify`'s to find (`personal.verify`).

This replaces marking every column that is not personal. Only a personal or
classified field is marked; a table with none says so once; a column added
later reaches review through the drift test rather than passing silently as
not personal.

## The database layer

The code is the source of truth, and the database holds a generated copy of
it: a catalog, the columns' comments, the records of choices and disclosures,
and the functions that export, erase, record, sweep and dispose. One generator
writes it into a migration file frozen as any other generated DDL is
(`[spec:pgorm:def:migration.frozen]`), and the API calls its functions rather
than building statements of its own.

> [spec:pgorm:def:personal.catalog]
> The layer MUST create in its schema the catalog tables `regimes` (`name`,
> one row for each regime the inventory applies), `classification`
> (`scheme`, `level`, `label`, `rank`), `subjects` (`name`, `label`, the
> home table's `home_schema` and `home_table`, and `key_type`), `recipients`
> (`name`, `label`, `kind`, `countries`, `facts`), `activities` (`name`,
> `label`, `purposes`, `recipients`, `gate`, `automated_decisions`,
> `when_restricted`, `processor`, `facts`), `holds` (`name`, `label`,
> `facts`), `categories` (`name`, `label`, `personal`, whether it relates to
> a subject, `activities`, `level`, `retain_for`, an `interval`, `NULL` for
> until erasure or deletion, `retain_from`, `erasure`, `replacement`,
> `hold`, `source`, `facts`), `scopes` (`name`, the parameter each function
> takes it as, and each table's column holding it), `columns`, a row for
> each column of each table of the inventory that links a subject or holds a
> personal or classified field, with its `table_schema`, `table_name` and
> `column_name`, the `subject` it identifies if it is a subject column, its
> `category`, `link` and `label` if it is personal or classified, and
> whether it is its row's `clock`, and `layer`, one row holding the layer's
> `digest` (`personal.frozen`) and its function security. Each `facts` is a
> `jsonb` object from the name of each regime the inventory applies to the
> declaration's facts under it (`personal.regime-facts`). Each file MUST
> create the tables where they are not and replace their rows whole, so the
> catalog states the declarations its file was frozen from and no other. A
> column the catalog lists with neither a subject nor a category is one the
> program reviewed and holds not personal (`personal.no-personal-data`). The
> catalog grants nothing: it is documentation the database's own tools can
> read, and who reads it is the program's grant.
>
> A personal or classified column's comment, as its `ColumnDef` gives it,
> MUST be the comment it declares, if any, followed by a line of its
> classification, `personal data: cv_answer of educator; classified
> restricted; erased by delete_row; kept until erasure` or `classified data:
> api_token; classified restricted; erased by null; kept 90 days from
> created_at`, its level's clause absent where its category names none, so
> `Schema::create_comments_from_entity`
> (`[spec:pgorm:sem:schema.from-entity]`) writes the label wherever it writes
> comments, and the layer MUST write the same comment on each such column.

> [spec:pgorm:req:personal.function-security]
> An inventory MUST name its functions' security, `functions(Definer)` or
> `functions(Invoker)`, with no default, since it decides who the database
> lets a function reach. Under `Definer` each generated function MUST be
> `SECURITY DEFINER`, so that a role granted `EXECUTE` on it exports, erases
> or records without privileges on the tables, as a support role in `psql`
> does, and the tables' row-level security is the owner's to bypass or not;
> under `Invoker` each MUST be `SECURITY INVOKER`, so it runs with its
> caller's privileges and under the caller's row-level security, the catalog
> and the records included, which a multi-tenant database whose roles are
> tenants relies on. In both, each function MUST set its `search_path` to
> `pg_catalog, pg_temp` and name every object it touches by its schema, as
> PostgreSQL's documentation advises for such a function; and its file MUST
> `REVOKE ALL ON FUNCTION .. FROM PUBLIC` after creating it, since
> PostgreSQL grants `EXECUTE` to `PUBLIC` by default, and a definer's erasure
> open to every role lets any of them erase anyone. Granting `EXECUTE` is the
> program's, as every role's privileges are. A file MUST create each function
> with `CREATE OR REPLACE`, which keeps its owner and its grants; a
> function's signature is fixed by its subject's name, its key type and the
> inventory's scopes, so a later file replaces it rather than adding
> another. A function no longer declared MUST be dropped by the file, its
> grants with it; a changed security is a new file, which replaces every
> function.

> [spec:pgorm:sem:personal.scoped-functions]
> An inventory whose context holds scopes MUST give each function, after its
> subject's key, one parameter per column scope the context holds, in the
> order of their names, typed as the scope's column, then an `every text[]
> DEFAULT '{}'` naming the scopes the call reaches every value of; a `NULL`
> scope argument the `every` does not name MUST raise before anything is
> read or changed, with SQLSTATE `22004`, so a caller in `psql` reaches every
> tenant only by saying so. Every statement in the function MUST be held to
> the scope columns: a table scoped by a scope the call holds a value of is
> read and changed only on its rows holding that value, and a table not
> scoped by such a scope, an unscoped table among them, is outside the
> call's reach and neither read nor changed, its rows reported as kept
> outside the context (`personal.erase`). Under `every` of each scope the
> inventory holds, every table is within reach. The records a function
> writes (`personal.choices`, `personal.disclose`) hold the call's scope
> values, `NULL` for a scope under `every`.

A scope value names one customer's data, so a table holding no column of that
scope is no customer's: a shared table of logins, or a global table of the
people a platform serves. An erasure under one customer cannot erase what the
others' processing rests on, and refusing it would make every customer's
erasure impossible on a platform with one shared table, so the shared table is
reported as kept and left to an erasure under `every`, the platform's as its
controller.

> [spec:pgorm:sem:personal.export-function]
> For each subject the layer MUST create `<layer>.export_<subject>(id <key
> type>, <scopes>) RETURNS jsonb`, `STABLE`, which reads, for the person `id`
> identifies, within the call's reach, every row of every table holding a
> personal field of the subject, by the field's link, a `via` relation's and
> each link of an `any` or an `all` included, and returns the export
> `personal.export` describes: each row's primary key and each of the
> subject's personal fields on it, held categories' included, with the
> catalog's entry for each category, activity, recipient and hold those
> fields name, their facts included; the subject's choices
> (`personal.choices`) and disclosures (`personal.disclose`). A row holds a
> subject's field only by that field's link, so a message's body is exported
> to its sender, whom its `of` names, and not to its recipient. A classified
> field is in no export.

> [spec:pgorm:sem:personal.erase-function]
> For each subject the layer MUST create `<layer>.erase_<subject>(id <key
> type>, <scopes>, key bytea DEFAULT NULL) RETURNS jsonb`, `VOLATILE`, which
> erases every personal field of the person `id` identifies within the
> call's reach as `personal.erasure` says, inside the transaction of the
> statement calling it, so all of it happens or none. It MUST first lock the
> subject's home row `FOR UPDATE`, where the subject has a home table, under
> every scope and every context alike, so that a row inserted referencing
> it, whose foreign-key check takes `FOR KEY SHARE` on it, waits for the
> erasure's transaction to end; then erase table by table, each before every
> table it references through a belongs-to relation of the inventory, so a
> row is deleted before the row it references, a row's own links of an
> `all` before the field they decide; and touch only rows with something
> left to erase, so a second erasure of the same person changes nothing and
> reports nothing. It MUST then append an `erased` entry to the subject's
> choices under the call's scopes (`personal.evidence`). It returns the
> report `personal.erase` describes, of counts, categories, holds, links and
> dates, never a value or a key; rows the database deletes by a foreign
> key's `CASCADE` are the database's, and the report does not count them. A
> call for a subject one of whose categories pseudonymises, given no key,
> MUST raise before anything changes, with SQLSTATE `22004`.

The home row is locked under every context because the lock decides only the
order of an erasure and the inserts racing it, never what is erased: a row a
customer's erasure would miss because it was inserted mid-erasure is that
customer's row, and the home row is the one lock every such insert takes,
whatever its scope. The price is that, for the length of one erasure's
transaction, other customers' inserts referencing the same person wait too.

> [spec:pgorm:req:personal.pseudonymise]
> A pseudonym MUST be the text `pseudonym:` followed by the 64 lowercase
> hexadecimal digits of the HMAC-SHA-256 of the value's UTF-8 bytes under the
> key, computed in the database by pgcrypto's `hmac(bytea, bytea, text)`,
> called in the inventory's pgcrypto schema, which a layer that pseudonymises
> creates the extension in with `CREATE EXTENSION IF NOT EXISTS`, under the
> privilege the server asks of it. A value already of that form MUST be left
> as it is, so erasing or sweeping twice never pseudonymises a pseudonym.
> Equal values under one key have equal pseudonyms, so a join or a uniqueness
> that held over the values holds over the pseudonyms; a column declared
> shorter than a pseudonym's 74 characters is refused by `build()`.
>
> The key is not pgorm's to keep. pgorm MUST NOT store it in the database,
> the catalog, a frozen file or anything else it writes, and MUST bind it as
> a parameter, never in a statement's text (`personal.key`). Keeping it apart
> from the rows is what makes the result pseudonymised: a key stored beside
> them would let whoever holds a dump test a guessed value against every
> pseudonym. Where the key lives, who may read it, and whether and how it
> rotates are the program's: a key changed between two erasures gives one
> value two pseudonyms, which pgorm does not reconcile, and a lost key undoes
> nothing already pseudonymised. A caller in `psql` writes the key into its
> statement's text, which the server logs wherever `log_statement` logs that
> statement.

> [spec:pgorm:req:personal.frozen+1]
> `Inventory::migration_file(name)` MUST return the layer as a
> `MigrationFile` (`[spec:pgorm:def:migration.frozen]`), its text opening
> with the line `-- pgorm: personal-data <digest>`; then, in order, the
> schema, the catalog, the records' tables and their indexes, the columns'
> comments, pgcrypto where the layer pseudonymises, the functions and their
> revocations, and the drop of the functions no longer declared; and closing
> with the line that writes the digest into the catalog's `layer` row. The
> digest MUST be the lowercase hexadecimal SHA-256 of the text between the
> opening line and the closing one, which holds everything the layer is but
> the digest itself, as no text can hold its own digest. The text MUST
> depend on the declarations, the regimes' facts, the function security,
> the context's scopes and the evidence retention alone, in an order they
> fix, the tables in the order of their names whatever order the inventory
> was given them in, so one inventory writes one file on every machine. A
> file is frozen once and never rewritten: a changed declaration is a new
> file, which replaces the layer whole, its records' tables kept with their
> rows.

> [spec:pgorm:req:personal.drift]
> `Inventory::check_frozen(dir)` MUST be the drift test. It reads the `.sql`
> files in `dir` as `SqlMigration::read_dir` does
> (`[spec:pgorm:req:migration.sql-file.read]`), takes the last, in the order
> the runner applies them, whose text opens with the personal-data line, and
> MUST refuse with `PersonalError::Drift`, naming that file, or none, and
> both digests, when there is none or its text is not the text
> `migration_file` writes now. It holds the frozen layer to the declarations
> as the codegen goldens are held to their sources: it reads files and
> connects to nothing, so it runs as a unit test, and it is answered by
> freezing a new file, never by editing the last. A program's test calling
> it fails whenever a subject, recipient, activity, hold, level or category,
> a regime's facts on one, a regime added or dropped, the function
> security, a scope, a personal or classified field, a link, a clock or a
> column of a table that links a subject changes without the file that
> carries the change.

## Export and erasure

Each call is one statement that checks the layer before it runs: the program
and the database must mean the same declarations, or neither claims to have
exported or erased anything. There is no way to call one past a drifted layer.

> [spec:pgorm:req:personal.export]
> `Inventory::export(&conn, &subject)`, on any `Connection`
> (`[spec:pgorm:def:read-only.traits]`), MUST call the subject's export
> function and return a `SubjectExport`: the subject's name, label and
> identifier; the layer's digest; the recipients, activities, holds and
> categories its fields name, each once, with every key it was declared with
> and its facts under each regime the inventory applies; table by table,
> each row's primary key and its fields, each with its field and column
> name, its label, its category and its value as JSON; the subject's choices
> as their history (`personal.choices`); and the disclosures recorded of the
> subject (`personal.disclose`). A request's purposes, categories,
> recipients, retention, source and automated decisions reach each field
> through its category, and what a regime makes of them, which fields a
> subject may take elsewhere among them, is its report on the export
> (`personal.regime-reports`). The export is the subject's own data: its
> `Debug` MUST mask every value, and serializing it (`serde::Serialize`)
> MUST write them, since handing them to the subject is what it is for.
>
> The call MUST be one round trip that compares the catalog's `layer` digest
> with the inventory's and calls the function only where they agree; a
> disagreement or a missing layer MUST be `PersonalError::Drift` naming
> both, nothing read, with no option to run anyway. A subject the inventory
> does not hold MUST be `PersonalError::UnknownSubject`, and a native Turso
> connection MUST be refused with the driver's unsupported-operation error,
> since the layer is PostgreSQL's.

> [spec:pgorm:req:personal.erase]
> `Inventory::erase(&conn, &subject)`, on a `ConnectionMut`
> (`[spec:pgorm:req:read-only.writes]`), MUST call the subject's erase
> function under the digest check `personal.export` makes, and return an
> `ErasureReport`: the subject, the digest, and table by table the rows
> deleted and updated, and for each field its category, its erasure and the
> rows it changed; for each held field its category, its hold, the rows held
> and the date the last of their periods ends, absent while one has not
> started; for each shared field the rows kept and the links still holding a
> subject; the tables kept outside the call's context
> (`personal.scoped-functions`); and the recipients the subject's data
> reached (`personal.recipients`). A pseudonymised field is reported as
> pseudonymised. The function runs inside the transaction of the statement
> calling it, so on a `DatabaseTransaction` the erasure commits or rolls
> back with the program's own work, a record of the request among it. The
> erasure of a subject one of whose categories pseudonymises MUST be given
> the key, through `Inventory::key(&key).erase(..)`, and refused with
> `PersonalError::KeyRequired` before anything is sent when it is not.

> [spec:pgorm:req:personal.calls-for]
> Each call an inventory makes for a subject or a scope, `export`, `erase`,
> `opt_out`, `opt_in`, `restrict`, `unrestrict`, `disclose`, `recipients`
> and `sweep`, MUST have a form ending in `_for` taking a context first,
> `export_for(&conn, &cx, &subject)`, which passes the context's scope
> values to the function and names under `every` each scope the context
> holds under `Every<S>`. The `_for` forms MUST be bounded by the
> inventory's context being covered by the call's, each scope `Cx` holds
> held by `cx`, and the forms taking none MUST exist only on an inventory
> whose `Cx` is `NoContext`, so on an inventory over scoped entities a call
> taking no context does not compile, refused in pgorm's words naming the
> inventory's scopes and pointing to the `_for` forms. `Every<S>` reaches
> every customer, for a platform acting as the controller of its own
> processing. These forms are how a processor gives each customer the means
> to answer its own subjects (ISO/IEC 27701 A.2.3.2): an erasure, an export
> or a choice made under the customer's context reaches that customer's
> data and no other's.

> [spec:pgorm:req:personal.key]
> `PseudonymKey::new(bytes)` MUST refuse a key shorter than 32 bytes with
> `PersonalError::KeyTooShort`, and hold the key so that nothing of pgorm's
> prints it: its `Debug` prints `<redacted>`, and it has no `Display`,
> `Deref` or `Serialize`. `Inventory::key(&key)` MUST lend a view whose
> `erase`, `sweep` and `dispose_scope` bind it to the function as a `bytea`
> parameter, and pgorm MUST NOT keep it past the call
> (`personal.pseudonymise`).

> [spec:pgorm:req:personal.verify]
> `Inventory::verify(&conn)` MUST read the database's catalogs and return
> the `Gap`s the inventory cannot see alone: a layer missing, or holding
> another digest, which a deployment whose migrations are behind or ahead of
> the program shows; a table outside the layer's schema with a foreign key
> into a subject's home table that the inventory lacks; a personal or
> classified column the database lacks or holds under another type; a
> foreign key into a table erasure, the sweep or a disposal deletes from
> that the inventory's relations do not declare, or declare with another `ON
> DELETE` action, since `build`'s order and refusals were computed from the
> relations; pgcrypto missing from its schema where the layer pseudonymises;
> and, where the inventory names an access record's role, what
> `personal.access-record` says the server must hold and does not. Beside
> `completeness()`, an empty list is what a program's test against a
> database migrated to its head asserts.

## Choices and gates

A subject's choice is theirs to make and the program's to keep: a consent
given, a consent withdrawn, an opt-out of marketing, a restriction asked for.
pgorm records each as it is made and holds every statement to the latest.

> [spec:pgorm:def:personal.gate]
> An activity's `gate` MUST decide which subjects' data it processes:
> `opt_out`, every subject's but those whose choice for it is an opt-out;
> `opt_in`, only those whose choice for it is an opt-in, consent among such
> choices; and `none`, every subject's. A subject's choice for an activity is
> the latest entry for it in their choices (`personal.choices`) recorded
> under the statement's scope values, `NULL` standing for `every`, after the
> subject's latest `erased` entry under them; with no such entry they have
> made none. A withdrawal of consent is an opt-out of an `opt_in` activity,
> and an opt-in of an `opt_out` activity takes back an earlier opt-out. A
> container key `#[pgorm(gated)]` makes a table gated though none of its
> categories' activities is (`personal.gated`).

> [spec:pgorm:req:personal.choices]
> `Inventory::opt_out(&conn, &subject, Activity)` and `opt_in(..)`, and
> their `_for` forms, on a `ConnectionMut`, MUST call the layer's
> `<layer>.opt_out_<subject>(id <key type>, activity text, <scopes>,
> statement text DEFAULT NULL, by text DEFAULT NULL)` or `opt_in_<subject>`
> under the digest check, which appends an entry to the subject's choices
> and returns it; and `Inventory::choice(statement, by)` MUST lend a view
> whose calls record the statement or notice version the choice was made
> under and who made it, as the program states them. A call for an activity
> whose gate is `none` MUST be refused with `PersonalError::Ungated` before
> anything is sent. The result, a `ChoiceReport`, MUST hold the entry
> recorded, its time and sequence, and the recipients the subject's data
> reached under that activity (`personal.recipients`), to whom a withdrawal
> is passed on.
>
> The layer MUST keep each subject's choices in `<layer>.choices_<subject>`,
> append-only: each entry the subject's identifier, the call's scope values,
> a sequence, its time, its activity, `NULL` for a restriction's and an
> erasure's, its kind, `opt_in`, `opt_out`, `restrict`, `unrestrict` or
> `erased`, and the statement and who, as given; no function updates an
> entry, and only the sweep deletes one (`personal.evidence`). So a consent
> and its withdrawal are each kept as given and can be shown when asked, and
> a gate's latest entry is read through an index on the subject, the scope
> columns, the activity and the sequence.

> [spec:pgorm:req:personal.evidence]
> `Inventory::evidence(retain = <period>, hold = Hold)` MUST name how long
> the choices and the disclosure records are kept and the hold they are kept
> past an erasure for, with no default, since they are personal data kept to
> show what was done with personal data. The sweep MUST erase a disclosure
> record once its own time plus the period has passed, and a subject's
> choices for an activity, or their restrictions, once the latest of them
> under those scope values is that old, so a history is kept whole while it
> is in use. A subject's erasure MUST NOT delete their choices or their
> disclosure records: it appends `erased`, after which every gate reads the
> subject as having made no choice, and the report names the records kept,
> their hold and the date the period ends. A consent the subject gave cannot
> outlive the data it was given for, so it ends at the erasure, and an
> identifier that names a person again later starts with no choices made;
> what was consented and disclosed before stays shown, as the controller
> must show it (GDPR Art. 7(1)), until the period ends. A program that must
> keep a subject from being processed again after their erasure keeps a
> category of its own, a suppression list's, held as it chooses.

> [spec:pgorm:req:personal.gated]
> A table is gated when it holds a personal field whose category's
> activities include one gated `opt_out` or `opt_in`, through the category's
> activities or, for a `derived` category, the gates it carries
> (`personal.derived-consent`), or when its model says `#[pgorm(gated)]`.
> Every statement on a gated table MUST name the activity it runs for: its
> context MUST hold an activity, an activity being a context holding itself
> and `#[derive(ScopeContext)]` taking one field keyed `#[pgorm(activity)]`
> of an `Activity` type beside its scopes. The entity derive MUST write this
> into the entity's `ScopedIn` bound from the gate types its categories'
> activities declare, so the forms taking no context, and `_for` forms under
> a context holding no activity, do not compile on a gated entity, refused
> in the entity's own words: "`` `message::Entity` holds data whose
> processing a subject's choice gates, so a statement on it names the
> activity it runs for, which `{context}` does not ``".
>
> A read, an update and a delete under an activity MUST exclude every row
> linked to a subject whom the activity's gate does not let it process, by
> a link of a field of the activity's categories, an `any`'s and an `all`'s
> each, the row's subject columns and `via` relations read as the export
> reads them, the subject's choice read under the statement's scope values;
> and so MUST a join into a gated table, in its `ON`, and a pipeline from
> `from_for`, as a filter stage. An insert is not gated: it records data the
> program received, which the activity's later reads exclude. A gated table
> read under an activity that serves none of its categories MUST be refused
> with `ScopeError::Purpose`, naming the table and the activity, when the
> statement would run; and a join into a gated table by a form taking no
> context with `ScopeError::NoActivity`. The inventory's own calls, the
> export, the erasure, the choices, the disclosures, the sweep and a scope's
> export and disposal, are not statements under an activity and no gate
> excludes their rows. Raw SQL and pgorm-query used directly are outside
> every gate, as they are outside scopes (`[spec:pgorm:req:scope.raw]`).

> [spec:pgorm:req:personal.purpose]
> A statement under an activity MUST read and write only the personal
> fields whose categories serve the activity, in its projection, its
> conditions, its ordering, its joins' conditions and the values it writes;
> a classified field and a field that is not personal are outside purposes.
> The forms whose fields the types fix, a whole model's read through
> `find_for`, `graph_for` and their kin, a `PartialModel`'s, an
> `ActiveModel`'s `insert_for` and `update_for` under the fields it holds,
> MUST NOT compile when one of those fields' categories does not serve the
> context's activity, refused in pgorm's words naming the field, its
> category and the activity; a column list, a condition, an ordering and an
> active model's `Set` fields the types do not fix MUST be refused with
> `ScopeError::Purpose` when the statement would run, nothing sent. A
> statement under no activity is outside purposes, as a table that is not
> gated may be read under none.

Purpose limitation rides the activity a gated statement already names, so it
costs a gated statement nothing to name and catches what the gate alone
cannot: a statement naming an activity to pass a gate, and then reading a
field collected for another. A program holding one model's fields for several
activities reads each activity's share through a partial model, or names one
activity serving them all.

> [spec:pgorm:sem:personal.derived-consent]
> A `derived` category MUST carry the gate of each of its activities gated
> `opt_in`: under every activity serving it, not only its own, a statement
> reading or writing one of its fields MUST exclude the rows of a subject
> whose choice for each such activity is not an opt-in, so what was inferred
> under a consent is used by nothing once the consent is withdrawn. pgorm
> cannot know which consent a derived value was computed under, so it holds
> the value to all of them; a program whose inferences rest on separate
> consents declares a derived category for each.

> [spec:pgorm:req:personal.restriction]
> Under `restrictable()`, `Inventory::restrict(&conn, &subject)` and
> `unrestrict(..)`, and their `_for` forms, MUST call the layer's
> `<layer>.restrict_<subject>` and `unrestrict_<subject>`, which append a
> `restrict` or `unrestrict` entry to the subject's choices, and return a
> `ChoiceReport` naming the recipients the subject's data reached. While a
> subject's latest such entry is `restrict`, every statement under an
> activity MUST exclude their rows as a gate does, unless the activity says
> `when_restricted = continue`; storage continues, and so do the export,
> the erasure, the choices, the disclosures and the sweep. A restriction
> must reach every statement, so `build()` refuses a restrictable inventory
> holding a personal field on a table that is not gated, and a program
> gates each, by its activities or by `#[pgorm(gated)]`. Without
> `restrictable()` the layer has no restriction functions, and `restrict`
> and `unrestrict` MUST be refused with `PersonalError::NotRestrictable`
> before anything is sent.

## Disclosures

A recipient declared on an activity is where the data may go; a disclosure is
where a subject's data went, when and why. A program records each one it
makes, and pgorm names every recipient a subject's data reached whenever
something must be passed on.

> [spec:pgorm:req:personal.disclose]
> `Inventory::disclose(&conn, &subject, &Disclosure)`, and its `_for` form,
> on a `ConnectionMut`, MUST record that the subject's data of the
> categories the `Disclosure` names went to its recipient, calling the
> layer's `<layer>.disclose_<subject>(id <key type>, recipient text,
> activity text, categories text[], source text, authority text, <scopes>)`,
> which appends to `<layer>.disclosed_<subject>` an entry of the
> subject's identifier, the call's scope values, its time, the recipient,
> the activity it served, the categories' names, where the disclosure was
> made from and on what authority, as the program states them, and returns
> it. `Disclosure::new::<A, R>(categories)` MUST be refused with
> `PersonalError::Undeclared` before anything is sent when `R` is not one of
> the activity `A`'s recipients or a category is not one `A` serves. The
> record holds the categories' names and never a value, since it records a
> disclosure and is not a copy of it. A disclosure made by a recipient's
> standing access, a processor hosting every row, is the declaration's and
> is not recorded per subject.

> [spec:pgorm:req:personal.recipients]
> `Inventory::recipients(&conn, &subject)`, and its `_for` form, MUST return
> the recipients the subject's data reached: those recorded by a disclosure
> of the subject, each with its times and categories, and those the
> declarations give every subject's data to, the recipients of each activity
> serving a category the subject holds a field of, each with its kind and
> countries. An `ErasureReport` MUST hold the same for the categories the
> erasure reached, and a `ChoiceReport` for the activity, or for every
> activity when it restricts or unrestricts. These are whom a correction, an
> erasure, a restriction or a withdrawal is passed on to (GDPR Art. 19, CCPA
> §1798.105(c), ISO/IEC 27701 A.1.3.8); telling them is the program's.

## Retention

> [spec:pgorm:sem:personal.sweep]
> The layer MUST create `<layer>.sweep(batch integer, <scopes>, key bytea
> DEFAULT NULL) RETURNS jsonb`, which erases, by each timed category's
> strategy, personal and classified alike, its fields on every row within
> the call's reach whose clock plus its period lies before the transaction's
> time (`now()`, `current_date` against a date, `localtimestamp` against a
> timestamp without time zone), held categories' included, since a hold
> lasts only as long as the period; and the choices and disclosure records
> whose period has passed (`personal.evidence`): at most `batch` rows of each
> table and category a call, the tables in the order erasure takes them,
> touching only rows with something left to erase; and returns the rows it
> changed for each table and category, and whether any are left.
> `Inventory::sweep(&conn, batch)`, on a `ConnectionMut`, MUST call it under
> the digest check `personal.export` makes, under `every` of each of the
> inventory's scopes, on a scoped inventory as on any other, and
> `sweep_for(&conn, &cx, batch)` within the context's reach; each returns a
> `SweepReport` of the same, given the key through `key(&key)` where a timed
> category pseudonymises, as `erase` is. A category retained until erasure or
> until deletion is never swept. Scheduling the sweep is the program's: a
> task calling `sweep` until nothing is left, or pg_cron's `cron.schedule`
> where that extension is installed, which managed services offer or do not.

The sweep is the one call a scoped inventory makes without a context, since
its work is set by clocks and periods that are the same for every customer: a
sweep held to the customers who run it would leave expired rows of those who
never do, which is the storage limitation failing. `sweep_for` is for a role
or a customer that may reach only its own rows, under `Invoker` and row-level
security among them, and erases nothing the plain sweep would not.

## Customers

A program serving several customers from one database, each customer a scope's
value, is usually the processor of its customers' data and the controller of
little of it. What it owes each customer as processor is a record of what it
does for them and, when the contract ends, their data back and the rest gone.

> [spec:pgorm:req:personal.processor-report]
> `Inventory::processor_report(&[Customer])` MUST return a `ProcessorReport`
> of one section per `Customer` the program gives, each its name, its
> contact details and the context its data is held under, as the program
> states them, since no declaration holds them: the activities marked
> `processor`, each with its purposes, the categories it processes, their
> retention, its recipients, the processor's own processors among them, with
> their kinds and countries, and its automated decisions. It MUST implement
> `serde::Serialize` and `Display`, the latter Markdown, and is the
> declarations' share of the record a processor keeps per customer (ISO/IEC
> 27701 A.2.2.7); the security measures and the customer's instructions are
> the organisation's to add. A processor's marketing to a customer's
> subjects rests on their prior consent and is never a condition of the
> service (A.2.2.4), which an activity gated `opt_in` is.

> [spec:pgorm:req:personal.offboarding]
> `Inventory::export_scope(&conn, &cx)` MUST return a `ScopeExport` of every
> row, all its columns as JSON, of every table of the inventory within the
> context's reach, and the choices and disclosure records under its scope
> values, table by table, in the order erasure takes them, for the data's
> return to the customer or its transfer to another processor; and
> `Inventory::dispose_scope(&conn, &cx)`, on a `ConnectionMut`, MUST delete
> every such row and record, each table before every table it references,
> keeping only a held field's row while its period runs, its other personal
> and classified fields erased by their categories, and return a
> `DisposalReport` of the rows deleted, the fields kept and their holds, and
> the date the last of their periods ends. Each calls the layer's
> `<layer>.export_scope(<scopes>)` or `<layer>.dispose_scope(<scopes>, key
> bytea DEFAULT NULL)` under the digest check, and each MUST be refused,
> nothing sent, with a context holding a scope of the inventory under
> `Every`, and on an inventory with no scopes, since a scope's data is what
> each names. A disposal is the end of a contract (ISO/IEC 27701 A.2.4.3)
> and a product's removal of all a user's data (the CRA's Annex I); what the
> inventory does not hold, a table no subject links and no classified field
> marks, is the program's to remove.

## The inventory report

> [spec:pgorm:req:personal.report]
> `Inventory::report()` MUST return `InventoryReport`, the inventory as data
> no law shapes: the classification scheme and its levels in rank order;
> each subject with its label and home table; each recipient with its kind
> and countries; each activity with its purposes, recipients, gate,
> automated decisions and whether it continues under restriction and is
> performed as processor, and the subjects and categories whose fields it
> processes; each category, personal or classified, with its label, level,
> source, retention, erasure and hold, the tables and columns holding it and
> the gates it carries; each hold with the categories it keeps; the
> evidence's retention and hold; the function security and the scopes; and
> each declaration's facts under each regime the inventory applies. It MUST
> implement `serde::Serialize` and `Display`, the latter a Markdown document
> of one section per level, then per activity. It is what a regime's reports
> are computed from (`personal.regime-reports`), and the organisation's own
> evidence of its data map: the classification and labelling of ISO/IEC
> 27701's A.3.5 and A.3.6 and ISO/IEC 27001's Annex A 5.12 and 5.13, SOC 2's
> identification of confidential information, and the records of PII
> processing ISO/IEC 27701 A.1.2.9 asks of a controller, an activity's gate
> showing which processing is off until a subject turns it on (B.1.4.2). Like
> every report it holds what the declarations say and nothing the
> organisation alone knows; a declaration no field reaches is not in it,
> since what pgorm reports is the data the database holds.

## The access record

Most laws and standards that touch security ask for a record of who read or
changed the data that matters: ISO/IEC 27701's logging (A.3.25) and ISO/IEC
27001's, SOC 2's monitoring of system components, the audit controls of
HIPAA's security rule, and the CRA's requirement that a product record and
monitor access to or modification of data. Only the server sees every read,
pgorm's and every other client's, the layer's own functions included; a
trigger sees no read at all, and pgorm's statements are not the only ones.
pgAudit's object audit logging records a statement touching a relation when
its audit role holds a privilege the statement uses, and column privileges
narrow it to the statements touching those columns, so granting the audit role
exactly the classified columns records exactly the statements that touch them.
As with the Anonymizer, the extension is optional and many managed services do
not offer it, so the grants are a file of their own.

> [spec:pgorm:req:personal.access-record]
> `Inventory::access_record_file(name)`, on an inventory given
> `access_record(role)`, MUST return a `MigrationFile` opening with the line
> `-- pgorm: personal-data-audit <digest>`, then for each table holding a
> personal or classified column a `GRANT SELECT (..), INSERT (..), UPDATE
> (..) ON .. TO <role>` of those columns and a `GRANT DELETE ON .. TO
> <role>`, since a delete has no column to grant, the layer's records'
> tables among them; and a `REVOKE` of what an earlier file granted the role
> on a column no longer classified, so the role holds the inventory's
> columns and no others. A closing comment MUST state the configuration the
> record needs and pgorm does not set: `shared_preload_libraries` holding
> `pgaudit` and the extension created, `pgaudit.role` set to the role by a
> superuser, and `pgaudit.log_parameter` left `off`; and that object audit
> logging leaves `TRUNCATE` out, which only session logging's `write` class
> records. `Inventory::check_frozen_access_record(dir)` MUST hold the file to the
> declarations as `check_frozen` holds the layer (`personal.drift`). The
> role MUST be one that cannot log in, since it holds read grants on every
> classified column; pgorm creates no role.
>
> The record MUST NOT carry a value pgorm bound: pgorm's statements bind
> their values (`personal.mask-logs`), and `pgaudit.log_parameter`, off by
> default, is what keeps the bound parameters out of the audit line.
> `verify` (`personal.verify`) MUST report as gaps what it can read of this:
> the extension missing, `pgaudit.role` other than the role, the role
> missing or able to log in, and `pgaudit.log_parameter` on. What the record
> holds beside, a statement's text as its client sent it, values a client
> inlined among it, and who may read the server's log, is the server's
> (`personal.boundary`). A live test MUST show a select, insert, update and
> delete touching a classified column recorded, a table-form `COPY` to and
> from such a column recorded as `COPY`, and a statement touching none of
> them not, a call of a generated function recorded by the statements
> inside it.

## Masking

Personal is not secret. A name is shown, searched and sent, so a personal
field stays the type it is; pgorm keeps it out only of the text pgorm writes
itself, where nobody chose to show it.

> [spec:pgorm:def:personal.not-secret]
> A personal or classified field MUST keep its type: pgorm neither wraps nor
> hides it in the program's own code, its serialization included. pgorm MUST
> mask it only where pgorm writes text, a model's and an active model's
> `Debug`, `Value`s and the statements holding them, its errors, and its
> logs and metrics, through the machinery that masks a `Redacted<T>` (the
> `redact` container), printing `<personal>` for a personal field and
> `<classified>` for a classified one where a secret prints `<redacted>`. A
> value that must never be shown, a credential or a national identity
> number, is a `Redacted<T>`, which masks everywhere and is read by
> `expose()`, and the two compose: `#[pgorm(personal = Identity)]
> national_id: Redacted<String>` is personal data masked as a secret.

> [spec:pgorm:req:personal.mask-debug]
> The composite `Entity` derive MUST implement `Debug` for a `Model` holding
> a personal or classified field and for its `ActiveModel`, printing each
> such field as `<personal>` or `<classified>`, an active value's state kept
> (`Set(<personal>)`), and every other field as the standard derive prints
> it; a model without one is left to the program's derive. A program's own
> `#[derive(Debug)]` on such a model conflicts with pgorm's and does not
> compile, so no forgotten debug print shows a personal value. A
> `PartialModel`, a `FromQueryResult` type, a tuple or JSON a program
> selects such a column into is the program's and masks nothing, as a
> redacted column read into a plain type is not masked.

> [spec:pgorm:req:personal.mask-values]
> A value a personal or classified column's definition converts, an active
> model's field an insert or update binds and a plain value one of its
> predicates binds (`Column::Email.eq(..)`, `is_in`, `between` and the
> rest), MUST become the redacted `Value` a `Redacted<T>` becomes, marked
> personal or classified: bound as its inner value, and printed
> `<personal>` or `<classified>` by `Value`'s and `Values`' `Debug` and
> `Display`, by a statement's `Debug` and its `build()` output, and by
> inline rendering. A `PseudonymKey` bound to a call MUST be a redacted
> value too, printed `<redacted>`.

> [spec:pgorm:req:personal.mask-errors]
> `pgorm::Error`'s `Display` and `Debug` MUST scrub personal and classified
> values as they scrub redacted ones: a statement's such parameters wherever
> the server's message echoes their text, a `DETAIL` echoing a row (`Failing
> row contains ..`) of a table holding such a column, which is dropped, and
> a key's values (`Key (email)=(..)`), masked when the key names such a
> column. `as_db_error()` stays the explicit route to the server's error as
> it was.

> [spec:pgorm:req:personal.mask-logs]
> pgorm's logs and what it reports to a metrics collector MUST NOT carry a
> personal or classified value: a `QueryContext`'s `sql()` is a statement's
> text, its values bound rather than inlined; the error it reports is the
> scrubbed `pgorm::Error`; and pgorm's `tracing` events and `LoggingMetrics`
> print only these. The server's own logs are the server's
> (`personal.boundary`).

## PostgreSQL Anonymizer

The PostgreSQL Anonymizer extension masks columns by rules given as security
labels: for chosen roles as they read, in place, and in anonymised dumps of a
database for development and testing (ISO/IEC 27701 A.3.31). It is optional,
and many managed services do not offer it, so its labels are a file of their
own.

> [spec:pgorm:req:personal.anonymizer]
> `Inventory::anonymizer_file(name)` MUST return a `MigrationFile` opening
> with the line `-- pgorm: personal-data-anon <digest>`, then a `SECURITY
> LABEL FOR anon ON COLUMN .. IS '..'` statement for each personal or
> classified column with a masking rule: a `null` category's is `MASKED
> WITH VALUE NULL`, a `replace(v)` category's `MASKED WITH VALUE` the
> literal, and a category's `anon = ".."`, written as the rule verbatim,
> gives any category one and overrides those; a closing comment lists each
> such column with none. The file MUST be separate from the layer's and its
> own choice, since the server refuses a security label for a provider it
> has not loaded, and pgorm neither installs nor configures the extension.
> `Inventory::check_frozen_anonymizer(dir)` MUST hold it to the declarations
> as `check_frozen` holds the layer (`personal.drift`).

## The guide

> [spec:pgorm:req:personal.guide]
> The Rust guide MUST gain a chapter, `personal-data`, with the change that
> delivers the API: the privacy module declaring subjects, recipients,
> activities and their gates, holds, a classification scheme and categories
> over the bakery's customers, messages and payment tokens; fields naming
> their category, `of` with `any` and `all`, a clock and
> `no_personal_data`; the inventory, its function security, its context,
> its completeness check and `verify`; freezing the layer and the drift
> test; export and erasure, plain and under a context; and what stays
> outside pgorm (`personal.boundary`), said as plainly. Each later change
> adds its section with it: the regimes, each regime's facts and reports,
> choices, gated statements and purposes, restriction, disclosures, a
> customer's report, export and disposal, masking, the sweep and the
> inventory report, the access record, the Anonymizer file; and the Python
> and JavaScript guides' chapter of the same id says what their binding
> lacks until its change brings it (`[spec:pgorm:req:guide.dialects]`).
