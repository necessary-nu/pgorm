//! Personal and classified data declared once as types: each derive's
//! trait and the data it gives, a model's subject columns found by their
//! types, its fields' categories and links, its clock, and a table built as
//! the program runs refused for what a derived entity cannot declare, in the
//! words the compile-time checks give (`tests/personal-fail/`).

use std::any::TypeId;
use std::fmt::Debug;

use pgorm::{
    Column, ColumnTypeExt, ScopeContext, ScopedIn, TableColumn, TableShape,
    personal::{
        Activity, ActivityDef, CategoryDef, Choice, Classification, DataCategory, Erase, Gate,
        Hold, HoldDef, Link, Period, PersonalData, PersonalError, Recipient, RecipientDef,
        RecipientKind, Retain, Subject, SubjectDef,
    },
    pgorm_query::{ColumnType, Name, TableName},
};

mod privacy {
    use pgorm::ValueType;
    use pgorm::personal::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(subject(name = "educator", label = "Educators"))]
    pub struct EducatorId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
    #[pgorm(column_type = pgorm::pgorm_query::ColumnType::BigInteger, subject(layer = "privacy"))]
    pub struct StudentId(pub i64);

    pub type MaybeStudent = Option<StudentId>;

    #[derive(Recipient)]
    #[pgorm(kind = Processor, countries = ["AU", "IE"], label = "Cloud hosting")]
    pub struct Hosting;

    #[derive(Recipient)]
    #[pgorm(name = "mailer", kind = ThirdParty, countries = ["US"])]
    pub struct Mailchimp;

    #[derive(Activity)]
    #[pgorm(
        label = "Teaching",
        purposes = ["teaching", "assessment"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = ["grading"],
    )]
    pub struct Teaching;

    #[derive(Activity)]
    #[pgorm(
        purposes = ["newsletters"],
        recipients = (Hosting, Mailchimp),
        gate = opt_in,
        automated_decisions = [],
        when_restricted = continue,
        processor,
    )]
    pub struct Marketing;

    #[derive(Hold)]
    #[pgorm(label = "Tax records")]
    pub struct TaxRecords;

    #[derive(Clone, Copy, Debug, Classification)]
    #[pgorm(name = "sensitivity")]
    pub enum Level {
        Public,
        Internal,
        #[pgorm(label = "Confidential data")]
        Confidential,
        #[pgorm(name = "secret")]
        Restricted,
    }

    #[derive(PersonalData)]
    #[pgorm(
        label = "CV answer",
        activity = Teaching,
        retain = until_erasure,
        erase = delete_row,
        level = Level::Restricted,
    )]
    pub struct CvAnswer;

    #[derive(PersonalData)]
    #[pgorm(activity = (Teaching, Marketing), retain = until_erasure, erase = null)]
    pub struct Enrolment;

    #[derive(PersonalData)]
    #[pgorm(
        activity = Teaching,
        retain = until_erasure,
        erase = replace("[erased]"),
        source = derived,
    )]
    pub struct MessageBody;

    #[derive(PersonalData)]
    #[pgorm(
        activity = Teaching,
        retain(for = years(6), from = created_at),
        erase = pseudonymise,
        hold = TaxRecords,
        source = third_party("registry"),
        anon = "MASKED WITH FUNCTION anon.fake_email()",
    )]
    pub struct Invoice;

    #[derive(PersonalData)]
    #[pgorm(activity = Teaching, retain = until_erasure, erase = replace(-1))]
    pub struct Score;

    #[derive(ClassifiedData)]
    #[pgorm(
        retain(for = days(90), from = created_at),
        erase = null,
        level = Level::Confidential,
    )]
    pub struct ApiToken;

    #[derive(ClassifiedData)]
    #[pgorm(name = "contract_price", retain = until_deleted, erase = delete_row)]
    pub struct Price;
}

mod educator {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "educator")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: super::privacy::EducatorId,
        #[pgorm(personal = super::privacy::Enrolment)]
        pub name: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod message {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "message")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub sender_id: super::privacy::StudentId,
        #[pgorm(nullable, personal = super::privacy::Enrolment)]
        pub recipient_id: super::privacy::MaybeStudent,
        #[pgorm(personal = super::privacy::MessageBody, of = sender_id)]
        pub body: String,
        #[pgorm(personal = super::privacy::Score, of = recipient_id, personal_label = "Mark")]
        pub score: i64,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod joint_note {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "joint_note", gated)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = super::privacy::Enrolment)]
        pub student_id: Option<super::privacy::StudentId>,
        #[pgorm(personal = super::privacy::Enrolment)]
        pub educator_id: Option<super::privacy::EducatorId>,
        #[pgorm(personal = super::privacy::Enrolment, of = all(student_id, educator_id))]
        pub note: Option<String>,
        #[pgorm(
            personal = super::privacy::CvAnswer,
            of = any(student_id, via(super::educator::Entity)),
        )]
        pub summary: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::educator::Entity,
            from = Column::EducatorId,
            to = super::educator::Column::Id,
        )]
        Educator,
    }
}

mod invoice {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "invoice")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: super::privacy::StudentId,
        pub created_at: DateTimeWithTimeZone,
        #[pgorm(personal = super::privacy::Invoice)]
        pub number: String,
        #[pgorm(classified = super::privacy::Price)]
        pub price: Decimal,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod contract {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "contract", of = educator_id)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: super::privacy::EducatorId,
        pub student_id: super::privacy::StudentId,
        #[pgorm(retain_from)]
        pub ended_at: Option<Date>,
        #[pgorm(personal = super::privacy::Invoice)]
        pub reference: String,
        #[pgorm(personal = super::privacy::MessageBody, of = student_id)]
        pub remark: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod api_token {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "api_token", no_personal_data)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub educator_id: super::privacy::EducatorId,
        pub created_at: DateTimeWithTimeZone,
        #[pgorm(classified = super::privacy::ApiToken, personal_label = "API token")]
        pub token: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod tenant_note {
    use pgorm::entity::prelude::*;

    #[derive(Copy, Clone, Default, Debug, Entity)]
    pub struct Entity;

    impl EntityName for Entity {
        fn schema_name(&self) -> Option<&str> {
            Some("tenant")
        }

        fn table_name(&self) -> &str {
            "note"
        }
    }

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(gated)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: Option<super::privacy::StudentId>,
        #[pgorm(personal = super::privacy::Enrolment)]
        pub body: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

pub(crate) fn table(name: &str) -> TableName {
    TableName::Table(Name::runtime(name))
}

pub(crate) fn same<T: PartialEq + Debug>(what: &str, seen: T, expected: T) -> Result<(), String> {
    match seen == expected {
        true => Ok(()),
        false => Err(format!("{what}: {seen:?}, expected {expected:?}")),
    }
}

fn owned(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

/// What a test compares of a category: its names, kind, retention, erasure,
/// source, level, hold, masking rule and activities, each as text.
fn described(category: &CategoryDef) -> Vec<String> {
    vec![
        category.name().to_owned(),
        category.label().to_owned(),
        format!("personal {}", category.is_personal()),
        format!("retain {:?}", category.retain()),
        format!("erase {:?}", category.erase()),
        format!("source {:?}", category.source()),
        format!(
            "level {:?}",
            category.level().map(|level| (
                level.scheme().name().to_owned(),
                level.name().to_owned(),
                level.rank()
            ))
        ),
        format!("hold {:?}", category.hold().map(HoldDef::name)),
        format!("anon {:?}", category.anon()),
        format!(
            "activities {:?}",
            category
                .activities()
                .iter()
                .map(ActivityDef::name)
                .collect::<Vec<_>>()
        ),
    ]
}

// [spec:pgorm:def:personal.subject/test]    the derive names a subject, labels it and gives its layer, by default the type's name in snake_case, its name and `pgorm_personal`, its key type the newtype's, and `ValueType`'s keys and its own pass each other by
#[test]
fn a_subject_names_its_kind_of_person() -> Result<(), String> {
    struct Subjects {
        educator: Vec<String>,
        educator_key: ColumnType,
        student: Vec<String>,
        student_name: &'static str,
    }
    fn declared() -> Subjects {
        let named =
            |subject: &SubjectDef| owned(&[subject.name(), subject.label(), subject.layer()]);
        let educator = <privacy::EducatorId as Subject>::def();
        Subjects {
            educator: named(&educator),
            educator_key: educator.key_type().clone(),
            student: named(&<privacy::StudentId as Subject>::def()),
            student_name: <privacy::StudentId as Subject>::NAME,
        }
    }
    fn named_as_declared(
        Subjects {
            educator,
            educator_key,
            student,
            student_name,
        }: Subjects,
    ) -> Result<(), String> {
        same(
            "the educator",
            educator,
            owned(&["educator", "Educators", "pgorm_personal"]),
        )?;
        same("the educator's key", educator_key, ColumnType::BigInteger)?;
        same(
            "the student",
            student,
            owned(&["student_id", "student_id", "privacy"]),
        )?;
        same("the student's name", student_name, "student_id")
    }
    named_as_declared(declared())
}

// [spec:pgorm:def:personal.recipient/test]    the derive gives a recipient's name, label, kind and countries
#[test]
fn a_recipient_names_its_kind_and_countries() -> Result<(), String> {
    struct Recipients {
        hosting: Vec<String>,
        mailer: Vec<String>,
        mailer_facts: bool,
    }
    fn declared() -> Recipients {
        let described = |recipient: &RecipientDef| {
            let mut described = owned(&[
                recipient.name(),
                recipient.label(),
                recipient.kind().as_str(),
            ]);
            described.extend(recipient.countries().iter().cloned());
            described
        };
        let mailer = <privacy::Mailchimp as Recipient>::def();
        Recipients {
            hosting: described(&<privacy::Hosting as Recipient>::def()),
            mailer: described(&mailer),
            mailer_facts: mailer.facts().is_empty(),
        }
    }
    fn as_declared(
        Recipients {
            hosting,
            mailer,
            mailer_facts,
        }: Recipients,
    ) -> Result<(), String> {
        same(
            "hosting",
            hosting,
            owned(&["hosting", "Cloud hosting", "processor", "AU", "IE"]),
        )?;
        same(
            "the mailer",
            mailer,
            owned(&["mailer", "mailer", "third_party", "US"]),
        )?;
        same("the mailer carries no regime's facts", mailer_facts, true)
    }
    as_declared(declared())
}

// [spec:pgorm:def:personal.activity/test]    the derive gives an activity's purposes, recipients, gate, automated decisions, restriction and processor role, and makes it a context holding itself and no scope
#[test]
fn an_activity_is_a_context_holding_itself() -> Result<(), String> {
    struct Activities {
        teaching: Vec<String>,
        marketing: Vec<String>,
        marketing_gate: &'static str,
        holds_a_scope: bool,
        held: [Option<String>; 2],
    }
    fn declared() -> Activities {
        fn statements_under<E: ScopedIn<Cx>, Cx: ScopeContext>(cx: &Cx) -> Option<String> {
            let table = E::default().table_name().to_owned();
            cx.activity()
                .map(|activity| format!("{table} under {}", activity.name()))
        }
        let described = |activity: &ActivityDef| {
            vec![
                format!("purposes {:?}", activity.purposes()),
                format!("gate {}", activity.gate().as_str()),
                format!("decisions {:?}", activity.automated_decisions()),
                format!("restricted {:?}", activity.when_restricted()),
                format!("processor {}", activity.is_processor()),
                format!(
                    "recipients {:?}",
                    activity
                        .recipients()
                        .iter()
                        .map(RecipientDef::name)
                        .collect::<Vec<_>>()
                ),
            ]
        };
        Activities {
            teaching: described(&<privacy::Teaching as Activity>::def()),
            marketing: described(&<privacy::Marketing as Activity>::def()),
            marketing_gate: <privacy::Marketing as Activity>::GATE.as_str(),
            holds_a_scope: privacy::Teaching.held(TypeId::of::<i64>()).is_some(),
            held: [
                statements_under::<message::Entity, _>(&privacy::Teaching),
                statements_under::<message::Entity, _>(&pgorm::NoContext),
            ],
        }
    }
    fn as_declared(
        Activities {
            teaching,
            marketing,
            marketing_gate,
            holds_a_scope,
            held,
        }: Activities,
    ) -> Result<(), String> {
        same(
            "teaching",
            teaching,
            owned(&[
                r#"purposes ["teaching", "assessment"]"#,
                "gate none",
                r#"decisions ["grading"]"#,
                "restricted Stop",
                "processor false",
                r#"recipients ["hosting"]"#,
            ]),
        )?;
        same(
            "marketing",
            marketing,
            owned(&[
                r#"purposes ["newsletters"]"#,
                "gate opt_in",
                "decisions []",
                "restricted Continue",
                "processor true",
                r#"recipients ["hosting", "mailer"]"#,
            ]),
        )?;
        same("marketing's gate", marketing_gate, "opt_in")?;
        same("an activity holds a scope", holds_a_scope, false)?;
        same(
            "the activity teaching and no context hold",
            held,
            [Some("message under teaching".to_owned()), None],
        )
    }
    as_declared(declared())
}

// [spec:pgorm:def:personal.gate/test]    `opt_out` processes every subject's data but an opted-out one's, `opt_in` only an opted-in one's, `none` every subject's; and `#[pgorm(gated)]` gates a table its activities do not
#[test]
fn a_gate_decides_whose_data_is_processed() -> Result<(), String> {
    struct Gates {
        decisions: Vec<(&'static str, [bool; 3])>,
        gated: [bool; 3],
    }
    fn decided() -> Gates {
        Gates {
            decisions: [Gate::OptOut, Gate::OptIn, Gate::None]
                .map(|gate| {
                    (
                        gate.as_str(),
                        [
                            gate.processes(None),
                            gate.processes(Some(Choice::OptIn)),
                            gate.processes(Some(Choice::OptOut)),
                        ],
                    )
                })
                .to_vec(),
            gated: [
                TableShape::of::<joint_note::Entity>().declares_gated(),
                TableShape::of::<tenant_note::Entity>().declares_gated(),
                TableShape::of::<message::Entity>().declares_gated(),
            ],
        }
    }
    fn by_each_gate(Gates { decisions, gated }: Gates) -> Result<(), String> {
        same(
            "no choice, an opt-in and an opt-out under each gate",
            decisions,
            vec![
                ("opt_out", [true, true, false]),
                ("opt_in", [false, true, false]),
                ("none", [true, true, true]),
            ],
        )?;
        same(
            "joint_note, tenant_note and message gated",
            gated,
            [true, true, false],
        )
    }
    by_each_gate(decided())
}

// [spec:pgorm:def:personal.hold/test]    the derive gives a hold's name and label
#[test]
fn a_hold_is_a_reason_and_nothing_else() -> Result<(), String> {
    struct Holds {
        hold: Vec<String>,
        name: &'static str,
    }
    fn declared() -> Holds {
        let hold = <privacy::TaxRecords as Hold>::def();
        Holds {
            hold: owned(&[hold.name(), hold.label()]),
            name: <privacy::TaxRecords as Hold>::NAME,
        }
    }
    fn as_declared(Holds { hold, name }: Holds) -> Result<(), String> {
        same("the hold", hold, owned(&["tax_records", "Tax records"]))?;
        same("its name", name, "tax_records")
    }
    as_declared(declared())
}

// [spec:pgorm:def:personal.classification/test]    a scheme's levels are its variants, ranked in the order written, each named and labelled
#[test]
fn a_scheme_ranks_its_levels_as_written() -> Result<(), String> {
    struct Scheme {
        name: String,
        levels: Vec<(String, String)>,
        ranks: [usize; 3],
        confidential: Option<(String, usize)>,
    }
    fn declared() -> Scheme {
        let scheme = <privacy::Level as Classification>::def();
        Scheme {
            name: scheme.name().to_owned(),
            levels: scheme
                .levels()
                .iter()
                .map(|level| (level.name().to_owned(), level.label().to_owned()))
                .collect(),
            ranks: [
                privacy::Level::Public,
                privacy::Level::Internal,
                privacy::Level::Restricted,
            ]
            .map(|level| level.rank()),
            confidential: privacy::Level::Confidential
                .level()
                .map(|level| (level.name().to_owned(), level.rank())),
        }
    }
    fn in_order(
        Scheme {
            name,
            levels,
            ranks,
            confidential,
        }: Scheme,
    ) -> Result<(), String> {
        same("the scheme", name, "sensitivity".to_owned())?;
        same(
            "its levels",
            levels,
            [
                ("public", "public"),
                ("internal", "internal"),
                ("confidential", "Confidential data"),
                ("secret", "secret"),
            ]
            .map(|(name, label)| (name.to_owned(), label.to_owned()))
            .to_vec(),
        )?;
        same("their ranks", ranks, [0, 1, 3])?;
        same(
            "a level as data",
            confidential,
            Some(("confidential".to_owned(), 2)),
        )
    }
    in_order(declared())
}

// [spec:pgorm:def:personal.category/test]    the derive gives a personal category's activities, retention, erasure, hold, level, source and masking rule
#[test]
fn a_personal_category_names_what_it_is_for() -> Result<(), String> {
    struct Categories {
        cv: Vec<String>,
        invoice: Vec<String>,
        body: Vec<String>,
        score: Vec<String>,
        typed: [bool; 2],
    }
    fn declared() -> Categories {
        Categories {
            cv: described(&<privacy::CvAnswer as DataCategory>::def()),
            invoice: described(&<privacy::Invoice as DataCategory>::def()),
            body: described(&<privacy::MessageBody as DataCategory>::def()),
            score: described(&<privacy::Score as DataCategory>::def()),
            typed: [
                TypeId::of::<<privacy::Enrolment as PersonalData>::Activities>()
                    == TypeId::of::<(privacy::Teaching, (privacy::Marketing, ()))>(),
                TypeId::of::<<privacy::Invoice as PersonalData>::Hold>()
                    == TypeId::of::<privacy::TaxRecords>(),
            ],
        }
    }
    fn as_declared(
        Categories {
            cv,
            invoice,
            body,
            score,
            typed,
        }: Categories,
    ) -> Result<(), String> {
        same(
            "the CV answer",
            cv,
            owned(&[
                "cv_answer",
                "CV answer",
                "personal true",
                "retain UntilErasure",
                "erase DeleteRow",
                "source Subject",
                r#"level Some(("sensitivity", "secret", 3))"#,
                "hold None",
                "anon None",
                r#"activities ["teaching"]"#,
            ]),
        )?;
        same(
            "the invoice",
            invoice,
            owned(&[
                "invoice",
                "invoice",
                "personal true",
                r#"retain For { period: Years(6), from: Some("created_at") }"#,
                "erase Pseudonymise",
                r#"source ThirdParty("registry")"#,
                "level None",
                r#"hold Some("tax_records")"#,
                r#"anon Some("MASKED WITH FUNCTION anon.fake_email()")"#,
                r#"activities ["teaching"]"#,
            ]),
        )?;
        same(
            "the message body",
            body,
            owned(&[
                "message_body",
                "message_body",
                "personal true",
                "retain UntilErasure",
                r#"erase Replace(String(Some("[erased]")))"#,
                "source Derived",
                "level None",
                "hold None",
                "anon None",
                r#"activities ["teaching"]"#,
            ]),
        )?;
        same(
            "the score's replacement",
            score.get(4).cloned(),
            Some("erase Replace(Int(Some(-1)))".to_owned()),
        )?;
        same("its activities and hold as types", typed, [true, true])
    }
    as_declared(declared())
}

// [spec:pgorm:def:personal.classified/test]    a classified category relates to no subject, is kept until deleted or for a period, and implements `DataCategory` alone
#[test]
fn a_classified_category_relates_to_no_subject() -> Result<(), String> {
    struct Classified {
        token: Vec<String>,
        price: Vec<String>,
    }
    fn declared() -> Classified {
        Classified {
            token: described(&<privacy::ApiToken as DataCategory>::def()),
            price: described(&<privacy::Price as DataCategory>::def()),
        }
    }
    fn as_declared(Classified { token, price }: Classified) -> Result<(), String> {
        same(
            "the API token",
            token,
            owned(&[
                "api_token",
                "api_token",
                "personal false",
                r#"retain For { period: Days(90), from: Some("created_at") }"#,
                "erase Null",
                "source Subject",
                r#"level Some(("sensitivity", "confidential", 2))"#,
                "hold None",
                "anon None",
                "activities []",
            ]),
        )?;
        same(
            "the contract price",
            price,
            owned(&[
                "contract_price",
                "contract_price",
                "personal false",
                "retain UntilDeleted",
                "erase DeleteRow",
                "source Subject",
                "level None",
                "hold None",
                "anon None",
                "activities []",
            ]),
        )
    }
    as_declared(declared())
}

// [spec:pgorm:def:personal.subject/test]    a field whose type is a subject, an `Option` of one or an alias of either is a subject column, found with nothing written on it, and no other is, an array of a subject's values among them
// [spec:pgorm:def:personal.field/test]    a personal field's link is its row's one subject column, the column `of` names, `any`, `all` or `via`, the container's `of`, or its own value where it is a subject column; its label is `personal_label` or its category's label and its name
#[test]
fn a_field_names_its_category_and_its_subjects() -> Result<(), String> {
    struct Columns {
        subjects: Vec<Option<String>>,
        probed: [Option<&'static str>; 2],
        links: Vec<Option<String>>,
        labels: Vec<Option<String>>,
        token: Option<String>,
        clocks: [bool; 2],
    }
    fn declared() -> Columns {
        use pgorm::personal::Unprobed as _;
        fn linked(link: &Link) -> String {
            match link {
                Link::Row => "the row".to_owned(),
                Link::Column(column) => column.clone(),
                Link::Via(table) => format!("via {}", table.table().to_string()),
                Link::Any(links) => {
                    format!(
                        "any({})",
                        links.iter().map(linked).collect::<Vec<_>>().join(", ")
                    )
                }
                Link::All(columns) => format!("all({})", columns.join(", ")),
            }
        }
        let personal = |def: pgorm::ColumnDef| {
            def.get_personal()
                .map(|(category, link)| format!("{}: {}", category.name(), linked(link)))
        };
        Columns {
            subjects: [
                educator::Column::Id.def(),
                message::Column::RecipientId.def(),
                joint_note::Column::StudentId.def(),
                message::Column::Body.def(),
                message::Column::Id.def(),
            ]
            .map(|def| def.get_subject().map(SubjectDef::name).map(str::to_owned))
            .to_vec(),
            probed: [
                pgorm::personal::Probe::<Vec<privacy::StudentId>>::SUBJECT,
                pgorm::personal::Probe::<privacy::MaybeStudent>::SUBJECT,
            ],
            links: [
                educator::Column::Name.def(),
                message::Column::RecipientId.def(),
                message::Column::Body.def(),
                joint_note::Column::Note.def(),
                joint_note::Column::Summary.def(),
                contract::Column::Reference.def(),
                contract::Column::Remark.def(),
                invoice::Column::Number.def(),
                api_token::Column::Token.def(),
            ]
            .map(personal)
            .to_vec(),
            labels: [
                message::Column::Body.def(),
                message::Column::Score.def(),
                api_token::Column::Token.def(),
            ]
            .map(|def| def.get_personal_label().map(str::to_owned))
            .to_vec(),
            token: api_token::Column::Token
                .def()
                .get_classified()
                .map(|category| category.name().to_owned()),
            clocks: [
                contract::Column::EndedAt.def().is_retain_from(),
                invoice::Column::CreatedAt.def().is_retain_from(),
            ],
        }
    }
    fn as_declared(
        Columns {
            subjects,
            probed,
            links,
            labels,
            token,
            clocks,
        }: Columns,
    ) -> Result<(), String> {
        let some = |texts: &[Option<&str>]| -> Vec<Option<String>> {
            texts.iter().map(|text| text.map(str::to_owned)).collect()
        };
        same(
            "the subject columns",
            subjects,
            some(&[
                Some("educator"),
                Some("student_id"),
                Some("student_id"),
                None,
                None,
            ]),
        )?;
        same(
            "an array of a subject's values, and an alias of an `Option` of one",
            probed,
            [None, Some("student_id")],
        )?;
        same(
            "the links",
            links,
            some(&[
                Some("enrolment: id"),
                Some("enrolment: recipient_id"),
                Some("message_body: sender_id"),
                Some("enrolment: all(student_id, educator_id)"),
                Some("cv_answer: any(student_id, via educator)"),
                Some("invoice: educator_id"),
                Some("message_body: student_id"),
                Some("invoice: student_id"),
                None,
            ]),
        )?;
        same(
            "the labels",
            labels,
            some(&[Some("message_body: body"), Some("Mark"), Some("API token")]),
        )?;
        same("the classified token", token, Some("api_token".to_owned()))?;
        same("the clocks", clocks, [true, false])
    }
    as_declared(declared())
}

// [spec:pgorm:def:personal.as-data/test]    `TableShape::of` carries each column's subject, category, link and clock and the table's `no_personal_data` and `gated`, and an entity's shape passes the shape's checks
// [spec:pgorm:req:personal.no-personal-data/test]    a table linking a subject and holding classified fields alone says `no_personal_data`, which its shape records
#[test]
fn an_entity_reaches_data_as_a_shape() -> Result<(), String> {
    struct Shapes {
        no_personal_data: [bool; 2],
        token_label: Option<String>,
        subjects: Vec<String>,
        refused: Vec<Vec<String>>,
    }
    fn shaped() -> Shapes {
        let shape = TableShape::of::<api_token::Entity>();
        Shapes {
            no_personal_data: [
                shape.declares_no_personal_data(),
                TableShape::of::<invoice::Entity>().declares_no_personal_data(),
            ],
            token_label: shape
                .columns()
                .iter()
                .find(|column| column.name().to_string() == "token")
                .and_then(TableColumn::personal_label),
            subjects: shape
                .columns()
                .iter()
                .filter_map(|column| column.def().get_subject().map(|s| s.name().to_owned()))
                .collect(),
            refused: [
                TableShape::of::<educator::Entity>(),
                TableShape::of::<message::Entity>(),
                TableShape::of::<joint_note::Entity>(),
                TableShape::of::<invoice::Entity>(),
                TableShape::of::<contract::Entity>(),
                TableShape::of::<api_token::Entity>(),
                TableShape::of::<tenant_note::Entity>(),
            ]
            .iter()
            .map(refusals)
            .collect(),
        }
    }
    fn as_derived(
        Shapes {
            no_personal_data,
            token_label,
            subjects,
            refused,
        }: Shapes,
    ) -> Result<(), String> {
        same(
            "api_token and invoice say no_personal_data",
            no_personal_data,
            [true, false],
        )?;
        same(
            "the token's label",
            token_label,
            Some("API token".to_owned()),
        )?;
        same(
            "api_token's subject columns",
            subjects,
            owned(&["educator"]),
        )?;
        same(
            "the entities' refusals",
            refused,
            vec![Vec::<String>::new(); 7],
        )
    }
    as_derived(shaped())
}

fn teaching() -> ActivityDef {
    ActivityDef::new("teaching", ["teaching"], Gate::None, Vec::<String>::new())
}

fn enrolment() -> CategoryDef {
    CategoryDef::personal("enrolment", [teaching()], Retain::UntilErasure, Erase::Null)
}

pub(crate) fn refusals(shape: &TableShape) -> Vec<String> {
    match shape.check_personal() {
        Ok(()) => Vec::new(),
        Err(PersonalError::Declaration(refusals)) => refusals,
        Err(other) => vec![other.to_string()],
    }
}

fn student(name: &str) -> TableColumn {
    TableColumn::new(
        name,
        ColumnType::BigInteger
            .def()
            .nullable()
            .subject(SubjectDef::new("student", ColumnType::BigInteger)),
    )
}

// [spec:pgorm:def:personal.as-data/test]    a table built as the program runs is refused for each declaration the derives refuse, in their words, each word a message the compile-time snapshots of `tests/personal-fail/` hold
// [spec:pgorm:req:personal.checks/test]    the run-time refusals of a shape: names, countries, purposes, a hold with no period, a period of 0, a link that is not a subject column, too few links or one twice, an `all` link of the wrong kind, a missing or unrelated `via`, a row of no or several subject columns, a `null` column that is not nullable, a `replace` unique or not converting, a `pseudonymise` column not text, an unwritable column, a subject column replacing or classified, and a classified category carrying a hold
// [spec:pgorm:req:personal.retention-clock/test]    a timed category's column with no clock, a `retain_from` that is no date or timestamp and a second `retain_from` are refused at run time
// [spec:pgorm:req:personal.no-personal-data/test]    `no_personal_data` beside a personal column is refused at run time
#[test]
fn a_shape_is_refused_in_the_derives_words() -> Result<(), String> {
    struct Case {
        refused: Vec<String>,
        expected: Vec<&'static str>,
    }
    fn refused() -> Vec<Case> {
        let personal = |category: CategoryDef, link: Link| {
            TableColumn::new("body", ColumnType::Text.def().personal(category, link))
        };
        let shape = |columns: Vec<TableColumn>| {
            TableShape::new(table("message"), columns).expect("a shape")
        };
        let cases: Vec<(TableShape, Vec<&'static str>)> = vec![
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(enrolment(), Link::Row),
                    ),
                ]),
                vec![],
            ),
            (
                shape(vec![TableColumn::new(
                    "body",
                    ColumnType::Text
                        .def()
                        .nullable()
                        .personal(enrolment(), Link::Row),
                )]),
                vec![
                    "`message.body` is personal in `enrolment`, and `message` holds no subject column: name the subjects it relates to with `of`",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    student("recipient_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(enrolment(), Link::Row),
                    ),
                ]),
                vec![
                    "`message.body` is personal in `enrolment`, and `message` holds more than one subject column: name the one it relates to with `of`",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    personal(enrolment(), Link::Column("sender_id".into())),
                ]),
                vec![
                    "`message.body` is personal in `enrolment`, which erases to `NULL`, and the column is not nullable: declare it `Option<..>` or `nullable`",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(enrolment(), Link::Column("id".into())),
                    ),
                ]),
                vec![
                    "`message.body` is linked to `id`, which is not a subject column of `message`",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text.def().nullable().personal(
                            enrolment(),
                            Link::Any(vec![Link::Column("sender_id".into())]),
                        ),
                    ),
                ]),
                vec![
                    "`message.body` is linked by `any(..)` of fewer than two links: one link is `of = <link>`",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text.def().nullable().personal(
                            enrolment(),
                            Link::All(vec!["sender_id".into(), "sender_id".into()]),
                        ),
                    ),
                ]),
                vec!["`message.body` names the link `sender_id` twice"],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    student("recipient_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text.def().nullable().personal(
                            enrolment(),
                            Link::All(vec!["sender_id".into(), "recipient_id".into()]),
                        ),
                    ),
                ]),
                vec![
                    "`message.body` is linked by `all(..)` to `sender_id`, which is not personal: each link of an `all` is personal in a category erasing to `NULL`",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .personal(enrolment(), Link::Via(table("educator"))),
                    ),
                ]),
                vec![
                    "`message.body` is linked `via` `educator`, which `message` is not `Related` to",
                ],
            ),
            (
                shape(vec![TableColumn::new(
                    "sender_id",
                    ColumnType::BigInteger
                        .def()
                        .subject(SubjectDef::new("student", ColumnType::BigInteger))
                        .classified(CategoryDef::classified(
                            "api_token",
                            Retain::UntilDeleted,
                            Erase::DeleteRow,
                        )),
                )]),
                vec![
                    "`message.sender_id` is a subject column, classified in `api_token`: a subject's identifier is personal data, so a subject column is `personal = ..` or neither",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Integer.def().personal(
                            CategoryDef::personal(
                                "score",
                                [teaching()],
                                Retain::UntilErasure,
                                Erase::Replace("x".into()),
                            ),
                            Link::Row,
                        ),
                    ),
                    TableColumn::new(
                        "code",
                        ColumnType::Integer.def().personal(
                            CategoryDef::personal(
                                "code",
                                [teaching()],
                                Retain::UntilErasure,
                                Erase::Pseudonymise,
                            ),
                            Link::Row,
                        ),
                    ),
                ]),
                vec![
                    "`message.body` is personal in `score`, which erases by `replace`, and its literal does not convert into the column's type",
                    "`message.code` is personal in `code`, which erases by `pseudonymise`, and the column is not text: a pseudonym is text",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text.def().personal(
                            CategoryDef::personal(
                                "invoice",
                                [],
                                Retain::For {
                                    period: Period::Years(0),
                                    from: None,
                                },
                                Erase::Pseudonymise,
                            )
                            .with_hold(HoldDef::new("Tax")),
                            Link::Row,
                        ),
                    ),
                ]),
                vec![
                    "the category `invoice` is kept for a period of 0: a period is `days(n)`, `months(n)` or `years(n)` with `n` positive",
                    "the category `invoice` names no activity: `activity` names the activity processing it, or a parenthesised list of several",
                    "the hold name `Tax` is not one pgorm takes: a hold's name is lowercase letters, digits and `_`, 1 to 63 bytes",
                    "`message.body` is personal in `invoice`, kept for a period with no clock to count it from: `invoice` names no `from`, and `message` has no `#[pgorm(retain_from)]` field",
                ],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new("ended_at", ColumnType::Text.def().nullable().retain_from()),
                    TableColumn::new("closed_at", ColumnType::Date.def().nullable().retain_from()),
                ]),
                vec![
                    "`message.ended_at` is `retain_from`, and a clock is a date, a timestamp or a timestamp with time zone, or an `Option` of one",
                    "`message.closed_at` is a second `retain_from` clock: a row has one clock, which every timed category on it counts from",
                ],
            ),
            (
                shape(vec![
                    TableColumn::new(
                        "sender_id",
                        ColumnType::BigInteger.def().subject(SubjectDef::new(
                            "a_subject_whose_name_runs_past_the_fifty_two_bytes_pgorm_takes",
                            ColumnType::BigInteger,
                        )),
                    ),
                    TableColumn::new(
                        "body",
                        ColumnType::Text.def().nullable().personal(
                            CategoryDef::personal(
                                "enrolment",
                                [ActivityDef::new(
                                    "teaching",
                                    Vec::<String>::new(),
                                    Gate::None,
                                    Vec::<String>::new(),
                                )
                                .with_recipient(RecipientDef::new(
                                    "hosting",
                                    RecipientKind::Processor,
                                    ["ZZ"],
                                ))
                                .with_recipient(RecipientDef::new(
                                    "mailer",
                                    RecipientKind::Processor,
                                    Vec::<String>::new(),
                                ))],
                                Retain::UntilErasure,
                                Erase::Null,
                            )
                            .with_hold(HoldDef::new("tax_records")),
                            Link::Row,
                        ),
                    ),
                ]),
                vec![
                    "the subject name `a_subject_whose_name_runs_past_the_fifty_two_bytes_pgorm_takes` is not one pgorm takes: a subject's name is lowercase letters, digits and `_`, 1 to 52 bytes, so that `unrestrict_<name>` fits PostgreSQL's 63-byte identifiers",
                    "the category `enrolment` names a hold and no period: a hold keeps its fields until their period ends, so a held category is kept `retain(for = <period>, from = <field>)`",
                    "the activity `teaching` names no purpose: `purposes` lists at least one",
                    "the recipient `hosting` names `ZZ`, which is no country's ISO 3166-1 alpha-2 code",
                    "the recipient `mailer` names no country: `countries` lists each country it receives or holds the data in",
                ],
            ),
            (
                shape(vec![student("sender_id"), personal(enrolment(), Link::Row)])
                    .no_personal_data(),
                vec!["`message` says `no_personal_data` and holds `body`, personal in `enrolment`"],
            ),
            (
                shape(vec![
                    student("sender_id"),
                    TableColumn::new(
                        "body",
                        ColumnType::Text
                            .def()
                            .nullable()
                            .identity()
                            .personal(enrolment(), Link::Row),
                    ),
                ]),
                vec![
                    "`message.body` is personal in `enrolment`, which erases by `null`, and the column is generated by the database, which erasure cannot write: only a category erasing by `delete_row` marks it",
                ],
            ),
            (
                shape(vec![TableColumn::new(
                    "token",
                    ColumnType::Text.def().classified(
                        CategoryDef::classified(
                            "api_token",
                            Retain::UntilDeleted,
                            Erase::DeleteRow,
                        )
                        .with_hold(HoldDef::new("tax_records")),
                    ),
                )]),
                vec![
                    "the classified category `api_token` carries a hold, which only a personal category does: classified data relates to no subject",
                ],
            ),
        ];
        cases
            .into_iter()
            .map(|(shape, expected)| Case {
                refused: refusals(&shape),
                expected,
            })
            .collect()
    }
    fn in_the_derives_words(cases: Vec<Case>) -> Result<(), String> {
        for Case { refused, expected } in cases {
            same("the refusals", refused, owned(&expected))?;
        }
        Ok(())
    }
    in_the_derives_words(refused())
}
