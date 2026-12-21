# Personal data

Some of what a program stores is about a person: a customer's name, the
message they wrote, the invoice they were sent. Some is data an organisation
guards whoever it is about, such as the token a card is charged by. pgorm
supplies an *inventory* of that data, declared once in the program, and the
mechanics to act on it: it finds every row about one person, exports it,
erases it as each kind of data says, and compiles the same declarations into
the database, so an engineer in `psql` exporting or erasing someone calls the
functions the program calls.

What pgorm does not supply is a judgement. Whether a field is personal, whose
it is, why it is kept and for how long are the program's declarations, and
pgorm checks that they are complete and consistent, not that they are right.
Whether an application meets a law or a standard is the application's, and
nothing in this chapter makes an application compliant with one. [What stays
outside pgorm](#what-stays-outside-pgorm) lists what the inventory does not
reach.

This chapter's examples use a small domain beside the bakery: its customers,
the gifts they send each other, their invoices, the payment tokens their
cards are charged by, and the messages they send each bakery. It lives in
`pgorm_guide_support::privacy`.

## The privacy module

The declarations are types, so the compiler checks every reference to them,
and a program keeps them in one module of its own that every entity names
them from:

- A **subject** is whose data it is: a [`ValueType`](derive@crate::ValueType)
  newtype of the identifier its rows hold, deriving
  [`Subject`](derive@crate::personal::Subject). A column of that type says
  whom its row is about, wherever it stands, and nothing is written on it.
- A **recipient** is where the data goes, a processor hosting it or a party
  it is disclosed to, with the countries it holds it in
  ([`Recipient`](derive@crate::personal::Recipient)).
- An **activity** is why the data is processed: its purposes, its
  recipients, and its **gate**, whether a person's choice decides it.
  `none` processes everyone's data, `opt_out` everyone's but those who
  opted out, and `opt_in` only those who opted in
  ([`Activity`](derive@crate::personal::Activity)).
- A **hold** is a reason a field is kept past a person's erasure until its
  period ends, a bookkeeping law ([`Hold`](derive@crate::personal::Hold)).
- A **classification scheme** is the organisation's levels, lowest first
  ([`Classification`](derive@crate::personal::Classification)).
- A **category** is a kind of personal data
  ([`PersonalData`](derive@crate::personal::PersonalData)): the activity
  serving it, how long it is kept (`until_erasure`, or a period counted
  from a clock), what erasing it does (`null`, `replace(..)`,
  `pseudonymise` or `delete_row`), and optionally its hold and level. A
  category of data relating to no person is
  [`ClassifiedData`](derive@crate::personal::ClassifiedData).

Each of `activity`, `retain` and `erase`, and an activity's `gate`, is
required: each is a choice about the data, and a default would be a choice
the program did not make.

```rust
mod declared {
    use pgorm::personal::*;
    use pgorm::{Scope, ValueType};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Subject)]
    #[pgorm(subject(name = "customer", label = "Customers"))]
    pub struct CustomerId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Scope)]
    pub struct BakeryId(pub i64);

    #[derive(Recipient)]
    #[pgorm(kind = Processor, countries = ["NO"])]
    pub struct Hosting;

    #[derive(Recipient)]
    #[pgorm(label = "Newsletter service", kind = Processor, countries = ["IE"])]
    pub struct Mailer;

    #[derive(Activity)]
    #[pgorm(
        purposes = ["taking, baking and delivering orders"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    pub struct Orders;

    #[derive(Activity)]
    #[pgorm(
        purposes = ["sending the monthly newsletter"],
        recipients = (Hosting, Mailer),
        gate = opt_in,
        automated_decisions = [],
    )]
    pub struct Newsletter;

    #[derive(Hold)]
    #[pgorm(label = "Bookkeeping law")]
    pub struct Bookkeeping;

    #[derive(Hold)]
    #[pgorm(label = "Consent records")]
    pub struct ConsentRecords;

    #[derive(Clone, Copy, Debug, Classification)]
    pub enum Sensitivity {
        Internal,
        Confidential,
        Restricted,
    }

    #[derive(PersonalData)]
    #[pgorm(
        label = "Contact details",
        activity = Orders,
        retain = until_erasure,
        erase = null,
        level = Sensitivity::Confidential,
    )]
    pub struct Contact;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Email address",
        activity = (Orders, Newsletter),
        retain = until_erasure,
        erase = pseudonymise,
        level = Sensitivity::Confidential,
    )]
    pub struct Email;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Invoice",
        activity = Orders,
        retain(for = years(5), from = issued_at),
        erase = null,
        hold = Bookkeeping,
        level = Sensitivity::Confidential,
    )]
    pub struct Invoice;

    #[derive(ClassifiedData)]
    #[pgorm(
        label = "Payment token",
        retain = until_deleted,
        erase = null,
        level = Sensitivity::Restricted,
    )]
    pub struct PaymentToken;
}

# fn main() {
use pgorm::personal::{Activity, DataCategory, Erase, Gate, Subject};

assert_eq!(<declared::CustomerId as Subject>::NAME, "customer");
assert_eq!(<declared::Newsletter as Activity>::GATE, Gate::OptIn);
assert_eq!(declared::Email::def().erase(), &Erase::Pseudonymise);
assert_eq!(declared::Invoice::def().hold().map(|hold| hold.label()), Some("Bookkeeping law"));
assert!(!declared::PaymentToken::def().is_personal());
# }
```

`pseudonymise` replaces a value with `pseudonym:` and the HMAC-SHA-256 of it
under a key the program supplies at erasure, computed in the database by
pgcrypto: equal values stay equal, so a count of distinct customers survives
their erasure. Whoever holds the key can test a guessed value against a
pseudonym, so a pseudonymised field is still personal data, and pgorm
reports it as pseudonymised, never as erased.

## Fields

A field holding personal data names its category, `#[pgorm(personal =
Contact)]`, and a classified one `#[pgorm(classified = PaymentToken)]`; its
type stays as it is. A field's subject is found from its row: the row's one
subject column, a `customer_id: CustomerId`, unless the field says otherwise
with `of`:

- `of = <field>` names one of the row's subject columns;
- `of = any(a, b)` relates the field to each subject its links name, and
  erases it when any of them is erased;
- `of = all(a, b)` relates it to each, and erases it only once the last of
  them is erased, each erasure detaching its own link first.

A subject column can itself be personal, naming the category whose erasure
detaches it: a gift's giver and receiver are each a nullable link erased to
`NULL`. A category kept for a period counts it on each row from the row's
*clock*, the field the category's `from` names or one marked
`#[pgorm(retain_from)]`. A table that links a subject and holds nothing
personal beyond the link says so once, `#[pgorm(no_personal_data)]`: the one
line recording that it was reviewed.

```rust
use pgorm_guide_support::privacy::declared::{
    Contact, CustomerId, Email, Gift, Invoice, PaymentToken,
};

mod customer {
    use super::*;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "customer")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: CustomerId,
        #[pgorm(personal = Contact)]
        pub name: Option<String>,
        #[pgorm(personal = Email, column_name = "email_address")]
        pub email: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod gift {
    use super::*;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "gift")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = Contact)]
        pub giver_id: Option<CustomerId>,
        #[pgorm(personal = Contact)]
        pub receiver_id: Option<CustomerId>,
        #[pgorm(personal = Gift, of = all(giver_id, receiver_id))]
        pub card: Option<String>,
        #[pgorm(personal = Gift, of = any(giver_id, receiver_id))]
        pub delivery_note: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod invoice {
    use super::*;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "invoice")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub customer_id: CustomerId,
        #[pgorm(retain_from)]
        pub issued_at: Option<DateTimeWithTimeZone>,
        #[pgorm(personal = Invoice)]
        pub total_cents: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod payment_token {
    use super::*;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "payment_token", no_personal_data)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub customer_id: CustomerId,
        #[pgorm(classified = PaymentToken)]
        pub token: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

# fn main() {
use pgorm::Column;
use pgorm::personal::Link;

let link = gift::Column::Card.def().get_personal().map(|(_, link)| link.clone());
assert_eq!(link, Some(Link::All(vec!["giver_id".to_owned(), "receiver_id".to_owned()])));
assert_eq!(
    customer::Column::Email.def().get_personal_field(),
    Some("email"),
    "an export names the field `email` beside its column `email_address`",
);
assert!(invoice::Column::IssuedAt.def().is_retain_from());
assert_eq!(
    payment_token::Column::Token.def().get_classified().map(|c| c.name()),
    Some("payment_token"),
);
# }
```

What the declarations cannot mean does not compile, each refusal in pgorm's
words naming the model, the field and the category: a personal field on a
row of two subject columns and no `of`, an `all` whose link is not a
nullable field erased to `NULL`, a `null` category on a column that is not
nullable, a timed category with no clock, `no_personal_data` beside a
personal field, among others.

## The inventory

Rust has no list of a program's types, so a program lists its entities once,
as it lists its migrations, in an [`Inventory`](crate::personal::Inventory).
[`build`](crate::personal::InventoryBuilder::build) refuses, before anything
is generated or sent, what its layer could not be generated from or its
erasure could not run safely over, such as a foreign key into a table
erasure deletes from that would block the deletion.

Two choices have no default. [`functions`](crate::personal::InventoryBuilder::functions)
names the security the layer's functions run under:
[`Definer`](crate::personal::FunctionSecurity::Definer), so a support role
granted `EXECUTE` on a function exports and erases without privileges on the
tables, or [`Invoker`](crate::personal::FunctionSecurity::Invoker), so each
runs with its caller's privileges and row-level security. And
[`evidence`](crate::personal::InventoryBuilder::evidence) names how long the
records of people's choices and disclosures are kept, and the hold keeping
them past an erasure.

[`completeness`](crate::personal::Inventory::completeness) lists, as
[`Gap`](crate::personal::Gap)s, what the inventory holds and cannot account
for: a table linking a subject that holds neither a personal field nor
`no_personal_data`, a column referencing a subject's home table whose type
says nothing of it, a category with no level where others have one. An empty
list is what a program's test asserts:

```rust
use pgorm::personal::{FunctionSecurity, Inventory, Period, Subject};
use pgorm::pgorm_query::{ColumnType, Name, TableName};
use pgorm::{ColumnTypeExt, TableColumn, TableShape};
use pgorm_guide_support::privacy::{customer, declared, gift, invoice, payment_token};

# fn main() -> Result<(), pgorm::Error> {
let inventory: Inventory = Inventory::new()
    .entity::<customer::Entity>()
    .entity::<gift::Entity>()
    .entity::<invoice::Entity>()
    .entity::<payment_token::Entity>()
    .functions(FunctionSecurity::Definer)
    .evidence(Period::Years(3), declared::ConsentRecords)
    .build()?;
assert!(inventory.completeness().is_empty());
assert!(inventory.home_table("customer").is_some(), "the customer's table is keyed by `CustomerId`");

// A table described as data linking a customer, reviewed by nobody.
let referral = TableShape::new(
    TableName::Table(Name::runtime("referral")),
    vec![
        TableColumn::new("id", ColumnType::Integer.def()),
        TableColumn::new(
            "customer_id",
            ColumnType::BigInteger.def().subject(declared::CustomerId::def()),
        ),
        TableColumn::new("code", ColumnType::Text.def()),
    ],
)?
.with_primary_key(&["id"])?;
let unreviewed: Inventory = Inventory::new()
    .entity::<customer::Entity>()
    .shape(referral)
    .functions(FunctionSecurity::Definer)
    .evidence(Period::Years(3), declared::ConsentRecords)
    .build()?;
assert_eq!(
    unreviewed.completeness().iter().map(ToString::to_string).collect::<Vec<_>>(),
    ["`referral` links the subject `customer` and holds neither a personal field nor \
      `no_personal_data`: mark what in it is personal, or say `no_personal_data` once it is reviewed"],
);
# Ok(())
# }
```

### Its context

An inventory over scoped entities ([Scopes](crate::guide::entities#scopes))
names a context, `Inventory::<(), BakeryId>`, whose scopes its functions are
held to: each takes the scope's value, and a call reaches only the rows
holding it. A bakery's messages are held to the bakery:

```rust
use pgorm::personal::{FunctionSecurity, Inventory, Period};
use pgorm_guide_support::privacy::{customer, declared::{BakeryId, ConsentRecords}, gift, invoice, message, payment_token};

# fn main() -> Result<(), pgorm::Error> {
let inventory = Inventory::<(), BakeryId>::new()
    .entity::<customer::Entity>()
    .entity::<gift::Entity>()
    .entity::<invoice::Entity>()
    .entity::<payment_token::Entity>()
    .entity::<message::Entity>()
    .functions(FunctionSecurity::Definer)
    .evidence(Period::Years(3), ConsentRecords)
    .build()?;
assert_eq!(
    inventory.context_scopes().iter().map(|scope| scope.name()).collect::<Vec<_>>(),
    ["BakeryId"],
);
# Ok(())
# }
```

A scoped entity joins only an inventory whose context holds its scopes, so
`message::Entity` in an `Inventory` with no context does not compile.

## Freezing the layer

The code is the source of truth, and the database holds a generated copy of
it: a catalog of the declarations, the columns' comments, the records of
choices and disclosures, and each subject's `export_<subject>`,
`erase_<subject>`, `opt_out_<subject>` and `opt_in_<subject>` functions. [`migration_file`](crate::personal::Inventory::migration_file)
writes all of it as a [`MigrationFile`](crate::MigrationFile), opening with
the line `-- pgorm: personal-data <digest>`, which is frozen as any other
generated DDL is ([Migrations](crate::guide::migrations)): written once,
committed, and never rewritten.

[`check_frozen`](crate::personal::Inventory::check_frozen) is the drift test.
It reads a directory of migrations, connecting to nothing, and refuses with
[`PersonalError::Drift`](crate::personal::PersonalError::Drift) when the last
frozen layer is not the text the declarations write now, so a changed
category, a new personal field or a column added to a table that links a
customer fails the program's tests until a new file is frozen:

```rust
use pgorm::personal::{FunctionSecurity, Inventory, LayerSource, Period, PersonalError};
use pgorm_guide_support::privacy::{customer, declared, gift, inventory, invoice, payment_token};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/guide/privacy");
let inventory = inventory();
let file = inventory.migration_file("m20261221_000001_personal_data");
assert!(file.text().starts_with(&format!("-- pgorm: personal-data {}\n", inventory.digest())));
assert!(!file.freeze(dir)?, "the layer is frozen already");
inventory.check_frozen(dir)?;

// The same tables under the other function security write another layer.
let changed: Inventory = Inventory::new()
    .entity::<customer::Entity>()
    .entity::<gift::Entity>()
    .entity::<invoice::Entity>()
    .entity::<payment_token::Entity>()
    .functions(FunctionSecurity::Invoker)
    .evidence(Period::Years(3), declared::ConsentRecords)
    .build()?;
assert!(matches!(
    changed.check_frozen(dir),
    Err(PersonalError::Drift { from: LayerSource::File(Some(file)), .. })
        if file == "m20261221_000001_personal_data.sql"
));
# Ok(())
# }
```

## Verifying the database

[`verify`](crate::personal::Inventory::verify) reads the database's catalogs
and lists, as gaps, what the inventory cannot see alone: the layer missing,
or at another digest, which a deployment whose migrations are behind or
ahead of the program shows; a table the inventory lacks that references a
subject's home table; a personal or classified column the database lacks or
holds under another type; a foreign key into a table erasure deletes from
that the inventory's relations do not declare; and pgcrypto missing where
the layer pseudonymises. Beside `completeness`, an empty list is what a test
against a database migrated to its head asserts:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_verify").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm_guide_support::privacy::inventory;

let inventory = inventory();
db.batch_execute(inventory.migration_file("m1").text()).await?;
assert!(inventory.verify(&db).await?.is_empty());

db.batch_execute(
    "CREATE TABLE loyalty_card (id int PRIMARY KEY, holder bigint CONSTRAINT loyalty_holder REFERENCES customer (id))",
)
.await?;
let gaps: Vec<String> = inventory.verify(&db).await?.iter().map(ToString::to_string).collect();
assert_eq!(
    gaps,
    ["`loyalty_card` references `customer`, the subject `customer`'s home table, through \
      `loyalty_holder`, and the inventory lacks it: add it to the inventory and say what in it \
      is personal"],
);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Exporting a person's data

[`export`](crate::personal::Inventory::export) gathers everything the
inventory holds of one person into a
[`SubjectExport`](crate::personal::SubjectExport): the categories, activities,
recipients and holds their fields name, each once with every key it was
declared with; table by table each row's key and fields, each field named by
its field and its column, with its label, category and value; and their
choices and the disclosures recorded of them. It runs on any
[`Connection`](crate::Connection), one that may only read included, and is
one statement that compares the database's layer digest with the
inventory's and calls `export_<subject>` only where they agree: a database
whose layer is missing or at another digest is
[`PersonalError::Drift`](crate::personal::PersonalError::Drift), nothing
read, and there is no way past it.

The export is the person's own data, for handing to them, so serializing it
writes every value; its `Debug` masks each as `<personal>`, so a debug print
shows none:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_export").await;
# let db = scratch.pool.get().await?;
# db.batch_execute(pgorm_guide_support::privacy::inventory().migration_file("m1").text()).await?;
use pgorm::entity::prelude::*;
use pgorm_guide_support::privacy::{declared::CustomerId, inventory};

let export = inventory().export(&db.read_only(), &CustomerId(1)).await?;
let tables: Vec<(&str, Vec<&str>)> = export
    .tables
    .iter()
    .map(|table| {
        let fields = table.rows.iter().flat_map(|row| &row.fields).map(|f| f.field.as_str()).collect();
        (table.table.as_str(), fields)
    })
    .collect();
assert_eq!(
    tables,
    [
        ("customer", vec!["name", "email"]),
        ("gift", vec!["giver_id", "card", "delivery_note"]),
        ("invoice", vec!["total_cents"]),
    ],
);
let email = &export.tables[0].rows[0].fields[1];
assert_eq!((email.column.as_str(), email.label.as_str()), ("email_address", "Email address: email"));
assert_eq!(
    export.categories.iter().map(|c| c.name()).collect::<Vec<_>>(),
    ["contact", "email", "gift", "invoice"],
);

assert!(!format!("{export:?}").contains("kim@example.com"));
assert!(serde_json::to_string(&export)?.contains("kim@example.com"));
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Erasing a person

[`erase`](crate::personal::Inventory::erase) erases every personal field of
one person as its category says, table by table, each before every table it
references, and returns an [`ErasureReport`](crate::personal::ErasureReport)
of counts, names and dates, never a value: the rows deleted and updated and
each field erased; each field pseudonymised, reported as such; each field
held, with its hold and the date the last of its periods ends; each field of
an `all` another link still holds; and the recipients the person's data
reached, whom the erasure is passed on to. It runs on a connection that may
write, under the digest check the export makes, inside the transaction of
its statement, so on a transaction it commits or rolls back with the
program's own work.

A person one of whose categories pseudonymises is erased with the key, a
[`PseudonymKey`](crate::personal::PseudonymKey) of at least 32 bytes lent
through [`key`](crate::personal::Inventory::key). The key is the program's to
keep and rotate: pgorm binds it as a parameter and stores it nowhere, and its
`Debug` prints `<redacted>`. Without it the erasure is refused with
[`PersonalError::KeyRequired`](crate::personal::PersonalError::KeyRequired)
before anything is sent:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_erase").await;
# let mut db = scratch.pool.get().await?;
# db.batch_execute(pgorm_guide_support::privacy::inventory().migration_file("m1").text()).await?;
use pgorm::entity::prelude::*;
use pgorm::personal::{PersonalError, PseudonymKey};
use pgorm_guide_support::privacy::{declared::CustomerId, inventory};

let inventory = inventory();
assert!(matches!(
    inventory.erase(&db, &CustomerId(1)).await,
    Err(Error::Personal(PersonalError::KeyRequired { .. }))
));

let key = PseudonymKey::new(*b"the bakery's 32-byte secret key!")?;
let report = db
    .transaction(async |tx| inventory.key(&key).erase(&*tx, &CustomerId(1)).await)
    .await?;

let customer = &report.tables[0];
assert_eq!((customer.table.as_str(), customer.updated), ("customer", 1));
assert_eq!(customer.erased[0].field, "name");
assert_eq!(customer.pseudonymised[0].field, "email");

// Lee still holds the gift, so its card is kept, shared, until Lee is erased.
let gift = &report.tables[1];
assert_eq!(gift.erased.iter().map(|f| f.field.as_str()).collect::<Vec<_>>(), ["giver_id", "delivery_note"]);
assert_eq!(gift.shared[0].links, ["receiver_id"]);

// The invoice is kept for the bookkeeping law, five years from its issue.
let held = &report.tables[2].held[0];
assert_eq!(held.hold, "bookkeeping");
assert_eq!(held.until.map(|end| end.to_string()), Some("2031-11-02T09:30:00Z".to_owned()));

assert_eq!(
    report.recipients.declared.iter().map(|r| r.label()).collect::<Vec<_>>(),
    ["hosting", "Newsletter service"],
);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

A second erasure of the same person changes nothing and reports no row
changed. The payment token is classified, about no person, so no export or
erasure reaches it; the program deletes the row when it is done with the
card.

## Choices

A person's choice for a gated activity — consenting to the newsletter,
withdrawing consent, or opting out of an `opt_out` activity — is recorded
by [`opt_in`](crate::personal::Inventory::opt_in) and
[`opt_out`](crate::personal::Inventory::opt_out), on a connection that may
write, under the same digest check the export and erasure make. Each appends
a row to the layer's `choices_<subject>` table and never updates an earlier
one, returning a [`ChoiceReport`](crate::personal::ChoiceReport): the
recorded [`ChoiceRecord`](crate::personal::ChoiceRecord) with its sequence
number and database timestamp, and the
[`Recipients`](crate::personal::Recipients) the person's data reached under
that activity, whom a withdrawal is passed on to.

[`choice`](crate::personal::Inventory::choice) lends a
[`ChoiceView`](crate::personal::ChoiceView) that also records the notice or
statement version the choice was made under and who made it, as the program
states them; `Debug` masks who made it as `<personal>`. Calling `opt_out`
or `opt_in` for an activity whose gate is `none`, such as `Orders`, is
refused with [`PersonalError::Ungated`](crate::personal::PersonalError::Ungated)
before anything is sent.

Erasing a person never deletes their choices or disclosure records: the
erasure appends an `erased` entry, after which every gate reads them as
having made no choice, while the full history stays intact for the
evidence period named in `evidence(..)` and is reported in
[`ErasureReport::records`](crate::personal::ErasureReport::records):

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_choices").await;
# let db = scratch.pool.get().await?;
# db.batch_execute(pgorm_guide_support::privacy::inventory().migration_file("m1").text()).await?;
use pgorm::entity::prelude::*;
use pgorm::personal::{ChoiceKind, PersonalError, PseudonymKey};
use pgorm_guide_support::privacy::{
    declared::{CustomerId, Newsletter, Orders},
    inventory,
};

let inventory = inventory();
let kim = CustomerId(1);

// Orders has gate = none, so no choice is recorded for it.
assert!(matches!(
    inventory.opt_out(&db, &kim, Orders).await,
    Err(Error::Personal(PersonalError::Ungated { activity })) if activity == "orders",
));

let consented = inventory
    .choice("privacy-2026-12", "kim@example.com")
    .opt_in(&db, &kim, Newsletter)
    .await?;
assert_eq!(consented.entry.kind, ChoiceKind::OptIn);
assert_eq!(consented.entry.statement.as_deref(), Some("privacy-2026-12"));
assert!(!format!("{consented:?}").contains("kim@example.com"));

let withdrawn = inventory.opt_out(&db, &kim, Newsletter).await?;
assert_eq!(withdrawn.entry.kind, ChoiceKind::OptOut);
assert!(withdrawn.entry.seq > consented.entry.seq);
assert_eq!(
    withdrawn.recipients.declared.iter().map(|r| r.label()).collect::<Vec<_>>(),
    ["hosting", "Newsletter service"],
);

// Erasing Kim keeps the consent history and appends an `erased` entry.
let key = PseudonymKey::new([7; 32])?;
let erased = inventory.key(&key).erase(&db, &kim).await?;
assert_eq!(erased.records.hold, "consent_records");
assert_eq!(erased.records.choices, 3);

let exported = inventory.export(&db, &kim).await?;
assert_eq!(
    exported.choices.iter().map(|c| c.kind).collect::<Vec<_>>(),
    [ChoiceKind::OptIn, ChoiceKind::OptOut, ChoiceKind::Erased],
);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Gated tables and purpose limitation

A table is **gated** when any of its personal fields belongs to a category
served by an `opt_out` or `opt_in` activity (including an `opt_in` gate
carried by a `derived` category), or when its model declares
`#[pgorm(gated)]`. In the bakery domain, `customer` is gated because
`Email` is served by `Newsletter` (`gate = opt_in`).

Every statement on a gated table must name the activity it runs for —
either an activity unit struct (`&Orders`, `&Newsletter`) or a
`#[derive(ScopeContext)]` struct holding one `#[pgorm(activity)]` field
beside its scopes. Plain forms (`find`, `graph`, `Insert::one`,
`Update::one`, `Delete::many`, `Pipeline::from`) and `_for` forms under a
context holding no activity do not compile on a gated entity:

```rust,compile_fail,E0277
use pgorm::entity::prelude::*;
use pgorm_guide_support::privacy::customer;

fn ungated_read() {
    let _ = customer::Entity::find();
}
```

Reads, updates, deletes, joins into a gated table (`ON`), and pipelines
from [`Pipeline::from_for`](crate::pipeline::Pipeline::from_for) exclude
every row linked to a subject whose latest choice (after their latest
`erased` entry, under the statement's scope values) does not allow the
activity to process them. Inserts are not gated: they record data the
program received, which later reads under gated activities exclude. A gated
table read under an activity serving none of its categories is refused at
run time with [`ScopeError::Purpose`](crate::ScopeError::Purpose), and a
plain join into a gated table taking no context is refused with
[`ScopeError::NoActivity`](crate::ScopeError::NoActivity).

**Purpose limitation** rides the activity a statement names: under an
activity, a statement reads and writes only personal fields whose
categories serve that activity (classified and non-personal fields are
outside purposes, as are statements under no activity). Where the types fix
the fields — a whole `Model` read (`find_for`, `graph_for`, `paginate`,
`cursor_by`), a `PartialModel`, or `ActiveModel::insert_for` / `update_for`
— referencing a field outside the activity does not compile, naming the
field, its category and the activity:

```rust,compile_fail,E0277
use pgorm::entity::prelude::*;
use pgorm_guide_support::privacy::{customer, declared::Newsletter};

async fn read_full_customer_for_newsletter(db: &pgorm::DatabaseConnection) {
    // `customer.name` is `Contact`, which serves `Orders` alone, not `Newsletter`.
    let _ = customer::Entity::find_for(&Newsletter).all(db).await;
}
```

To read `Newsletter`'s share of `customer`, project only the fields
`Newsletter` serves through a `PartialModel` (or a dynamic projection);
dynamic column lists, filters, orderings, join conditions, and
`ActiveModel` `Set` fields that touch a disallowed personal field are
refused at run time with [`ScopeError::Purpose`](crate::ScopeError::Purpose)
before anything is sent:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_gates").await;
# let db = scratch.pool.get().await?;
# db.batch_execute(pgorm_guide_support::privacy::inventory().migration_file("m1").text()).await?;
use pgorm::entity::prelude::*;
use pgorm::ScopeError;
use pgorm_guide_support::privacy::{
    customer,
    declared::{CustomerId, Newsletter, Orders},
    inventory,
};

#[derive(Debug, PartialEq, Eq, PartialModel)]
#[pgorm(entity = customer::Entity)]
struct NewsletterRecipient {
    id: CustomerId,
    #[pgorm(from_col = customer::Column::Email)]
    email: Option<String>,
}

let inv = inventory();

// Nobody has opted into `Newsletter` yet: `find_for(&Newsletter)` returns nothing,
// while `find_for(&Orders)` (`gate = none`) reads both customers whole.
let recipients: Vec<NewsletterRecipient> = customer::Entity::find_for(&Newsletter)
    .into_partial_model()
    .all(&db)
    .await?;
assert!(recipients.is_empty());
assert_eq!(customer::Entity::find_for(&Orders).all(&db).await?.len(), 2);

// Once Kim opts in, Kim appears for `Newsletter` (only `id` and `email`).
inv.opt_in(&db, &CustomerId(1), Newsletter).await?;
let recipients: Vec<NewsletterRecipient> = customer::Entity::find_for(&Newsletter)
    .into_partial_model()
    .all(&db)
    .await?;
assert_eq!(recipients.len(), 1);
assert_eq!(recipients[0].email.as_deref(), Some("kim@example.com"));

// Filtering by `customer.name` under `Newsletter` is refused before anything is sent.
let refused = customer::Entity::find_for(&Newsletter)
    .filter(customer::Column::Name.eq("Kim"))
    .into_partial_model::<NewsletterRecipient>()
    .all(&db)
    .await;
assert!(matches!(
    refused,
    Err(Error::Scope(ScopeError::Purpose {
        table,
        field: Some(field),
        category: Some(category),
        activity,
    })) if table == "customer" && field == "name" && category == "contact" && activity == "newsletter"
));
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

A category declared `source = derived` carries every `opt_in` gate of all
of its activities into every activity serving it: under every serving
activity, even one whose own gate is `none`, rows are excluded unless the
subject's latest choice for each such `opt_in` activity is `opt_in`.

## Restriction

An inventory built with
[`restrictable()`](crate::personal::InventoryBuilder::restrictable) emits
`<layer>.restrict_<subject>` and `unrestrict_<subject>` and lets a program
record and lift a restriction on processing
([`restrict`](crate::personal::Inventory::restrict),
[`unrestrict`](crate::personal::Inventory::unrestrict), and their `_for`
and [`ChoiceView`](crate::personal::ChoiceView) forms). Because a
restriction reaches every statement through its table's gate, `build()`
refuses a restrictable inventory holding a personal field on any table that
is not gated (gate each by its activities or `#[pgorm(gated)]`). Without
`restrictable()`, `restrict` and `unrestrict` are refused with
[`PersonalError::NotRestrictable`](crate::personal::PersonalError::NotRestrictable)
before anything is sent.

While a subject's latest `restrict`/`unrestrict` entry (after their latest
`erased` entry, under the statement's scope values) is `restrict`, every
statement under an activity excludes their rows unless the activity
declares `when_restricted = continue`; storage (`Insert`), export, erasure,
choices and disclosures continue:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_restriction").await;
# let db = scratch.pool.get().await?;
use pgorm::entity::prelude::*;
use pgorm::personal::{ChoiceKind, FunctionSecurity, Inventory, Period, PersonalError};
use pgorm_guide_support::privacy::{
    customer,
    declared::{ConsentRecords, CustomerId, Orders},
    inventory,
};

let kim = CustomerId(1);

// A non-restrictable inventory refuses `restrict` before sending anything.
assert!(matches!(
    inventory().restrict(&db, &kim).await,
    Err(Error::Personal(PersonalError::NotRestrictable { call: "restrict" }))
));

// A restrictable inventory over gated tables emits `restrict_customer` and `unrestrict_customer`.
let restrictable: Inventory = Inventory::new()
    .entity::<customer::Entity>()
    .functions(FunctionSecurity::Invoker)
    .evidence(Period::Years(3), ConsentRecords)
    .restrictable()
    .build()?;
db.batch_execute(restrictable.migration_file("m1").text()).await?;

let report = restrictable
    .choice("accuracy-dispute", "kim@example.com")
    .restrict(&db, &kim)
    .await?;
assert_eq!(report.entry.kind, ChoiceKind::Restrict);
assert_eq!(
    report.recipients.declared.iter().map(|r| r.label()).collect::<Vec<_>>(),
    ["hosting", "Newsletter service"],
);

// While Kim is restricted, `Orders` (default `when_restricted = stop`) excludes Kim's row.
let visible = customer::Entity::find_for(&Orders).all(&db).await?;
assert_eq!(visible.iter().map(|c| c.id).collect::<Vec<_>>(), [CustomerId(2)]);

// Lifting the restriction restores Kim's row.
let lifted = restrictable.unrestrict(&db, &kim).await?;
assert_eq!(lifted.entry.kind, ChoiceKind::Unrestrict);
assert_eq!(customer::Entity::find_for(&Orders).all(&db).await?.len(), 2);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## Under a context

Each call has a form taking a context first,
[`export_for`](crate::personal::Inventory::export_for),
[`erase_for`](crate::personal::Inventory::erase_for),
[`opt_in_for`](crate::personal::Inventory::opt_in_for) and
[`opt_out_for`](crate::personal::Inventory::opt_out_for), which passes the
context's scope values to the layer: a call under one bakery reaches that
bakery's messages and no other's, and a table its scope does not hold, an
unscoped one among them, is outside the call's reach, reported as kept
outside it. A context holding [`Every`](crate::Every) of a scope reaches
every value of it, which is how the platform erases a customer as the
controller of its own processing:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_for").await;
# let db = scratch.pool.get().await?;
# db.batch_execute(pgorm_guide_support::privacy::bakery_inventory().migration_file("m1").text()).await?;
use pgorm::entity::prelude::*;
use pgorm::personal::PseudonymKey;
use pgorm_guide_support::privacy::{
    bakery_inventory,
    declared::{BakeryId, CustomerId, Newsletter},
};

let inventory = bakery_inventory();
let kim = CustomerId(1);

let choice = inventory.opt_in_for(&db, &BakeryId(1), &kim, Newsletter).await?;
assert_eq!(choice.entry.scopes.get("bakery_id").and_then(|v| v.as_i64()), Some(1));

let sunrise = inventory.export_for(&db, &BakeryId(1), &kim).await?;
assert_eq!(sunrise.tables.iter().map(|t| t.table.as_str()).collect::<Vec<_>>(), ["message"]);
assert_eq!(sunrise.tables[0].rows.len(), 1, "Kim's message to Sunrise, not to Moonlight");
assert_eq!(sunrise.choices.len(), 1);

let everywhere = inventory.export_for(&db, &Every::<BakeryId>::new(), &kim).await?;
assert_eq!(
    everywhere.tables.iter().map(|t| t.table.as_str()).collect::<Vec<_>>(),
    ["customer", "gift", "invoice", "message"],
);

let key = PseudonymKey::new([7; 32])?;
let report = inventory.key(&key).erase_for(&db, &BakeryId(1), &kim).await?;
assert_eq!(report.tables.iter().map(|t| t.table.as_str()).collect::<Vec<_>>(), ["message"]);
assert_eq!(
    report.outside.iter().map(|t| t.table.as_str()).collect::<Vec<_>>(),
    ["customer", "gift", "invoice"],
);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

The `_for` forms are bounded by the call's context holding each scope of the
inventory's, and the forms taking none exist only on an inventory with no
context, so on this one a call taking no context does not compile. The error
is pgorm's: "the inventory's context `BakeryId` holds a scope, so each of
its calls is given a context holding it", pointing to the `_for` forms:

```rust,compile_fail,E0277
use pgorm_guide_support::privacy::{bakery_inventory, declared::CustomerId};

async fn everywhere(db: &pgorm::DatabaseConnection) {
    let _ = bakery_inventory().export(db, &CustomerId(1)).await;
}
```

## Customers

A program serving several customers from one database, each customer a
scope's value, is often the processor of its customers' data.
[`processor_report`](crate::personal::Inventory::processor_report) writes
the declarations' share of the record a processor keeps per customer
([`Customer`](crate::personal::Customer)): one section per customer the
program names, with its name, contact details and context, listing each
activity marked `processor` alongside its purposes, categories and
retention, recipients with their kinds and countries, and automated
decisions. The report implements `Serialize` and `Display`, the latter
Markdown:

```rust
use pgorm::personal::Customer;
use pgorm_guide_support::privacy::bakery_inventory;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let customers = [
    Customer::new("Sunrise Bakery", "privacy@sunrise.example", "bakery_id = 1"),
    Customer::new("Moonlight Bakery", "privacy@moonlight.example", "bakery_id = 2"),
];
let report = bakery_inventory().processor_report(&customers);
assert_eq!(report.sections.len(), 2);
assert_eq!(report.sections[0].activities.len(), 1);
assert_eq!(report.sections[0].activities[0].name, "messaging");

let markdown = report.to_string();
assert!(markdown.contains("## Sunrise Bakery"));
assert!(markdown.contains("### Bakery messaging (`messaging`)"));
assert!(serde_json::to_string(&report)?.contains("privacy@moonlight.example"));
# Ok(())
# }
```

When a customer's contract ends,
[`export_scope`](crate::personal::Inventory::export_scope) returns a
[`ScopeExport`](crate::personal::ScopeExport) of every row (all columns as
JSON) of every scoped table within the context's reach, in erasure order,
together with the choices and disclosure records recorded under those scope
values. [`dispose_scope`](crate::personal::Inventory::dispose_scope), on a
writable connection, deletes every such row and record, keeping only rows
holding a held field whose period is still running (with their other
personal and classified fields erased by their categories), and returns a
[`DisposalReport`](crate::personal::DisposalReport). Both run under the
digest check, and both refuse an unscoped inventory or a context holding
[`Every`](crate::Every) before anything is sent:

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let scratch = pgorm_guide_support::Scratch::privacy("personal_data_customers").await;
# let db = scratch.pool.get().await?;
# db.batch_execute(pgorm_guide_support::privacy::bakery_inventory().migration_file("m1").text()).await?;
use pgorm::entity::prelude::*;
use pgorm::personal::PersonalError;
use pgorm_guide_support::privacy::{bakery_inventory, declared::BakeryId};

let inventory = bakery_inventory();

// Both refuse `Every` before sending anything.
assert!(matches!(
    inventory.export_scope(&db, &Every::<BakeryId>::new()).await,
    Err(Error::Personal(PersonalError::EveryScope { call: "export_scope", .. }))
));

let exported = inventory.export_scope(&db.read_only(), &BakeryId(1)).await?;
assert_eq!(exported.tables.len(), 1);
assert_eq!(exported.tables[0].table, "message");
assert_eq!(exported.tables[0].rows.len(), 2, "Sunrise's two messages, all columns");
assert!(!format!("{exported:?}").contains("gluten free"));

let disposed = inventory.dispose_scope(&db, &BakeryId(1)).await?;
assert_eq!(disposed.tables[0].table, "message");
assert_eq!(disposed.tables[0].deleted, 2);
assert!(inventory.export_scope(&db, &BakeryId(1)).await?.tables.is_empty());
assert_eq!(inventory.export_scope(&db, &BakeryId(2)).await?.tables[0].rows.len(), 1);
# drop(db);
# scratch.finish().await;
# Ok(())
# }
```

## What stays outside pgorm

pgorm supplies an inventory of the personal and classified data its entities
and models hold, and the mechanics to act on it. It does not make an
application compliant with a law, a regulation, a standard or a
certification: not the GDPR, the UK GDPR, the CCPA, the Australian Privacy
Principles, the Cyber Resilience Act or the NIS2 Directive, and not SOC 2,
ISO/IEC 27001 or ISO/IEC 27701. Which data is personal and whose, which an
organisation classifies and at what level, why each is kept, and whether a
law applies at all are the program's own judgement; pgorm checks that its
declarations are complete and consistent, not that they are right.

These are outside pgorm, and the program's to answer for:

- backups and replicas, and how long they keep what an erasure removed;
- the server's own logs, `log_statement`'s among them, and the bound
  parameters they print, which `log_parameter_max_length` and
  `log_parameter_max_length_on_error` set to `0` keep out, and who may read
  the logs;
- caches, search indexes, analytics and warehouse copies of the rows;
- files and objects the rows point to;
- telling the recipients of an erasure, a correction, a restriction or a
  withdrawal, whom pgorm names in its reports;
- raw SQL and pgorm-query used directly, which no declaration reaches;
- who may read a column, which is the database's roles, column privileges
  and row-level security;
- how a person makes a choice, and who is entitled to make it, a guardian
  for a child among them;
- a request's identity checks and deadlines;
- and the parts of a record of processing, a notice or a policy that only
  the organisation knows.
