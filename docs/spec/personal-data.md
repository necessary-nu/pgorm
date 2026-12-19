# Personal data

This chapter covers personal data and other classified data: information
relating to an identified or identifiable person, its **subject**, and
information an organisation classifies because exposing, changing or keeping it
would harm it, whether or not it relates to anyone. A program declares, once,
in a privacy module of its own: its **subjects**, whose data it is; its
**processing activities**, why it processes the data and shared with whom;
its **categories** of personal data, which activity each serves, how long it
is kept and what erasing it means; the **classified data** that relates to no
subject; the **holds** that keep data past a subject's erasure; and the
**classification scheme** its categories are levelled by. A field holding
personal or classified data names its category and nothing else, and a column
holding a subject's identifier says whose the row is by its type. Nothing is
written on a column that is neither.

From those declarations pgorm finds every row about a subject, exports and
erases it, erases what has outlived its retention, reports the inventory, keeps
classified values out of the text it produces itself, and grants the access
record its columns. The declarations are compiled into the database too,
through a generated migration frozen as any other generated DDL is, so the
export and erasure a program calls are the database functions a support
engineer in `psql` or another service calls, and there is one implementation
of what erasing a subject means.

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
PII principal is pgorm's subject and whose PII controller is the program, but
keeps pgorm's names.

| Concern | What pgorm does |
|---|---|
| Storage limitation, deletion when no longer required | each category's retention, and the sweep that erases what outlived it (`personal.sweep`) |
| Access and portability requests | the export (`personal.export`), which a regime reads (`personal.regime-reports`) |
| Erasure and deletion requests, and their exceptions | the erasure and its holds (`personal.erase`, `personal.hold`) |
| Classification and labelling (ISO/IEC 27001 Annex A 5.12, 5.13; SOC 2 C1.1) | the program's classification scheme, and classified column comments (`personal.classification`, `personal.catalog`) |
| Records of processing, notices and privacy policies | the inventory report (`personal.report`), and each regime's own (`personal.regime-reports`) |
| Recording access to and changes of data (ISO/IEC 27001 Annex A 8.15; the CRA's Annex I) | the access record's grants (`personal.access-record`) |
| Masking, pseudonymisation and test data (ISO/IEC 27001 Annex A 8.11, 8.33) | masking in pgorm's own output, pseudonymisation, and the Anonymizer labels (`personal.not-secret`, `personal.pseudonymise`, `personal.anonymizer`) |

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
> Australian Privacy Principles or the Cyber Resilience Act, and not SOC 2,
> ISO/IEC 27001 or ISO/IEC 27701. What a program declares is its own
> judgement: which data is personal and whose, which data it classifies and
> at what level, which of its regimes' bases, kinds, grounds and exceptions
> apply, whether a law applies to it at all, and whether an exemption takes
> it out of one; pgorm and its regimes check that the declarations are
> complete and consistent, not that they are right. A regime records its law
> as its release knew it, and a law changed since is the program's to follow
> before its regime does. Outside pgorm, and named so in the guide: backups
> and replicas, and how long they keep what an erasure removed; the server's
> own logs, `log_statement`'s among them, and the bound parameters they
> print, which `log_parameter_max_length` and
> `log_parameter_max_length_on_error` set to `0` keep out, and who may read
> the access record they hold; caches, search indexes, analytics and
> warehouse copies; files and objects the rows point to; the recipients the
> data was disclosed to, whom most laws have the program tell of an erasure;
> raw SQL and pgorm-query used directly, which no declaration reaches; who
> may read a column, which is the database's roles and column privileges; a
> request's identity checks and deadlines; rectification and correction,
> which are ordinary updates; restriction of processing, objection, and
> opt-outs of sale, sharing or direct marketing, which no declaration here
> gates; and the parts of a record, a notice or a policy only the
> organisation knows (`personal.report`).

## Declarations

The declarations are types, so the compiler checks every reference to them,
and they live in one module that every entity names them from. A subject type
wraps the identifier its values are; an activity, a category and a hold are
unit structs whose derive holds their keys; a classification scheme is an enum
of its levels.

> [spec:pgorm:def:personal.subject]
> `#[derive(Subject)]` on a `ValueType` newtype MUST implement `Subject` for
> it, which makes the type the identifier of a kind of data subject: each of
> its values identifies one person, or one household where a regime counts a
> household's data personal. `#[pgorm(subject(name = "educator", label =
> "Educators"))]` gives the subject's name, by default the type's name in
> snake_case, of lowercase letters, digits and `_` and at most 56 bytes so
> that `export_<name>`, the longest name pgorm gives one, fits PostgreSQL's
> 63-byte identifiers; and its label, the category of data subjects a record
> or a policy names, by default its name. The `ValueType` derive MUST pass
> over the `subject(..)` key and the `Subject` derive over `ValueType`'s
> keys.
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

> [spec:pgorm:def:personal.activity]
> `#[derive(Activity)]` on a unit struct MUST implement `Activity`: a
> processing activity, one entry of a record of processing. Its keys are
> `name`, its identifier in the catalog and the reports, by default the
> type's name in snake_case; `label`; `purposes = ["..", ..]`, the purposes
> it processes data for, at least one; `recipients = ["..", ..]`, the
> categories of recipients the data is disclosed to; and `countries = ["..",
> ..]`, each the ISO 3166-1 alpha-2 code of a country the activity stores the
> data in or discloses it to, a code no country holds refused. `purposes` is
> required. A regime adds its facts beside these (`personal.regime`), and
> which country is a transfer, and what a transfer needs, is a regime's to
> say: a country is outside one law's territory and inside another's.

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
> service recorded, `derived`, for what the program inferred, or
> `third_party("..")`, naming the source; and `anon`, a PostgreSQL
> Anonymizer masking rule (`personal.anonymizer`). `activity`, `retain` and
> `erase` are required: each is a choice about the data, and a default
> would be a choice the program did not make.

> [spec:pgorm:def:personal.classified]
> `#[derive(ClassifiedData)]` on a unit struct MUST implement `DataCategory`
> alone: a category of classified data that relates to no subject, a
> credential's hash, a card number held under PCI DSS, a contract's price.
> Its keys are `name`, `label`, `level`, `anon` and `erase` as a personal
> category's, and `retain`: `until_deleted`, until the program deletes the
> row, or `retain(for = <period>, from = <field>)`. `retain` and `erase` are
> required. A classified field has no subject, so no export and no erasure
> reaches it; the sweep, masking, the catalog, the comments, the access
> record and the Anonymizer labels treat it as they treat a personal one,
> and no regime reads it. A value that must never be shown is a
> `Redacted<T>` as well (`personal.not-secret`).

> [spec:pgorm:def:personal.field]
> In the composite `Entity` derive a field keyed `#[pgorm(personal =
> Category)]` MUST declare its column personal data of that category, and
> one keyed `#[pgorm(classified = Category)]` classified data of a
> `ClassifiedData` category, its type kept as written in both
> (`personal.not-secret`). A personal field's subject is found from its
> row: the row's one subject column when it holds one, and otherwise the one
> `of` names, `of = <field>`, a subject column of the same model, or `of =
> via(path::Entity)`, the subject of the row in that entity a belongs-to
> relation of the model reaches, a row that MUST itself link exactly one
> subject. `of` on the container sets it for every personal field of the
> model that gives none. A subject column MAY itself be personal, naming the
> category whose erasure detaches or deletes its row, its subject its own
> value: a person's link to a row is personal data too, as an enrolment's
> `educator_id` is. `personal_label = ".."` names a personal or classified
> field in exports and the reports, by default the category's label and the
> field's name, `CV answer: qualifications`.

So `message.body`, its sender's words, is `#[pgorm(personal = MessageBody,
of = sender_id)]`: the row holds two subject columns of one subject, and only
the field knows which person it belongs to. A message's export reaches its
sender, and erasing the sender erases it; its recipient's own link to the row
is `recipient_id`, which may name a category of its own.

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
> (`personal.sweep`). Whoever holds the key can test a guessed value
> against a pseudonym, so pseudonymised data stays linked to its subject,
> and the laws pgorm has regimes for still count it personal data. So pgorm
> MUST report a pseudonymised field as pseudonymised, never as erased, and
> `pseudonymise` is for a field whose equality must outlive its subject, a
> join's or a count's, not a way to anonymise or de-identify it.

> [spec:pgorm:req:personal.opt-out]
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
>   `no_personal_data` beside a personal field (`personal.opt-out`);
> - an activity without a purpose, or naming a country code no country
>   holds; a category with a `hold` and no timed `retain`; a `level` naming
>   something that is not a variant of a `Classification`; and a subject's,
>   activity's, hold's, category's, scheme's or level's name pgorm would not
>   take (`personal.subject`).
>
> A derive cannot see another's declaration, so a refusal reading one, a
> category's strategy from a model's field or a hold's presence from a
> category, MUST be a constant the compiler evaluates as the crate compiles,
> its message the derive's own.

> [spec:pgorm:def:personal.as-data]
> The declarations MUST also be data a program can build as it runs, as
> scopes are (`[spec:pgorm:def:scope.declare]`): `SubjectDef`,
> `ActivityDef`, `HoldDef`, `ClassificationDef` and `CategoryDef`, the last
> personal or classified, hold a subject, an activity, a hold, a scheme and a
> category with the keys their derives take, each derive's trait giving its
> own, and each of the activity's, the hold's and a personal category's
> regime facts (`personal.regime-facts`); a column's part is its
> `ColumnDef`'s, `subject` for a subject column, `personal` with the
> category and the `Link` its subject is found by for a personal one,
> `classified` with the category for a classified one, and `retain_from` for
> a clock; and a `TableShape` (`[spec:pgorm:sem:schema.from-shape]`) records
> `no_personal_data`. `TableShape::of::<E>()` MUST carry an entity's, so an
> entity and a table described as data reach an inventory by one path. What
> `personal.checks` and a regime's checks refuse at compile time a shape
> MUST be refused for when it reaches an inventory (`personal.inventory`),
> in the same words, since a shape built as the program runs has no compile
> time to be refused in.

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
> facts to activities, personal categories and holds through derives and an
> attribute namespace of its own, `#[derive(Activity, gdpr::Activity)]
> #[gdpr(basis = Contract)]`, each implementing `Under<R>` for the
> declaration; checks them (`personal.regime-checks`); and writes reports
> from an inventory, an export and an erasure report
> (`personal.regime-reports`). A subject and a classified category carry no
> regime's facts: a regime that needs facts on a subject is a change to this
> chapter. pgorm's own regimes are crates of its workspace beside the
> others, and a regime any other crate writes reaches an inventory by the
> same trait.

> [spec:pgorm:def:personal.regime-facts]
> A declaration's facts under a regime MUST be data as well as types: `Under<R>`
> gives them as one JSON object, its keys the regime's and their order its
> own, written the same on every machine, and an `ActivityDef`, a `HoldDef`
> and a personal `CategoryDef` hold a map from regime name to that object,
> so a declaration built as the program runs carries them as a derived one
> does (`personal.as-data`). A regime MUST read its facts back from that
> object, refusing one it cannot read in the words its derive refuses the
> declaration in, so a binding or a shape gives a regime its facts as JSON
> and is refused as Rust is. A regime's own traits MAY carry its facts typed
> as well, for its derives' constant checks.

> [spec:pgorm:req:personal.regime-checks]
> An inventory MUST name the regimes it applies as a type,
> `Inventory::<(Gdpr, Ccpa)>::new()`, `Inventory::new()` applying none, and
> `entity::<E>()` MUST NOT compile when an activity, a personal category or a
> hold that `E`'s personal fields reach, through their categories and the
> categories' activities and holds, lacks one of those regimes' facts,
> refused by `#[diagnostic::on_unimplemented]` on `Under<R>` in pgorm's
> words, `` `Teaching` declares no facts of the regime `Ccpa` ``, naming the
> declaration and the regime. A regime's derive MUST refuse at compile time
> what its own facts cannot mean, in its own words, and a refusal reading
> another declaration's facts, a category's from its activities', MUST be a
> constant the compiler evaluates as the crate compiles, as a core one is
> (`personal.checks`). What only the whole inventory shows, `Regime::check`
> MUST be given at `build()`, which refuses with each regime's refusals,
> named by regime, in `PersonalError::Declaration`. A shape reaching an
> inventory MUST be refused for a missing regime's facts, and for what a
> regime's derive refuses, at `build()`, in the same words.

The compile-time refusal is the leaf trait's: the bounds walk a tuple of an
entity's categories, a tuple of each category's activities and its hold, and a
tuple of regimes, and rustc names the first `Under<R>` it cannot find, worded by
its `on_unimplemented`, only when no impl on the way is marked
`#[diagnostic::do_not_recommend]`; with one marked, it stops at the tuple and
names no declaration.

> [spec:pgorm:req:personal.regime-sql]
> A regime MUST NOT write SQL: nothing a regime gives reaches a file pgorm
> writes, a statement pgorm sends or a function the layer creates, but its
> facts as JSON, which the core writes as literals of its own
> (`personal.catalog`). The export, erase and sweep functions are the core's
> alone, so the `SECURITY DEFINER` functions a role is granted are the same
> under every regime, and a regime's release cannot change what a frozen
> file holds but by changing its facts, which the drift test then shows
> (`personal.drift`).

> [spec:pgorm:def:personal.regime-reports]
> A regime's reports MUST be values it computes from an `Inventory`, a
> `SubjectExport` or an `ErasureReport` and the facts they carry, and from
> nothing else: a record of processing, a notice's or a policy's facts, the
> fields a subject may take elsewhere. Each MUST implement
> `serde::Serialize` and `Display`, the latter Markdown, as the inventory
> report does (`personal.report`), and holds what the declarations say and
> nothing the organisation alone knows. Reports computed from data alone
> are what a regime written in a binding's language writes too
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
> `Inventory::<R>::new()` MUST start an empty inventory under the regimes
> `R` (`personal.regime-checks`), `entity::<E>()` and `shape(TableShape)`
> add a table to it, and `build()` MUST return the `Inventory` or refuse it
> with `Error::Personal(PersonalError::Declaration)` naming what it refuses,
> before anything is generated or sent: a table added twice; two subjects,
> activities, holds or categories of one name; categories levelled by two
> classification schemes; a subject with two home tables; a `via` whose
> relation is not a belongs-to of its table, whose target the inventory
> lacks, or whose target does not link exactly one subject; a pseudonymised
> column declared shorter than a pseudonym (`personal.pseudonymise`); a table
> holding fields of one subject's held category beside a category of the
> same subject that deletes the row; a cycle among the belongs-to relations
> of the tables erasure or the sweep deletes from; a belongs-to relation into
> a table erasure or the sweep deletes from whose `on_delete` is `Restrict`,
> `NoAction` or unset, since a row erasure leaves would reference a row it
> deletes; and what a regime's `check` refuses. A relation is exempt when
> every row it references from is deleted first by the same erasure: its
> column is the subject column through which its table's fields of a
> category deleting the row, with no hold, are erased. The sweep has no such
> exemption, since its rows go by their clocks and not together.
>
> `schema(name)` MUST set the schema the generated layer lives in,
> `pgorm_personal` by default, and `pgcrypto_schema(name)` the schema
> pgcrypto's functions are called in, `public` by default.
> `access_record(role)` names the role the access record grants to
> (`personal.access-record`). `pgorm::personal` is compiled with the
> `with-json` feature, which is on by default.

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
it: a catalog, the columns' comments, and the functions that export, erase
and sweep. One generator writes it into a migration file frozen as any other
generated DDL is (`[spec:pgorm:def:migration.frozen]`), and the API calls its
functions rather than building statements of its own.

> [spec:pgorm:def:personal.catalog]
> The layer MUST create in its schema the catalog tables `regimes` (`name`,
> one row for each regime the inventory applies), `classification`
> (`scheme`, `level`, `label`, `rank`), `subjects` (`name`, `label`, the
> home table's `home_schema` and `home_table`, and `key_type`), `activities`
> (`name`, `label`, `purposes`, `recipients`, `countries`, `facts`), `holds`
> (`name`, `label`, `facts`), `categories` (`name`, `label`, `personal`,
> whether it relates to a subject, `activities`, `level`, `retain_for`, an
> `interval`, `NULL` for until erasure or deletion, `retain_from`,
> `erasure`, `replacement`, `hold`, `source`, `facts`), `columns`, a row for
> each column of each table of the inventory that links a subject or holds a
> personal or classified field, with its `table_schema`, `table_name` and
> `column_name`, the `subject` it identifies if it is a subject column, its
> `category`, `link` and `label` if it is personal or classified, and
> whether it is its row's `clock`, and `layer`, one row holding the layer's
> `digest` (`personal.frozen`). Each `facts` is a `jsonb` object from the
> name of each regime the inventory applies to the declaration's facts under
> it (`personal.regime-facts`). Each file MUST create the tables where they
> are not and replace their rows whole, so the catalog states the
> declarations its file was frozen from and no other. A column the catalog
> lists with neither a subject nor a category is one the program reviewed
> and holds not personal (`personal.opt-out`). The catalog grants nothing:
> it is documentation the database's own tools can read, and who reads it is
> the program's grant.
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

> [spec:pgorm:sem:personal.export-function]
> For each subject the layer MUST create `<schema>.export_<subject>(id <key
> type>) RETURNS jsonb`, `STABLE`, which reads, for the person `id`
> identifies, every row of every table holding a personal field of the
> subject, by the field's subject column or through its `via` relations, and
> returns the export `personal.export` describes: each row's primary key and
> each of the subject's personal fields on it, held categories' included,
> with the catalog's entry for each category, activity and hold those fields
> name, their facts included. A row holds a subject's field only by that
> field's link, so a message's body is exported to its sender, whom its `of`
> names, and not to its recipient. A classified field is in no export.

> [spec:pgorm:sem:personal.erase-function]
> For each subject the layer MUST create `<schema>.erase_<subject>(id <key
> type>, key bytea DEFAULT NULL) RETURNS jsonb`, `VOLATILE`, which erases
> every personal field of the person `id` identifies as `personal.erasure`
> says, inside the transaction of the statement calling it, so all of it
> happens or none. It MUST first lock the subject's home row `FOR UPDATE`,
> where the subject has a home table, so that a row inserted referencing it,
> whose foreign-key check takes `FOR KEY SHARE` on it, waits for the
> erasure's transaction to end; then erase table by table, each before every
> table it references through a belongs-to relation of the inventory, so a
> row is deleted before the row it references; and touch only rows with
> something left to erase, so a second erasure of the same person changes
> nothing and reports nothing. It returns the report `personal.erase`
> describes, of counts, categories, holds and dates, never a value or a key;
> rows the database deletes by a foreign key's `CASCADE` are the database's,
> and the report does not count them. A call for a subject one of whose
> categories pseudonymises, given no key, MUST raise before anything
> changes, with SQLSTATE `22004`.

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

> [spec:pgorm:req:personal.function-security]
> Each generated function MUST be `SECURITY DEFINER`, so that a role granted
> `EXECUTE` on it exports or erases without privileges on the tables, as a
> support role in `psql` does; MUST set its `search_path` to `pg_catalog,
> pg_temp` and name every object it touches by its schema, as PostgreSQL's
> documentation advises for such a function; and its file MUST `REVOKE ALL
> ON FUNCTION .. FROM PUBLIC` after creating it, since PostgreSQL grants
> `EXECUTE` to `PUBLIC` by default, and a definer's erasure open to every
> role lets any of them erase anyone. Granting `EXECUTE` is the program's, as
> every role's privileges are. A file MUST create each function with `CREATE
> OR REPLACE`, which keeps its owner and its grants; a function's signature
> is fixed by its subject's name and key type, so a later file replaces it
> rather than adding another. A function of a subject no longer declared
> MUST be dropped by the file, its grants with it.

> [spec:pgorm:req:personal.frozen]
> `Inventory::migration_file(name)` MUST return the layer as a
> `MigrationFile` (`[spec:pgorm:def:migration.frozen]`), its text opening
> with the line `-- pgorm: personal-data <digest>`, the digest the lowercase
> hexadecimal SHA-256 of the text after that line, which the catalog's
> `layer` row holds too; then, in order, the schema, the catalog, the
> columns' comments, pgcrypto where the layer pseudonymises, the functions
> and their revocations, and the drop of the functions no longer declared.
> The text MUST depend on the declarations and the regimes' facts alone, in
> an order they fix, so one inventory writes one file on every machine. A
> file is frozen once and never rewritten: a changed declaration is a new
> file, which replaces the layer whole.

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
> it fails whenever a subject, activity, hold, level or category, a regime's
> facts on one, a regime added or dropped, a personal or classified field, a
> link, a clock or a column of a table that links a subject changes without
> the file that carries the change.

## Export and erasure

Each call is one statement that checks the layer before it runs: the program
and the database must mean the same declarations, or neither claims to have
exported or erased anything.

> [spec:pgorm:req:personal.export]
> `Inventory::export(&conn, &subject)`, on any `Connection`
> (`[spec:pgorm:def:read-only.traits]`), MUST call the subject's export
> function and return a `SubjectExport`: the subject's name, label and
> identifier; the layer's digest; the activities, holds and categories its
> fields name, each once, with every key it was declared with and its facts
> under each regime the inventory applies; and, table by table, each row's
> primary key and its fields, each with its field and column name, its
> label, its category and its value as JSON. A request's purposes,
> categories, recipients, retention and source reach each field through its
> category, and what a regime makes of them, which fields a subject may take
> elsewhere among them, is its report on the export
> (`personal.regime-reports`). The export is the subject's own data: its
> `Debug` MUST mask every value, and serializing it (`serde::Serialize`)
> MUST write them, since handing them to the subject is what it is for.
>
> The call MUST be one round trip that compares the catalog's `layer` digest
> with the inventory's and calls the function only where they agree; a
> disagreement or a missing layer MUST be `PersonalError::Drift` naming
> both, nothing read. A subject the inventory does not hold MUST be
> `PersonalError::UnknownSubject`, and a native Turso connection MUST be
> refused with the driver's unsupported-operation error, since the layer is
> PostgreSQL's.

> [spec:pgorm:req:personal.erase]
> `Inventory::erase(&conn, &subject)`, on a `ConnectionMut`
> (`[spec:pgorm:req:read-only.writes]`), MUST call the subject's erase
> function under the digest check `personal.export` makes, and return an
> `ErasureReport`: the subject, the digest, and table by table the rows
> deleted and updated, and for each field its category, its erasure and the
> rows it changed; and for each held field its category, its hold, the rows
> held and the date the last of their periods ends, absent while one has not
> started. A pseudonymised field is reported as pseudonymised. The function
> runs inside the transaction of the statement calling it, so on a
> `DatabaseTransaction` the erasure commits or rolls back with the program's
> own work, a record of the request among it. The erasure of a subject one
> of whose categories pseudonymises MUST be given the key, through
> `Inventory::key(&key).erase(..)`, and refused with
> `PersonalError::KeyRequired` before anything is sent when it is not.

> [spec:pgorm:req:personal.key]
> `PseudonymKey::new(bytes)` MUST refuse a key shorter than 32 bytes with
> `PersonalError::KeyTooShort`, and hold the key so that nothing of pgorm's
> prints it: its `Debug` prints `<redacted>`, and it has no `Display`,
> `Deref` or `Serialize`. `Inventory::key(&key)` MUST lend a view whose
> `erase` and `sweep` bind it to the function as a `bytea` parameter, and
> pgorm MUST NOT keep it past the call (`personal.pseudonymise`).

> [spec:pgorm:req:personal.verify]
> `Inventory::verify(&conn)` MUST read the database's catalogs and return
> the `Gap`s the inventory cannot see alone: a layer missing, or holding
> another digest, which a deployment whose migrations are behind or ahead of
> the program shows; a table outside the layer's schema with a foreign key
> into a subject's home table that the inventory lacks; a personal or
> classified column the database lacks or holds under another type; a
> foreign key into a table erasure or the sweep deletes from that the
> inventory's relations do not declare, or declare with another `ON DELETE`
> action, since `build`'s order and refusals were computed from the
> relations; pgcrypto missing from its schema where the layer pseudonymises;
> and, where the inventory names an access record's role, what
> `personal.access-record` says the server must hold and does not. Beside
> `completeness()`, an empty list is what a program's test against a
> database migrated to its head asserts.

## Retention

> [spec:pgorm:sem:personal.sweep]
> The layer MUST create `<schema>.sweep(batch integer, key bytea DEFAULT
> NULL) RETURNS jsonb`, which erases, by each timed category's strategy,
> personal and classified alike, its fields on every row whose clock plus
> its period lies before the transaction's time (`now()`, `current_date`
> against a date, `localtimestamp` against a timestamp without time zone),
> held categories' included, since a hold lasts only as long as the period:
> at most `batch` rows of each table and category a call, the tables in the
> order erasure takes them, touching only rows with something left to
> erase; and returns the rows it changed for each table and category, and
> whether any are left. `Inventory::sweep(&conn, batch)`, on a
> `ConnectionMut`, MUST call it under the digest check `personal.export`
> makes and return a `SweepReport` of the same, given the key through
> `key(&key)` where a timed category pseudonymises, as `erase` is. A
> category retained until erasure or until deletion is never swept.
> Scheduling the sweep is the program's: a task calling `sweep` until
> nothing is left, or pg_cron's `cron.schedule` where that extension is
> installed, which managed services offer or do not.

## The inventory report

> [spec:pgorm:req:personal.report]
> `Inventory::report()` MUST return `InventoryReport`, the inventory as data
> no law shapes: the classification scheme and its levels in rank order;
> each subject with its label and home table; each activity with its
> purposes, recipients and countries, and the subjects and categories whose
> fields it processes; each category, personal or classified, with its
> label, level, source, retention, erasure and hold, and the tables and
> columns holding it; each hold with the categories it keeps; and each
> declaration's facts under each regime the inventory applies. It MUST
> implement `serde::Serialize` and `Display`, the latter a Markdown document
> of one section per level, then per activity. It is what a regime's
> reports are computed from (`personal.regime-reports`), and the
> organisation's own evidence of its data map: the classification and
> labelling of ISO/IEC 27001's Annex A 5.12 and 5.13, SOC 2's
> identification of confidential information, and the records of PII
> processing ISO/IEC 27701 asks of a PII controller. Like every report it
> holds what the declarations say and nothing the organisation alone knows;
> a declaration no field reaches is not in it, since what pgorm reports is
> the data the database holds.

## The access record

Most laws and standards that touch security ask for a record of who read or
changed the data that matters: ISO/IEC 27001's logging and monitoring, SOC
2's monitoring of system components, the audit controls of HIPAA's security
rule, and the CRA's requirement that a product record and monitor access to
or modification of data. Only the server sees every read, pgorm's and every
other client's, the layer's own functions included; a trigger sees no read
at all, and pgorm's statements are not the only ones. pgAudit's object audit
logging records a statement touching a relation when its audit role holds a
privilege the statement uses, and column privileges narrow it to the
statements touching those columns, so granting the audit role exactly the
classified columns records exactly the statements that touch them. As with
the Anonymizer, the extension is optional and many managed services do not
offer it, so the grants are a file of their own.

> [spec:pgorm:req:personal.access-record]
> `Inventory::access_record_file(name)`, on an inventory given
> `access_record(role)`, MUST return a `MigrationFile` opening with the line
> `-- pgorm: personal-data-audit <digest>`, then for each table holding a
> personal or classified column a `GRANT SELECT (..), INSERT (..), UPDATE
> (..) ON .. TO <role>` of those columns and a `GRANT DELETE ON .. TO
> <role>`, since a delete has no column to grant; and a `REVOKE` of what an
> earlier file granted the role on a column no longer classified, so the
> role holds the inventory's columns and no others. A closing comment MUST
> state the configuration the record needs and pgorm does not set:
> `shared_preload_libraries` holding `pgaudit` and the extension created,
> `pgaudit.role` set to the role by a superuser, and `pgaudit.log_parameter`
> left `off`. `Inventory::check_frozen_access_record(dir)` MUST hold the file
> to the declarations as `check_frozen` holds the layer (`personal.drift`).
> The role MUST be one that cannot log in, since it holds read grants on
> every classified column; pgorm creates no role.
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
> delete touching a classified column recorded, and one touching none of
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
database for development and testing. It is optional, and many managed
services do not offer it, so its labels are a file of their own.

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
> delivers the API: the privacy module declaring subjects, activities, holds,
> a classification scheme and categories over the bakery's customers,
> messages and payment tokens; fields naming their category, `of`, a clock
> and `no_personal_data`; the inventory, its completeness check and
> `verify`; freezing the layer and the drift test; export and erasure; and
> what stays outside pgorm (`personal.boundary`), said as plainly. Each later
> change adds its section with it: the regimes, each regime's facts and
> reports, masking, the sweep and the inventory report, the access record,
> the Anonymizer file; and the Python and JavaScript guides' chapter of the
> same id says what their binding lacks until its change brings it
> (`[spec:pgorm:req:guide.dialects]`).
