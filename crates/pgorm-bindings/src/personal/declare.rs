//! Personal-data declaration builders, closed-choice parsers, immediate
//! validation in Rust's exact words, and lowering of declared models' columns
//! and options into [`TableShape`].
// [spec:pgorm:req:bindings.personal-data]

use std::sync::Arc;

use pgorm::personal::check::{self, NameOf};
use pgorm::personal::{
    ActivityDef, CategoryDef, ClassificationDef, Declaration, Erase, FunctionSecurity, Gate,
    HoldDef, Level, Link, Period, RecipientDef, RecipientKind, Regime, RegimeFacts, Retain, Source,
    SubjectDef, WhenRestricted,
};
use pgorm::pgorm_query::{ColumnType, TableName};
use pgorm::{ColumnDef, TableShape};
use pgorm_app::Apps;
use pgorm_ccpa::Ccpa;
use pgorm_gdpr::{Gdpr, UkGdpr};

use crate::{Dialect, Failure, pick};

/// Pick a closed choice whose neutral snake_case spellings are formatted for
/// `dialect`.
pub(crate) fn pick_dialect<T: Clone>(
    value: Option<&str>,
    option: &str,
    dialect: Dialect,
    choices: &[(&str, T)],
) -> Result<T, Failure> {
    let spelled: Vec<(String, T)> = choices
        .iter()
        .map(|(neutral, meaning)| (dialect.option(neutral), meaning.clone()))
        .collect();
    let refs: Vec<(&str, T)> = spelled
        .iter()
        .map(|(text, meaning)| (text.as_str(), meaning.clone()))
        .collect();
    pick(value, &dialect.option(option), &refs).map_err(Failure::from)
}

/// Parse a recipient's `kind` closed choice (`processor`, `controller`,
/// `third_party` / `thirdParty`).
// [spec:pgorm:req:bindings.personal-data]
pub fn pick_recipient_kind(
    value: Option<&str>,
    dialect: Dialect,
) -> Result<RecipientKind, Failure> {
    pick_dialect(
        value,
        "kind",
        dialect,
        &[
            ("processor", RecipientKind::Processor),
            ("controller", RecipientKind::Controller),
            ("third_party", RecipientKind::ThirdParty),
        ],
    )
}

/// Parse an activity's `gate` closed choice (`opt_out`/`optOut`,
/// `opt_in`/`optIn`, `none`).
// [spec:pgorm:req:bindings.personal-data]
pub fn pick_gate(value: Option<&str>, dialect: Dialect) -> Result<Gate, Failure> {
    pick_dialect(
        value,
        "gate",
        dialect,
        &[
            ("opt_out", Gate::OptOut),
            ("opt_in", Gate::OptIn),
            ("none", Gate::None),
        ],
    )
}

/// Parse an activity's `when_restricted` closed choice (`stop`, `continue`).
// [spec:pgorm:req:bindings.personal-data]
pub fn pick_when_restricted(
    value: Option<&str>,
    dialect: Dialect,
) -> Result<WhenRestricted, Failure> {
    pick_dialect(
        value,
        "when_restricted",
        dialect,
        &[
            ("stop", WhenRestricted::Stop),
            ("continue", WhenRestricted::Continue),
        ],
    )
}

/// Parse an inventory's `functions` security closed choice (`definer`,
/// `invoker`).
// [spec:pgorm:req:bindings.personal-inventory]
pub fn pick_function_security(
    value: Option<&str>,
    dialect: Dialect,
) -> Result<FunctionSecurity, Failure> {
    pick_dialect(
        value,
        "functions",
        dialect,
        &[
            ("definer", FunctionSecurity::Definer),
            ("invoker", FunctionSecurity::Invoker),
        ],
    )
}

/// Parse a category's closed `retain` choice (`until_erasure`/`untilErasure`
/// for personal, `until_deleted`/`untilDeleted` for classified).
// [spec:pgorm:req:bindings.personal-data]
pub fn pick_retain(
    value: Option<&str>,
    personal: bool,
    dialect: Dialect,
) -> Result<Retain, Failure> {
    match personal {
        true => pick_dialect(
            value,
            "retain",
            dialect,
            &[("until_erasure", Retain::UntilErasure)],
        ),
        false => pick_dialect(
            value,
            "retain",
            dialect,
            &[("until_deleted", Retain::UntilDeleted)],
        ),
    }
}

/// Build a [`Period`] from exactly one of `days`, `months`, or `years`,
/// refusing zero or multiple units as [`Failure::Construction`].
// [spec:pgorm:req:bindings.personal-data]
pub fn period(
    days: Option<u32>,
    months: Option<u32>,
    years: Option<u32>,
    dialect: Dialect,
) -> Result<Period, Failure> {
    let chosen: Vec<(&str, Period)> = [
        days.map(|n| ("days", Period::Days(n))),
        months.map(|n| ("months", Period::Months(n))),
        years.map(|n| ("years", Period::Years(n))),
    ]
    .into_iter()
    .flatten()
    .collect();
    if chosen.len() != 1 {
        return Err(Failure::Construction(format!(
            "a retention period takes exactly one of {}, {}, or {}",
            dialect.option("days"),
            dialect.option("months"),
            dialect.option("years"),
        )));
    }
    let (_, period) = chosen[0];
    let amount = match period {
        Period::Days(n) | Period::Months(n) | Period::Years(n) => n,
    };
    if amount == 0 {
        return Err(Failure::Construction(
            "a period is `days(n)`, `months(n)` or `years(n)` with `n` positive".to_owned(),
        ));
    }
    Ok(period)
}

/// Build a timed [`Retain::For`] (`retain_for(days, months, years, from)`).
// [spec:pgorm:req:bindings.personal-data]
pub fn retain_for(
    days: Option<u32>,
    months: Option<u32>,
    years: Option<u32>,
    from: Option<String>,
    dialect: Dialect,
) -> Result<Retain, Failure> {
    let period = period(days, months, years, dialect)?;
    Ok(Retain::For { period, from })
}

/// Parse a category's closed `erase` choice (`null`, `pseudonymise`,
/// `delete_row`/`deleteRow`). `replace(value)` constructs [`Erase::Replace`]
/// directly.
// [spec:pgorm:req:bindings.personal-data]
pub fn pick_erase(value: Option<&str>, dialect: Dialect) -> Result<Erase, Failure> {
    pick_dialect(
        value,
        "erase",
        dialect,
        &[
            ("null", Erase::Null),
            ("pseudonymise", Erase::Pseudonymise),
            ("delete_row", Erase::DeleteRow),
        ],
    )
}

/// Parse a category's `source` closed choice (`subject`, `derived`) or a
/// named third party (`third_party`).
// [spec:pgorm:req:bindings.personal-data]
pub fn pick_source(
    value: Option<&str>,
    third_party: Option<String>,
    dialect: Dialect,
) -> Result<Source, Failure> {
    if let Some(name) = third_party {
        if value.is_some() {
            return Err(Failure::Construction(
                "a category's source is either a closed choice or a third party, not both"
                    .to_owned(),
            ));
        }
        if name.trim().is_empty() {
            return Err(Failure::Construction(
                "a third-party source must name the third party".to_owned(),
            ));
        }
        return Ok(Source::ThirdParty(name));
    }
    pick_dialect(
        value,
        "source",
        dialect,
        &[("subject", Source::Subject), ("derived", Source::Derived)],
    )
}

/// Inputs to declare a data subject.
#[derive(Clone, Debug)]
pub struct SubjectSpec {
    /// Subject name (1..=52 lowercase ASCII, digits, `_`).
    pub name: String,
    /// PostgreSQL column type of the subject's identifier.
    pub key_type: ColumnType,
    /// Optional human-readable label (defaults to `name`).
    pub label: Option<String>,
    /// Optional schema name for the generated layer (defaults to `pgorm_personal`).
    pub layer: Option<String>,
}

/// Build and immediately validate a [`SubjectDef`] in Rust's exact words.
// [spec:pgorm:req:bindings.personal-data]
pub fn build_subject(spec: SubjectSpec) -> Result<SubjectDef, Failure> {
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Subject, &spec.name));
    let mut def = SubjectDef::new(spec.name, spec.key_type);
    if let Some(label) = spec.label {
        def = def.with_label(label);
    }
    if let Some(layer) = spec.layer {
        push_refusal(&mut refusals, check::layer(def.name(), &layer));
        def = def.with_layer(layer);
    }
    finish_validation(def, refusals)
}

/// Inputs to declare a recipient.
#[derive(Clone, Debug)]
pub struct RecipientSpec {
    /// Recipient name.
    pub name: String,
    /// Optional human-readable label.
    pub label: Option<String>,
    /// Who the recipient is to the program.
    pub kind: RecipientKind,
    /// ISO 3166-1 alpha-2 country codes.
    pub countries: Vec<String>,
    /// Attached regime facts (`gdpr`, `uk_gdpr`, `ccpa`, `app`, and custom).
    pub facts: RegimeFacts,
}

/// Build and immediately validate a [`RecipientDef`] (including first-party
/// regime facts) in Rust's exact words.
// [spec:pgorm:req:bindings.personal-data]
pub fn build_recipient(spec: RecipientSpec) -> Result<RecipientDef, Failure> {
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Recipient, &spec.name));
    push_refusal(
        &mut refusals,
        check::countries(&spec.name, spec.countries.len()),
    );
    for code in &spec.countries {
        push_refusal(&mut refusals, check::country(&spec.name, code));
    }
    let mut def = RecipientDef::new(spec.name, spec.kind, spec.countries).with_facts(spec.facts);
    if let Some(label) = spec.label {
        def = def.with_label(label);
    }
    validate_builtin_regime_facts(Declaration::Recipient(&def), &mut refusals);
    finish_validation(def, refusals)
}

/// Inputs to declare a processing activity.
#[derive(Clone, Debug)]
pub struct ActivitySpec {
    /// Activity name.
    pub name: String,
    /// Optional human-readable label.
    pub label: Option<String>,
    /// Purposes (at least one).
    pub purposes: Vec<String>,
    /// Recipients disclosed to.
    pub recipients: Vec<RecipientDef>,
    /// Choice gate (`opt_out`, `opt_in`, or `none`).
    pub gate: Gate,
    /// Automated decision descriptions.
    pub automated_decisions: Vec<String>,
    /// Behavior when a subject is restricted.
    pub when_restricted: WhenRestricted,
    /// Whether performed as a processor on behalf of a customer.
    pub processor: bool,
    /// Attached regime facts.
    pub facts: RegimeFacts,
}

/// Build and immediately validate an [`ActivityDef`] (including first-party
/// regime facts) in Rust's exact words.
// [spec:pgorm:req:bindings.personal-data]
pub fn build_activity(spec: ActivitySpec) -> Result<ActivityDef, Failure> {
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Activity, &spec.name));
    push_refusal(
        &mut refusals,
        check::purposes(&spec.name, spec.purposes.len()),
    );
    let mut def = ActivityDef::new(
        spec.name,
        spec.purposes,
        spec.gate,
        spec.automated_decisions,
    )
    .with_when_restricted(spec.when_restricted)
    .with_facts(spec.facts);
    if let Some(label) = spec.label {
        def = def.with_label(label);
    }
    if spec.processor {
        def = def.as_processor();
    }
    for recipient in spec.recipients {
        def = def.with_recipient(recipient);
    }
    validate_builtin_regime_facts(Declaration::Activity(&def), &mut refusals);
    finish_validation(def, refusals)
}

/// Inputs to declare a legal hold.
#[derive(Clone, Debug)]
pub struct HoldSpec {
    /// Hold name.
    pub name: String,
    /// Optional human-readable label.
    pub label: Option<String>,
    /// Attached regime facts.
    pub facts: RegimeFacts,
}

/// Build and immediately validate a [`HoldDef`] (including first-party regime
/// facts) in Rust's exact words.
// [spec:pgorm:req:bindings.personal-data]
pub fn build_hold(spec: HoldSpec) -> Result<HoldDef, Failure> {
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Hold, &spec.name));
    let mut def = HoldDef::new(spec.name).with_facts(spec.facts);
    if let Some(label) = spec.label {
        def = def.with_label(label);
    }
    validate_builtin_regime_facts(Declaration::Hold(&def), &mut refusals);
    finish_validation(def, refusals)
}

/// Build and immediately validate a [`ClassificationDef`] from its name and
/// levels `(name, optional_label)` in rank order (lowest first).
// [spec:pgorm:req:bindings.personal-data]
pub fn build_classification(
    name: impl Into<String>,
    levels: Vec<(String, Option<String>)>,
) -> Result<ClassificationDef, Failure> {
    let name = name.into();
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Scheme, &name));
    if levels.is_empty() {
        refusals.push(format!(
            "the classification scheme `{name}` declares no levels"
        ));
    }
    let mut def = ClassificationDef::new(&name);
    let mut seen: Vec<String> = Vec::with_capacity(levels.len());
    for (level_name, label) in levels {
        push_refusal(&mut refusals, check::name(NameOf::Level, &level_name));
        if seen.contains(&level_name) {
            refusals.push(format!(
                "the classification scheme `{name}` declares the level `{level_name}` twice"
            ));
        } else {
            seen.push(level_name.clone());
        }
        let label = label.unwrap_or_else(|| level_name.clone());
        def = def.with_level(level_name, label);
    }
    finish_validation(def, refusals)
}

/// Inputs to declare a personal-data category.
#[derive(Clone, Debug)]
pub struct PersonalCategorySpec {
    /// Category name.
    pub name: String,
    /// Optional human-readable label.
    pub label: Option<String>,
    /// Processing activities serving this category (at least one).
    pub activities: Vec<ActivityDef>,
    /// Retention rule.
    pub retain: Retain,
    /// Erasure strategy.
    pub erase: Erase,
    /// Optional legal hold keeping fields past erasure until period ends.
    pub hold: Option<HoldDef>,
    /// Optional classification level.
    pub level: Option<Level>,
    /// Data source (defaults to `Source::Subject`).
    pub source: Source,
    /// Optional PostgreSQL Anonymizer masking rule.
    pub anon: Option<String>,
    /// Attached regime facts.
    pub facts: RegimeFacts,
}

/// Build and immediately validate a personal [`CategoryDef`] (including
/// first-party regime facts and cross-declaration checks) in Rust's exact
/// words.
// [spec:pgorm:req:bindings.personal-data]
pub fn build_personal_category(spec: PersonalCategorySpec) -> Result<CategoryDef, Failure> {
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Category, &spec.name));
    if matches!(spec.retain, Retain::UntilDeleted) {
        refusals.push(format!(
            "the personal category `{}` uses `until_deleted`, which is for classified categories: \
             use `until_erasure` or `retain_for(..)`",
            spec.name
        ));
    }
    if let Retain::For { period, .. } = &spec.retain {
        let amount = match *period {
            Period::Days(n) | Period::Months(n) | Period::Years(n) => n,
        };
        push_refusal(&mut refusals, check::period(&spec.name, amount));
    }
    push_refusal(
        &mut refusals,
        check::activities(&spec.name, spec.activities.len()),
    );
    push_refusal(
        &mut refusals,
        check::hold(&spec.name, spec.hold.is_some(), spec.retain.is_timed()),
    );
    let mut def = CategoryDef::personal(spec.name, spec.activities, spec.retain, spec.erase)
        .with_source(spec.source)
        .with_facts(spec.facts);
    if let Some(label) = spec.label {
        def = def.with_label(label);
    }
    if let Some(hold) = spec.hold {
        def = def.with_hold(hold);
    }
    if let Some(level) = spec.level {
        def = def.with_level(level);
    }
    if let Some(anon) = spec.anon {
        def = def.with_anon(anon);
    }
    validate_builtin_regime_facts(Declaration::Category(&def), &mut refusals);
    finish_validation(def, refusals)
}

/// Inputs to declare a classified-data category (relating to no subject).
#[derive(Clone, Debug)]
pub struct ClassifiedCategorySpec {
    /// Category name.
    pub name: String,
    /// Optional human-readable label.
    pub label: Option<String>,
    /// Retention rule (`until_deleted` or timed `retain_for`).
    pub retain: Retain,
    /// Erasure strategy.
    pub erase: Erase,
    /// Optional classification level.
    pub level: Option<Level>,
    /// Optional PostgreSQL Anonymizer masking rule.
    pub anon: Option<String>,
}

/// Build and immediately validate a classified [`CategoryDef`] in Rust's exact
/// words.
// [spec:pgorm:req:bindings.personal-data]
pub fn build_classified_category(spec: ClassifiedCategorySpec) -> Result<CategoryDef, Failure> {
    let mut refusals = Vec::new();
    push_refusal(&mut refusals, check::name(NameOf::Category, &spec.name));
    if matches!(spec.retain, Retain::UntilErasure) {
        refusals.push(format!(
            "the classified category `{}` uses `until_erasure`, which is for personal categories: \
             use `until_deleted` or `retain_for(..)`",
            spec.name
        ));
    }
    if let Retain::For { period, .. } = &spec.retain {
        let amount = match *period {
            Period::Days(n) | Period::Months(n) | Period::Years(n) => n,
        };
        push_refusal(&mut refusals, check::period(&spec.name, amount));
    }
    let mut def = CategoryDef::classified(spec.name, spec.retain, spec.erase);
    if let Some(label) = spec.label {
        def = def.with_label(label);
    }
    if let Some(level) = spec.level {
        def = def.with_level(level);
    }
    if let Some(anon) = spec.anon {
        def = def.with_anon(anon);
    }
    finish_validation(def, refusals)
}

/// How a declared model's personal column links to its subject(s).
// [spec:pgorm:req:bindings.personal-data]
#[derive(Clone, Debug, PartialEq)]
pub enum ColumnLink {
    /// Default: the row's single subject column (or the column itself if it is
    /// a subject column).
    Row,
    /// Named subject column on the same table (`of = "sender_id"`).
    Column(String),
    /// Belongs-to target model (`of = via(model)`).
    Via(TableName),
    /// Any of several links (`of = any(...)`).
    Any(Vec<ColumnLink>),
    /// All of several subject columns on the same table (`of = all(...)`).
    All(Vec<String>),
}

impl ColumnLink {
    /// Lower into pgorm's [`Link`].
    pub fn into_link(self) -> Link {
        match self {
            Self::Row => Link::Row,
            Self::Column(name) => Link::Column(name),
            Self::Via(table) => Link::Via(table),
            Self::Any(links) => Link::Any(links.into_iter().map(Self::into_link).collect()),
            Self::All(names) => Link::All(names),
        }
    }
}

/// Personal/classified options read from a declared model's column.
// [spec:pgorm:req:bindings.personal-data]
#[derive(Clone, Debug, Default)]
pub struct ColumnPersonalOptions {
    /// The model's field name (stored via `ColumnDef::personal_field` for
    /// exports and reports).
    pub field: String,
    /// Subject declared on this column (`subject = EducatorId`).
    pub subject: Option<Arc<SubjectDef>>,
    /// Personal category (`personal = CvAnswer`).
    pub personal: Option<Arc<CategoryDef>>,
    /// Classified category (`classified = ApiToken`).
    pub classified: Option<Arc<CategoryDef>>,
    /// Explicit subject link (`of = ...`).
    pub of: Option<ColumnLink>,
    /// Retention clock flag (`retain_from = true`).
    pub retain_from: bool,
    /// Custom label (`personal_label = "..."`).
    pub personal_label: Option<String>,
}

/// Apply personal/classified options to a declared model's [`ColumnDef`],
/// validating immediately that a subject column's type matches its subject's
/// key type and that `personal`/`classified` are not both set.
// [spec:pgorm:req:bindings.personal-data]
pub fn apply_column_personal(
    mut def: ColumnDef,
    column_name: &str,
    opts: ColumnPersonalOptions,
) -> Result<ColumnDef, Failure> {
    if opts.personal.is_some() && opts.classified.is_some() {
        return Err(Failure::Construction(format!(
            "column `{column_name}` cannot declare both `personal` and `classified`"
        )));
    }
    if let Some(subject) = opts.subject {
        if !same_column_kind(def.get_column_type(), subject.key_type()) {
            return Err(Failure::Construction(format!(
                "subject column `{column_name}` has type `{}` but subject `{}` requires `{}`",
                def.get_column_type().to_sql_string(),
                subject.name(),
                subject.key_type().to_sql_string(),
            )));
        }
        def = def.subject(subject);
    }
    if let Some(category) = opts.personal {
        let link = opts.of.map_or(Link::Row, ColumnLink::into_link);
        def = def.personal(category, link);
        if !opts.field.is_empty() {
            def = def.personal_field(opts.field);
        }
        if let Some(label) = opts.personal_label {
            def = def.personal_label(label);
        }
    } else if let Some(category) = opts.classified {
        if opts.of.is_some() {
            return Err(Failure::Construction(format!(
                "classified column `{column_name}` cannot take `of`: classified data relates to \
                 no subject"
            )));
        }
        def = def.classified(category);
        if !opts.field.is_empty() {
            def = def.personal_field(opts.field);
        }
        if let Some(label) = opts.personal_label {
            def = def.personal_label(label);
        }
    } else if opts.of.is_some() {
        return Err(Failure::Construction(format!(
            "column `{column_name}` sets `of` without `personal`"
        )));
    }
    if opts.retain_from {
        def = def.retain_from();
    }
    Ok(def)
}

/// Apply model-level personal options (`no_personal_data`, `gated`) and
/// declared scope columns `(scope_name, column_name)` to `shape`, then
/// validate immediately with [`TableShape::check_personal`] in Rust's exact
/// words.
// [spec:pgorm:req:bindings.personal-data]
pub fn apply_table_personal(
    mut shape: TableShape,
    no_personal_data: bool,
    gated: bool,
    scopes: &[(String, String)],
) -> Result<TableShape, Failure> {
    if no_personal_data {
        shape = shape.no_personal_data();
    }
    if gated {
        shape = shape.gated();
    }
    for (scope_name, column_name) in scopes {
        shape = shape
            .with_named_scope(scope_name.clone(), column_name)
            .map_err(|err| Failure::Construction(err.to_string()))?;
    }
    shape
        .check_personal()
        .map_err(|err| Failure::Construction(err.to_string()))?;
    Ok(shape)
}

fn same_column_kind(a: &ColumnType, b: &ColumnType) -> bool {
    unwrap_domain(a).to_sql_string() == unwrap_domain(b).to_sql_string()
}

fn unwrap_domain(ty: &ColumnType) -> &ColumnType {
    match ty {
        ColumnType::Domain { base, .. } => unwrap_domain(base),
        other => other,
    }
}

fn push_refusal(refusals: &mut Vec<String>, refusal: check::Refusal<'_>) {
    if let Some(message) = refusal.message()
        && !refusals.contains(&message)
    {
        refusals.push(message);
    }
}

type RegimeRefusalCheck = fn(Declaration<'_>, &str) -> Vec<String>;

fn validate_builtin_regime_facts(declaration: Declaration<'_>, refusals: &mut Vec<String>) {
    let facts = declaration.facts();
    let checks: [(&str, RegimeRefusalCheck); 4] = [
        (Gdpr::NAME, Gdpr::refusals),
        (UkGdpr::NAME, UkGdpr::refusals),
        (Ccpa::NAME, Ccpa::refusals),
        (Apps::NAME, Apps::refusals),
    ];
    for (regime, check_fn) in checks {
        if let Some(json) = facts.get(regime) {
            for refusal in check_fn(declaration, json) {
                if !refusals.contains(&refusal) {
                    refusals.push(refusal);
                }
            }
        }
    }
}

fn finish_validation<T>(value: T, refusals: Vec<String>) -> Result<T, Failure> {
    match refusals.is_empty() {
        true => Ok(value),
        false => Err(Failure::Construction(refusals.join("; "))),
    }
}
