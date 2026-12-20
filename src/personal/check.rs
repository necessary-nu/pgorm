//! The refusals of `personal.checks` as constant functions over facts.
//!
//! The derives evaluate them as the crate compiles, each in a `const` the
//! compiler must evaluate, and [`TableShape::check_personal`] as the program
//! runs, over facts read from the shape: one set of functions, so a
//! declaration is refused in the same words at either time. A refusal is the
//! parts of its message, which a derive's `const` joins into one string and
//! panics with, and a run-time check joins into a `String`.
//!
//! [`TableShape::check_personal`]: crate::TableShape::check_personal

use super::countries::ISO_3166_ALPHA_2;

/// The most parts one refusal's message is joined from.
const PARTS: usize = 16;

/// A refusal's message, as the parts it is joined from, or none.
#[derive(Clone, Copy, Debug)]
pub struct Refusal<'a> {
    parts: [&'a str; PARTS],
    count: usize,
}

impl<'a> Refusal<'a> {
    pub const NONE: Self = Self {
        parts: [""; PARTS],
        count: 0,
    };

    /// The refusal whose message is `parts` joined, at most 16 of them: what
    /// a regime's checks word their own refusals by.
    pub const fn of(parts: &[&'a str]) -> Self {
        let mut refusal = Self::NONE;
        while refusal.count < parts.len() && refusal.count < PARTS {
            refusal.parts[refusal.count] = parts[refusal.count];
            refusal.count += 1;
        }
        refusal
    }

    pub const fn is_refused(&self) -> bool {
        self.count > 0
    }

    pub const fn len(&self) -> usize {
        let mut total = 0;
        let mut index = 0;
        while index < self.count {
            total += self.parts[index].len();
            index += 1;
        }
        total
    }

    /// Whether the message is empty, which it is only when there is no
    /// refusal.
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The message's bytes, `N` being its [`len`](Self::len).
    pub const fn bytes<const N: usize>(&self) -> [u8; N] {
        let mut out = [0u8; N];
        let mut at = 0;
        let mut index = 0;
        while index < self.count {
            let part = self.parts[index].as_bytes();
            let mut byte = 0;
            while byte < part.len() && at < N {
                out[at] = part[byte];
                at += 1;
                byte += 1;
            }
            index += 1;
        }
        out
    }

    /// The message, `None` for no refusal.
    pub fn message(&self) -> Option<String> {
        self.is_refused().then(|| self.parts[..self.count].concat())
    }
}

/// The text [`Refusal::bytes`] holds, which a derive's `const` panics with.
pub const fn text(bytes: &[u8]) -> &str {
    match core::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => "a personal-data declaration is refused",
    }
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

pub const fn position(list: &[&str], item: &str) -> Option<usize> {
    let mut index = 0;
    while index < list.len() {
        if same(list[index], item) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// What a declaration's name names, for the words its refusal is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameOf {
    /// A subject's: at most 52 bytes.
    Subject,
    Recipient,
    Activity,
    Hold,
    /// A category's, personal or classified.
    Category,
    Scheme,
    Level,
    /// A regime's, which names it in the catalog, the reports and its
    /// facts.
    Regime,
}

/// The longest name a subject takes, so that `unrestrict_<name>`, the
/// longest name pgorm gives one, fits PostgreSQL's 63-byte identifiers.
pub const SUBJECT_NAME_MAX: usize = 52;

/// The longest name any other declaration takes, PostgreSQL's identifier
/// limit.
pub const NAME_MAX: usize = 63;

const fn takes(name: &str, max: usize) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > max {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_') {
            return false;
        }
        index += 1;
    }
    true
}

/// Refuse a name pgorm would not take: one of lowercase letters, digits and
/// `_`, of 1 to 52 bytes for a subject and 1 to 63 for anything else.
// [spec:pgorm:def:personal.subject]
// [spec:pgorm:req:personal.checks]
pub const fn name<'a>(of: NameOf, name: &'a str) -> Refusal<'a> {
    let (kind, max) = match of {
        NameOf::Subject => ("subject", SUBJECT_NAME_MAX),
        NameOf::Recipient => ("recipient", NAME_MAX),
        NameOf::Activity => ("activity", NAME_MAX),
        NameOf::Hold => ("hold", NAME_MAX),
        NameOf::Category => ("category", NAME_MAX),
        NameOf::Scheme => ("classification scheme", NAME_MAX),
        NameOf::Level => ("level", NAME_MAX),
        NameOf::Regime => ("regime", NAME_MAX),
    };
    if takes(name, max) {
        return Refusal::NONE;
    }
    match of {
        NameOf::Subject => Refusal::of(&[
            "the subject name `",
            name,
            "` is not one pgorm takes: a subject's name is lowercase letters, digits and `_`, \
             1 to 52 bytes, so that `unrestrict_<name>` fits PostgreSQL's 63-byte identifiers",
        ]),
        _ => Refusal::of(&[
            "the ",
            kind,
            " name `",
            name,
            "` is not one pgorm takes: a ",
            kind,
            "'s name is lowercase letters, digits and `_`, 1 to 63 bytes",
        ]),
    }
}

/// Refuse a subject's layer that names no schema PostgreSQL holds: empty, or
/// past its 63-byte identifiers.
// [spec:pgorm:def:personal.subject]
pub const fn layer<'a>(subject: &'a str, layer: &'a str) -> Refusal<'a> {
    if !layer.is_empty() && layer.len() <= NAME_MAX {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the subject `",
        subject,
        "`'s layer `",
        layer,
        "` names no schema: a layer is 1 to 63 bytes, PostgreSQL's identifier limit",
    ])
}

/// Whether `code` is one a country holds: an officially assigned ISO 3166-1
/// alpha-2 code.
pub const fn is_country(code: &str) -> bool {
    position(&ISO_3166_ALPHA_2, code).is_some()
}

/// Refuse a recipient's country code no country holds.
// [spec:pgorm:def:personal.recipient]
pub const fn country<'a>(recipient: &'a str, code: &'a str) -> Refusal<'a> {
    if is_country(code) {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the recipient `",
        recipient,
        "` names `",
        code,
        "`, which is no country's ISO 3166-1 alpha-2 code",
    ])
}

/// Refuse a recipient naming no country.
// [spec:pgorm:def:personal.recipient]
pub const fn countries(recipient: &str, count: usize) -> Refusal<'_> {
    if count > 0 {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the recipient `",
        recipient,
        "` names no country: `countries` lists each country it receives or holds the data in",
    ])
}

/// Refuse an activity naming no purpose.
// [spec:pgorm:def:personal.activity]
pub const fn purposes(activity: &str, count: usize) -> Refusal<'_> {
    if count > 0 {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` names no purpose: `purposes` lists at least one",
    ])
}

/// Refuse a personal category no activity processes.
// [spec:pgorm:def:personal.category]
pub const fn activities(category: &str, count: usize) -> Refusal<'_> {
    if count > 0 {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the category `",
        category,
        "` names no activity: `activity` names the activity processing it, or a \
         parenthesised list of several",
    ])
}

/// Refuse a category kept for a period of no length.
// [spec:pgorm:def:personal.category]
pub const fn period(category: &str, amount: u32) -> Refusal<'_> {
    if amount > 0 {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the category `",
        category,
        "` is kept for a period of 0: a period is `days(n)`, `months(n)` or `years(n)` \
         with `n` positive",
    ])
}

/// Refuse a category held past a subject's erasure with no period to end the
/// hold.
// [spec:pgorm:def:personal.category]
// [spec:pgorm:req:personal.checks]
pub const fn hold(category: &str, held: bool, timed: bool) -> Refusal<'_> {
    if !held || timed {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the category `",
        category,
        "` names a hold and no period: a hold keeps its fields until their period ends, so \
         a held category is kept `retain(for = <period>, from = <field>)`",
    ])
}

/// Refuse what a classified category cannot carry, which only a category
/// built as the program runs could: a hold, a source, or a regime's facts.
// [spec:pgorm:def:personal.classified]
pub const fn classified<'a>(
    category: &'a str,
    held: bool,
    sourced: bool,
    facts: bool,
) -> Refusal<'a> {
    let carried = if held {
        "a hold"
    } else if sourced {
        "a source"
    } else if facts {
        "a regime's facts"
    } else {
        return Refusal::NONE;
    };
    Refusal::of(&[
        "the classified category `",
        category,
        "` carries ",
        carried,
        ", which only a personal category does: classified data relates to no subject",
    ])
}

/// How a category's fields are erased, as its checks read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EraseFacts {
    Null,
    Replace,
    Pseudonymise,
    DeleteRow,
}

impl EraseFacts {
    const fn word(self) -> &'static str {
        match self {
            Self::Null => "`null`",
            Self::Replace => "`replace`",
            Self::Pseudonymise => "`pseudonymise`",
            Self::DeleteRow => "`delete_row`",
        }
    }
}

/// What the checks of a model's field read of its category.
#[derive(Clone, Copy, Debug)]
pub struct CategoryFacts<'a> {
    pub name: &'a str,
    /// Whether it is a personal category, rather than a classified one.
    pub personal: bool,
    pub erase: EraseFacts,
    pub timed: bool,
    /// The column its period is counted from, where it names one.
    pub from: Option<&'a str>,
}

/// What a field declares of its data, and what its category is as far as
/// the checks can see: `None` for a key naming a type that is no category.
#[derive(Clone, Copy, Debug)]
pub enum DataFacts<'a> {
    None,
    Personal {
        /// The category as the field's key writes it.
        written: &'a str,
        /// The category, or `None` where `written` is no `DataCategory`.
        category: Option<CategoryFacts<'a>>,
    },
    Classified {
        /// The category as the field's key writes it.
        written: &'a str,
        /// The category, or `None` where `written` is no `DataCategory`.
        category: Option<CategoryFacts<'a>>,
    },
}

/// One link of an `of`: a column of the row, or `via` an entity.
#[derive(Clone, Copy, Debug)]
pub enum LinkItem<'a> {
    /// A column of the same row, which must be a subject column.
    Column(&'a str),
    /// `via(E)`: the subject of the row a belongs-to relation reaches.
    Via { target: &'a str, related: bool },
}

impl<'a> LinkItem<'a> {
    const fn named(&self) -> &'a str {
        match *self {
            Self::Column(name) => name,
            Self::Via { target, .. } => target,
        }
    }

    const fn same(&self, other: &LinkItem<'_>) -> bool {
        match (self, other) {
            (Self::Column(a), LinkItem::Column(b)) => same(a, b),
            (Self::Via { target: a, .. }, LinkItem::Via { target: b, .. }) => same(a, b),
            _ => false,
        }
    }
}

/// What an `of` says.
#[derive(Clone, Copy, Debug)]
pub enum LinkFacts<'a> {
    One(LinkItem<'a>),
    Any(&'a [LinkItem<'a>]),
    All(&'a [&'a str]),
}

/// What the checks read of one column of a model.
#[derive(Clone, Copy, Debug)]
pub struct ColumnFacts<'a> {
    pub name: &'a str,
    /// The subject whose identifier the column holds, if it is a subject
    /// column.
    pub subject: Option<&'a str>,
    pub data: DataFacts<'a>,
    /// The `of` the field itself gives.
    pub of: Option<LinkFacts<'a>>,
    pub nullable: bool,
    /// Whether it is unique on its own.
    pub unique: bool,
    /// Whether the field is `ignore`d, reading no column.
    pub ignored: bool,
    /// Whether the database generates it: an identity or a generated
    /// column.
    pub generated: bool,
    /// Whether it is immutable, a scope column among them.
    pub immutable: bool,
    pub primary_key: bool,
    pub text: bool,
    /// Whether it holds a date, a timestamp or a timestamp with time zone.
    pub clock: bool,
    pub retain_from: bool,
    /// Whether its category's replacement, where it replaces, converts into
    /// its type.
    pub replacement_fits: bool,
}

/// What the checks read of one model.
#[derive(Clone, Copy, Debug)]
pub struct TableFacts<'a> {
    /// The model, as a refusal names it: its table.
    pub model: &'a str,
    pub columns: &'a [ColumnFacts<'a>],
    /// The `of` the container gives every personal field giving none.
    pub of: Option<LinkFacts<'a>>,
    pub no_personal_data: bool,
}

const fn find<'a, 'b>(table: &'b TableFacts<'a>, name: &str) -> Option<&'b ColumnFacts<'a>> {
    let mut index = 0;
    while index < table.columns.len() {
        if !table.columns[index].ignored && same(table.columns[index].name, name) {
            return Some(&table.columns[index]);
        }
        index += 1;
    }
    None
}

/// The row's one subject column, or `""` where it holds none or several: the
/// column a personal field giving no `of` is linked by.
// [spec:pgorm:def:personal.field]
pub const fn row_subject<'a>(table: &TableFacts<'a>) -> &'a str {
    let mut found = "";
    let mut count = 0;
    let mut index = 0;
    while index < table.columns.len() {
        let column = &table.columns[index];
        if column.subject.is_some() && !column.ignored {
            found = column.name;
            count += 1;
        }
        index += 1;
    }
    if count == 1 { found } else { "" }
}

const fn subject_columns(table: &TableFacts<'_>) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index < table.columns.len() {
        if table.columns[index].subject.is_some() && !table.columns[index].ignored {
            count += 1;
        }
        index += 1;
    }
    count
}

const fn has_retain_from(table: &TableFacts<'_>) -> bool {
    let mut index = 0;
    while index < table.columns.len() {
        if table.columns[index].retain_from {
            return true;
        }
        index += 1;
    }
    false
}

/// Refuse what the column at `index` of `table` declares and cannot mean:
/// each refusal of `personal.checks`, `personal.retention-clock` and
/// `personal.no-personal-data` a field's declaration can earn, naming the
/// model, the column and the category.
// [spec:pgorm:req:personal.checks]
// [spec:pgorm:req:personal.retention-clock]
// [spec:pgorm:req:personal.no-personal-data]
// [spec:pgorm:def:personal.field]
pub const fn column<'a>(table: &TableFacts<'a>, index: usize) -> Refusal<'a> {
    let model = table.model;
    let column = &table.columns[index];
    let name = column.name;
    if column.retain_from {
        if !column.clock {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is `retain_from`, and a clock is a date, a timestamp or a timestamp with \
                 time zone, or an `Option` of one",
            ]);
        }
        let mut earlier = 0;
        while earlier < index {
            if table.columns[earlier].retain_from {
                return Refusal::of(&[
                    "`",
                    model,
                    ".",
                    name,
                    "` is a second `retain_from` clock: a row has one clock, which every timed \
                     category on it counts from",
                ]);
            }
            earlier += 1;
        }
    }
    let (written, category, personal) = match column.data {
        DataFacts::None => return Refusal::NONE,
        DataFacts::Personal { written, category } => (written, category, true),
        DataFacts::Classified { written, category } => (written, category, false),
    };
    let verb = if personal { "personal" } else { "classified" };
    let Some(category) = category else {
        return if personal {
            Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is personal in `",
                written,
                "`, which is not a `PersonalData` category: derive `PersonalData` on it",
            ])
        } else {
            Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is classified in `",
                written,
                "`, which is not a `ClassifiedData` category: derive `ClassifiedData` on it",
            ])
        };
    };
    let kind = category.name;
    if personal && !category.personal {
        return Refusal::of(&[
            "`",
            model,
            ".",
            name,
            "` is personal in `",
            kind,
            "`, a classified category: a personal field names a `PersonalData` category, and \
             a classified one is `classified = ..`",
        ]);
    }
    if !personal && category.personal {
        return Refusal::of(&[
            "`",
            model,
            ".",
            name,
            "` is classified in `",
            kind,
            "`, a `PersonalData` category: a classified field names a `ClassifiedData` \
             category, and a personal one is `personal = ..`",
        ]);
    }
    if personal && table.no_personal_data {
        return Refusal::of(&[
            "`",
            model,
            "` says `no_personal_data` and holds `",
            name,
            "`, personal in `",
            kind,
            "`",
        ]);
    }
    if !matches!(category.erase, EraseFacts::DeleteRow) {
        let unwritable = if column.ignored {
            "`ignore`d, reading no column"
        } else if column.generated {
            "generated by the database"
        } else if column.immutable {
            "immutable"
        } else if column.primary_key {
            "part of the primary key"
        } else {
            ""
        };
        if !unwritable.is_empty() {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is ",
                verb,
                " in `",
                kind,
                "`, which erases by ",
                category.erase.word(),
                ", and the column is ",
                unwritable,
                ", which erasure cannot write: only a category erasing by `delete_row` marks it",
            ]);
        }
    }
    match category.erase {
        EraseFacts::Null if !column.nullable => {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is ",
                verb,
                " in `",
                kind,
                "`, which erases to `NULL`, and the column is not nullable: declare it \
                 `Option<..>` or `nullable`",
            ]);
        }
        EraseFacts::Replace if column.unique => {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is ",
                verb,
                " in `",
                kind,
                "`, which erases by `replace`, and the column is unique, so every erased row \
                 would hold the one value",
            ]);
        }
        EraseFacts::Replace if !column.replacement_fits => {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is ",
                verb,
                " in `",
                kind,
                "`, which erases by `replace`, and its literal does not convert into the \
                 column's type",
            ]);
        }
        EraseFacts::Pseudonymise if !column.text => {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is ",
                verb,
                " in `",
                kind,
                "`, which erases by `pseudonymise`, and the column is not text: a pseudonym \
                 is text",
            ]);
        }
        _ => {}
    }
    if column.subject.is_some() {
        if !personal {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is a subject column, classified in `",
                kind,
                "`: a subject's identifier is personal data, so a subject column is \
                 `personal = ..` or neither",
            ]);
        }
        if matches!(
            category.erase,
            EraseFacts::Replace | EraseFacts::Pseudonymise
        ) {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is a subject column, personal in `",
                kind,
                "`, which erases by ",
                category.erase.word(),
                ": a subject column's erasure detaches its row (`null`) or deletes it \
                 (`delete_row`)",
            ]);
        }
    }
    if personal {
        let refusal = link(table, column, kind);
        if refusal.is_refused() {
            return refusal;
        }
    }
    if category.timed && !has_retain_from(table) {
        match category.from {
            None => {
                return Refusal::of(&[
                    "`",
                    model,
                    ".",
                    name,
                    "` is ",
                    verb,
                    " in `",
                    kind,
                    "`, kept for a period with no clock to count it from: `",
                    kind,
                    "` names no `from`, and `",
                    model,
                    "` has no `#[pgorm(retain_from)]` field",
                ]);
            }
            Some(from) => {
                let clock = match find(table, from) {
                    Some(found) => found.clock,
                    None => false,
                };
                if !clock {
                    return Refusal::of(&[
                        "`",
                        model,
                        ".",
                        name,
                        "` is ",
                        verb,
                        " in `",
                        kind,
                        "`, kept for a period from `",
                        from,
                        "`, which `",
                        model,
                        "` does not hold as a date or a timestamp: give `",
                        model,
                        "` a `#[pgorm(retain_from)]` field",
                    ]);
                }
            }
        }
    }
    Refusal::NONE
}

/// Refuse the link a personal column's subjects are found by.
// [spec:pgorm:def:personal.field]
const fn link<'a>(table: &TableFacts<'a>, column: &ColumnFacts<'a>, kind: &'a str) -> Refusal<'a> {
    let model = table.model;
    let name = column.name;
    if column.subject.is_some() {
        return match column.of {
            Some(_) => Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is a subject column, whose subject is its own value, and names another \
                 with `of`",
            ]),
            None => Refusal::NONE,
        };
    }
    let of = match column.of {
        Some(of) => Some(of),
        None => table.of,
    };
    match of {
        None => match subject_columns(table) {
            0 => Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is personal in `",
                kind,
                "`, and `",
                model,
                "` holds no subject column: name the subjects it relates to with `of`",
            ]),
            1 => Refusal::NONE,
            _ => Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is personal in `",
                kind,
                "`, and `",
                model,
                "` holds more than one subject column: name the one it relates to with `of`",
            ]),
        },
        Some(LinkFacts::One(item)) => link_item(table, name, &item),
        Some(LinkFacts::Any(items)) => {
            if items.len() < 2 {
                return fewer(model, name, "any");
            }
            let mut index = 0;
            while index < items.len() {
                let mut earlier = 0;
                while earlier < index {
                    if items[earlier].same(&items[index]) {
                        return twice(model, name, items[index].named());
                    }
                    earlier += 1;
                }
                index += 1;
            }
            let mut index = 0;
            while index < items.len() {
                let refusal = link_item(table, name, &items[index]);
                if refusal.is_refused() {
                    return refusal;
                }
                index += 1;
            }
            Refusal::NONE
        }
        Some(LinkFacts::All(links)) => {
            if links.len() < 2 {
                return fewer(model, name, "all");
            }
            let mut index = 0;
            while index < links.len() {
                let mut earlier = 0;
                while earlier < index {
                    if same(links[earlier], links[index]) {
                        return twice(model, name, links[index]);
                    }
                    earlier += 1;
                }
                index += 1;
            }
            let mut index = 0;
            while index < links.len() {
                let refusal = all_link(table, name, links[index]);
                if refusal.is_refused() {
                    return refusal;
                }
                index += 1;
            }
            Refusal::NONE
        }
    }
}

const fn fewer<'a>(model: &'a str, name: &'a str, form: &'a str) -> Refusal<'a> {
    Refusal::of(&[
        "`",
        model,
        ".",
        name,
        "` is linked by `",
        form,
        "(..)` of fewer than two links: one link is `of = <link>`",
    ])
}

const fn twice<'a>(model: &'a str, name: &'a str, link: &'a str) -> Refusal<'a> {
    Refusal::of(&["`", model, ".", name, "` names the link `", link, "` twice"])
}

const fn not_subject<'a>(model: &'a str, name: &'a str, link: &'a str) -> Refusal<'a> {
    Refusal::of(&[
        "`",
        model,
        ".",
        name,
        "` is linked to `",
        link,
        "`, which is not a subject column of `",
        model,
        "`",
    ])
}

const fn link_item<'a>(table: &TableFacts<'a>, name: &'a str, item: &LinkItem<'a>) -> Refusal<'a> {
    let model = table.model;
    match *item {
        LinkItem::Column(link) => match find(table, link) {
            Some(found) if found.subject.is_some() => Refusal::NONE,
            _ => not_subject(model, name, link),
        },
        LinkItem::Via { related: true, .. } => Refusal::NONE,
        LinkItem::Via { target, .. } => Refusal::of(&[
            "`",
            model,
            ".",
            name,
            "` is linked `via` `",
            target,
            "`, which `",
            model,
            "` is not `Related` to",
        ]),
    }
}

/// Refuse a link of an `all` that its own subject's erasure cannot detach to
/// `NULL`, since the last erasure finds the others gone by their `NULL`s.
const fn all_link<'a>(table: &TableFacts<'a>, name: &'a str, link: &'a str) -> Refusal<'a> {
    let model = table.model;
    let Some(found) = find(table, link) else {
        return not_subject(model, name, link);
    };
    if found.subject.is_none() {
        return not_subject(model, name, link);
    }
    if !found.nullable {
        return Refusal::of(&[
            "`",
            model,
            ".",
            name,
            "` is linked by `all(..)` to `",
            link,
            "`, which is not nullable: each link of an `all` is detached to `NULL` by its own \
             subject's erasure",
        ]);
    }
    let category = match found.data {
        DataFacts::Personal {
            category: Some(category),
            ..
        } if category.personal => category,
        _ => {
            return Refusal::of(&[
                "`",
                model,
                ".",
                name,
                "` is linked by `all(..)` to `",
                link,
                "`, which is not personal: each link of an `all` is personal in a category \
                 erasing to `NULL`",
            ]);
        }
    };
    if !matches!(category.erase, EraseFacts::Null) {
        return Refusal::of(&[
            "`",
            model,
            ".",
            name,
            "` is linked by `all(..)` to `",
            link,
            "`, personal in `",
            category.name,
            "`, which erases by ",
            category.erase.word(),
            ": each link of an `all` is personal in a category erasing to `NULL`",
        ]);
    }
    Refusal::NONE
}

/// Push `refusal`'s message onto `refusals` once: a category many columns
/// name is refused once.
pub(crate) fn note(refusals: &mut Vec<String>, refusal: Refusal<'_>) {
    if let Some(message) = refusal.message()
        && !refusals.contains(&message)
    {
        refusals.push(message);
    }
}
