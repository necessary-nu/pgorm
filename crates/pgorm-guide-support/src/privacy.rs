//! The personal-data chapter's domain beside the bakery: the bakery's
//! customers, the gifts they send each other, their invoices, the payment
//! tokens their cards are charged by, and the messages they send each
//! bakery; the privacy module declaring whose data each is and why it is
//! kept; and the two inventories the chapter lists them in.
//!
//! | table | rows |
//! | --- | --- |
//! | `customer` | 1 Kim (`kim@example.com`), 2 Lee (`lee@example.com`) |
//! | `gift` | 1 from Kim to Lee, a card and a delivery note |
//! | `invoice` | 1 Kim's, issued 2026-11-02; 2 Lee's, not issued yet |
//! | `payment_token` | 1 Kim's card |
//! | `message` | 1 Kim to Sunrise (bakery 1), 2 Kim to Moonlight (bakery 2), 3 Lee to Sunrise |

use pgorm::entity::prelude::*;
use pgorm::personal::{FunctionSecurity, Inventory, Period};
use pgorm::{ConnectionMut, Schema};

/// The declarations, in one module every entity names them from.
pub mod declared {
    use pgorm::personal::*;
    use pgorm::{Scope, ValueType};

    /// A customer, by the identifier their rows hold.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Subject)]
    #[pgorm(subject(name = "customer", label = "Customers"))]
    pub struct CustomerId(pub i64);

    /// A bakery, the scope its messages are held to.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Scope)]
    pub struct BakeryId(pub i64);

    /// The bakery's own hosting.
    #[derive(Recipient)]
    #[pgorm(kind = Processor, countries = ["NO"])]
    pub struct Hosting;

    /// The service sending the newsletter.
    #[derive(Recipient)]
    #[pgorm(label = "Newsletter service", kind = Processor, countries = ["IE"])]
    pub struct Mailer;

    /// Taking, baking and delivering orders.
    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["taking, baking and delivering orders"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    pub struct Orders;

    /// The monthly newsletter, sent only to those who asked for it.
    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["sending the monthly newsletter"],
        recipients = (Hosting, Mailer),
        gate = opt_in,
        automated_decisions = [],
    )]
    pub struct Newsletter;

    /// Answering messages customers send to a bakery, performed as a
    /// processor on each bakery's behalf.
    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        label = "Bakery messaging",
        purposes = ["answering messages customers send to a bakery"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
        processor,
    )]
    pub struct Messaging;

    /// The bookkeeping law an invoice is kept for.
    #[derive(Hold)]
    #[pgorm(label = "Bookkeeping law")]
    pub struct Bookkeeping;

    /// The records of what customers chose and what was disclosed.
    #[derive(Hold)]
    #[pgorm(label = "Consent records")]
    pub struct ConsentRecords;

    /// The bakery's classification scheme, lowest level first.
    #[derive(Clone, Copy, Debug, Classification)]
    pub enum Sensitivity {
        Internal,
        Confidential,
        Restricted,
    }

    /// A customer's name and a gift's sender and receiver.
    #[derive(PersonalData)]
    #[pgorm(
        label = "Contact details",
        activity = Orders,
        retain = until_erasure,
        erase = null,
        level = Sensitivity::Confidential,
    )]
    pub struct Contact;

    /// A customer's email address, which stays equal to itself for a count
    /// of distinct customers once they are erased.
    #[derive(PersonalData)]
    #[pgorm(
        label = "Email address",
        activity = (Orders, Newsletter),
        retain = until_erasure,
        erase = pseudonymise,
        level = Sensitivity::Confidential,
    )]
    pub struct Email;

    /// What a gift's card says and how it is delivered.
    #[derive(PersonalData)]
    #[pgorm(
        label = "Gift",
        activity = Orders,
        retain = until_erasure,
        erase = null,
        level = Sensitivity::Confidential,
    )]
    pub struct Gift;

    /// What a customer wrote to a bakery.
    #[derive(PersonalData)]
    #[pgorm(
        label = "Message",
        activity = Messaging,
        retain = until_erasure,
        erase = null,
        level = Sensitivity::Internal,
    )]
    pub struct Message;

    /// An invoice's total, kept five years from its issue for bookkeeping.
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

    /// The token a payment provider charges a card by: no customer's data
    /// under the law, and the bakery's most guarded value.
    #[derive(ClassifiedData)]
    #[pgorm(
        label = "Payment token",
        retain = until_deleted,
        erase = null,
        level = Sensitivity::Restricted,
    )]
    pub struct PaymentToken;
}

pub mod customer {
    use super::declared::{Contact, CustomerId, Email};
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

pub mod gift {
    use super::declared::{Contact, CustomerId, Gift};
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

pub mod invoice {
    use super::declared::{CustomerId, Invoice};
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

pub mod payment_token {
    use super::declared::{CustomerId, PaymentToken};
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

pub mod message {
    use super::declared::{BakeryId, CustomerId, Message};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "message")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(scope)]
        pub bakery_id: BakeryId,
        pub customer_id: CustomerId,
        #[pgorm(personal = Message)]
        pub body: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

/// The bakery's inventory of its customers' data: every table but the
/// messages, which each bakery holds its own of. The chapter freezes its
/// layer in `docs/guide/privacy/`.
///
/// # Panics
///
/// When the declarations are refused, which the chapter's examples hold
/// they are not.
// [spec:pgorm:req:personal.guide]
pub fn inventory() -> Inventory {
    Inventory::new()
        .entity::<customer::Entity>()
        .entity::<gift::Entity>()
        .entity::<invoice::Entity>()
        .entity::<payment_token::Entity>()
        .functions(FunctionSecurity::Definer)
        .evidence(Period::Years(3), declared::ConsentRecords)
        .build()
        .expect("the bakery's inventory builds")
}

/// The inventory under the bakeries' context, the messages among its
/// tables.
///
/// # Panics
///
/// When the declarations are refused, which the chapter's examples hold
/// they are not.
pub fn bakery_inventory() -> Inventory<(), declared::BakeryId> {
    Inventory::<(), declared::BakeryId>::new()
        .entity::<customer::Entity>()
        .entity::<gift::Entity>()
        .entity::<invoice::Entity>()
        .entity::<payment_token::Entity>()
        .entity::<message::Entity>()
        .functions(FunctionSecurity::Definer)
        .evidence(Period::Years(3), declared::ConsentRecords)
        .build()
        .expect("the bakeries' inventory builds")
}

/// Create the chapter's tables, each from its entity.
pub async fn create_schema<C: ConnectionMut>(db: &C) -> Result<(), Error> {
    let schema = Schema::new();
    let tables = [
        schema.create_table_from_entity(customer::Entity)?,
        schema.create_table_from_entity(gift::Entity)?,
        schema.create_table_from_entity(invoice::Entity)?,
        schema.create_table_from_entity(payment_token::Entity)?,
        schema.create_table_from_entity(message::Entity)?,
    ];
    for create in tables {
        db.batch_execute(&create.to_string()).await?;
    }
    Ok(())
}

/// Insert the chapter's rows, each bakery's messages under the context
/// holding every bakery, which takes each row's bakery from the row.
pub async fn seed<C: ConnectionMut>(db: &C) -> Result<(), Error> {
    use declared::{BakeryId, CustomerId};

    let customer = |id: i64, name: &str, email: &str| customer::ActiveModel {
        id: set(CustomerId(id)),
        name: set(Some(name.to_owned())),
        email: set(Some(email.to_owned())),
    };
    Insert::many_for(
        &declared::Orders,
        [
            customer(1, "Kim", "kim@example.com"),
            customer(2, "Lee", "lee@example.com"),
        ],
    )
    .exec(db)
    .await?;
    Insert::one(gift::ActiveModel {
        giver_id: set(Some(CustomerId(1))),
        receiver_id: set(Some(CustomerId(2))),
        card: set(Some("Happy birthday, Lee!".to_owned())),
        delivery_note: set(Some("Leave it with the neighbour".to_owned())),
        ..Default::default()
    })
    .exec(db)
    .await?;
    let issued: DateTimeWithTimeZone = "2026-11-02T09:30:00Z"
        .parse()
        .map_err(|err| Error::Custom(format!("the invoice's issue is no timestamp: {err}")))?;
    let invoice =
        |customer: i64, issued_at: Option<DateTimeWithTimeZone>, cents: i64| invoice::ActiveModel {
            customer_id: set(CustomerId(customer)),
            issued_at: set(issued_at),
            total_cents: set(Some(cents)),
            ..Default::default()
        };
    Insert::many([invoice(1, Some(issued), 1220), invoice(2, None, 380)])
        .exec(db)
        .await?;
    Insert::one(payment_token::ActiveModel {
        customer_id: set(CustomerId(1)),
        token: set(Some("tok_kim_visa".to_owned())),
        ..Default::default()
    })
    .exec(db)
    .await?;
    let message = |bakery: i64, customer: i64, body: &str| message::ActiveModel {
        bakery_id: set(BakeryId(bakery)),
        customer_id: set(CustomerId(customer)),
        body: set(Some(body.to_owned())),
        ..Default::default()
    };
    Insert::many_for(
        &Every::<BakeryId>::new(),
        [
            message(1, 1, "Is the fudge gluten free?"),
            message(2, 1, "Do you deliver to Bergen?"),
            message(1, 2, "Can I order a cake for Friday?"),
        ],
    )
    .exec(db)
    .await?;
    Ok(())
}
