#![cfg(feature = "with-json")]
//! Live PostgreSQL 19 integration tests for gated tables, activity contexts,
//! purpose limitation, derived consent, and restriction of processing.

use std::num::NonZeroU64;

use futures::TryStreamExt;
use pgorm::entity::prelude::*;
use pgorm::personal::{
    ChoiceKind, ChoiceReport, FunctionSecurity, Inventory, Period, PersonalError, SubjectExport,
};
use pgorm::pgorm_query::OnConflict;
use pgorm::pipeline::{JoinSide, Pipeline, PipelineError, alias};
use pgorm::{Connection, DatabaseConnection, Error, Every, JoinType, Paginate, ScopeError};

use crate::common::TestContext;
use crate::personal_declare_tests::same;

mod domain {
    use pgorm::entity::prelude::*;
    use pgorm::personal::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Scope)]
    pub struct TenantId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Subject)]
    #[pgorm(subject(name = "person", label = "People"))]
    pub struct PersonId(pub i64);

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ValueType, Subject)]
    #[pgorm(subject(name = "guest", label = "Guests"))]
    pub struct GuestId(pub i64);

    #[derive(Recipient)]
    #[pgorm(kind = Processor, countries = ["NO"])]
    pub struct Hosting;

    #[derive(Recipient)]
    #[pgorm(label = "Mail Service", kind = ThirdParty, countries = ["IE"])]
    pub struct Mailer;

    #[derive(Recipient)]
    #[pgorm(label = "Analytics Vendor", kind = ThirdParty, countries = ["US"])]
    pub struct AnalyticsVendor;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["core operations"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    pub struct CoreOps;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["legal audit"],
        recipients = (Hosting,),
        gate = none,
        when_restricted = continue,
        automated_decisions = [],
    )]
    pub struct LegalAudit;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["marketing campaigns"],
        recipients = (Hosting, Mailer),
        gate = opt_in,
        automated_decisions = [],
    )]
    pub struct Marketing;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["product analytics"],
        recipients = (Hosting, AnalyticsVendor),
        gate = opt_out,
        automated_decisions = [],
    )]
    pub struct Analytics;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["behavioural profiling"],
        recipients = (Hosting,),
        gate = opt_in,
        automated_decisions = ["scoring"],
    )]
    pub struct Profiling;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["ad targeting"],
        recipients = (Hosting, AnalyticsVendor),
        gate = opt_in,
        automated_decisions = [],
    )]
    pub struct AdTargeting;

    #[derive(Clone, Copy, Debug, Activity)]
    #[pgorm(
        purposes = ["unrelated processing"],
        recipients = (Hosting,),
        gate = none,
        automated_decisions = [],
    )]
    pub struct Unrelated;

    #[derive(Hold)]
    #[pgorm(label = "Consent records")]
    pub struct ConsentRecords;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Full name",
        activity = (CoreOps, LegalAudit),
        retain = until_erasure,
        erase = null,
    )]
    pub struct FullName;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Email address",
        activity = (CoreOps, LegalAudit, Marketing),
        retain = until_erasure,
        erase = null,
    )]
    pub struct Email;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Event payload",
        activity = (CoreOps, Analytics),
        retain = until_erasure,
        erase = null,
    )]
    pub struct EventLog;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Shared note",
        activity = (CoreOps, Marketing),
        retain = until_erasure,
        erase = null,
    )]
    pub struct SharedNote;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Ops note",
        activity = (CoreOps, LegalAudit),
        retain = until_erasure,
        erase = null,
    )]
    pub struct OpsOnly;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Derived single score",
        source = derived,
        activity = (CoreOps, Profiling),
        retain = until_erasure,
        erase = null,
    )]
    pub struct DerivedSingle;

    #[derive(PersonalData)]
    #[pgorm(
        label = "Derived double score",
        source = derived,
        activity = (CoreOps, Profiling, AdTargeting),
        retain = until_erasure,
        erase = null,
    )]
    pub struct DerivedDouble;

    #[derive(ClassifiedData)]
    #[pgorm(
        label = "Secret token",
        retain = until_deleted,
        erase = null,
    )]
    pub struct SecretToken;

    #[derive(Clone, Copy, Debug, ScopeContext)]
    pub struct TenantMarketing {
        pub tenant: TenantId,
        #[pgorm(activity)]
        pub activity: Marketing,
    }

    #[derive(Clone, Copy, Debug, ScopeContext)]
    pub struct TenantCoreOps {
        pub tenant: TenantId,
        #[pgorm(activity)]
        pub activity: CoreOps,
    }

    #[derive(Clone, Copy, Debug, ScopeContext)]
    pub struct TenantLegalAudit {
        pub tenant: TenantId,
        #[pgorm(activity)]
        pub activity: LegalAudit,
    }

    #[derive(Clone, Copy, Debug, ScopeContext)]
    pub struct EveryTenantMarketing {
        pub tenant: Every<TenantId>,
        #[pgorm(activity)]
        pub activity: Marketing,
    }

    #[derive(Clone, Copy, Debug, ScopeContext)]
    pub struct EveryTenantCoreOps {
        pub tenant: Every<TenantId>,
        #[pgorm(activity)]
        pub activity: CoreOps,
    }

    pub mod person {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "person")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: PersonId,
            pub tag: String,
            #[pgorm(personal = FullName)]
            pub name: Option<String>,
            #[pgorm(personal = Email)]
            pub email: Option<String>,
            #[pgorm(classified = SecretToken)]
            pub secret: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(has_many = super::order_head::Entity)]
            Orders,
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, PartialModel)]
    #[pgorm(entity = person::Entity)]
    pub struct MarketingRecipient {
        pub id: PersonId,
        pub tag: String,
        pub email: Option<String>,
        pub secret: Option<String>,
    }

    pub mod analytics_event {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "analytics_event")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub person_id: Option<PersonId>,
            #[pgorm(personal = EventLog)]
            pub payload: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod order_head {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "order_head", no_personal_data)]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub person_id: PersonId,
            pub code: String,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = super::person::Entity,
                from = Column::PersonId,
                to = super::person::Column::Id,
                on_delete = pgorm::pgorm_query::ForeignKeyAction::Cascade,
            )]
            Person,
        }
    }

    pub mod order_item {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "order_item")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub order_id: i32,
            #[pgorm(personal = Email, of = via(order_head::Entity))]
            pub note: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = super::order_head::Entity,
                from = Column::OrderId,
                to = super::order_head::Column::Id,
                on_delete = pgorm::pgorm_query::ForeignKeyAction::Cascade,
            )]
            OrderHead,
        }
    }

    pub mod joint_card {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "joint_card")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            #[pgorm(personal = Email)]
            pub giver_id: Option<PersonId>,
            #[pgorm(personal = Email)]
            pub receiver_id: Option<PersonId>,
            pub guest_id: Option<GuestId>,
            #[pgorm(personal = SharedNote, of = any(giver_id, guest_id))]
            pub any_note: Option<String>,
            #[pgorm(personal = SharedNote, of = all(giver_id, receiver_id))]
            pub all_card: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod explicit_log {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "explicit_log", gated)]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub person_id: PersonId,
            #[pgorm(personal = OpsOnly)]
            pub entry: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod ungated_memo {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "ungated_memo")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub person_id: PersonId,
            #[pgorm(personal = OpsOnly)]
            pub memo: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod derived_single {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "derived_single")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub person_id: PersonId,
            #[pgorm(personal = DerivedSingle)]
            pub score: Option<i32>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod derived_double {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "derived_double")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            pub person_id: PersonId,
            #[pgorm(personal = DerivedDouble)]
            pub score: Option<i32>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod scoped_parent {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "scoped_parent", no_personal_data)]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            #[pgorm(scope)]
            pub tenant_id: TenantId,
            pub person_id: PersonId,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    pub mod scoped_msg {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "scoped_msg")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            #[pgorm(scope)]
            pub tenant_id: TenantId,
            pub parent_id: i32,
            #[pgorm(personal = Email, of = via(scoped_parent::Entity))]
            pub body: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {
            #[pgorm(
                belongs_to = super::scoped_parent::Entity,
                from = Column::ParentId,
                to = super::scoped_parent::Column::Id,
                on_delete = pgorm::pgorm_query::ForeignKeyAction::Cascade,
            )]
            Parent,
        }
    }

    pub mod scoped_customer {
        use super::*;

        #[derive(Clone, Debug, PartialEq, Eq, Entity)]
        #[pgorm(table_name = "scoped_customer")]
        pub struct Model {
            #[pgorm(primary_key, auto_increment = false)]
            pub id: i32,
            #[pgorm(scope)]
            pub tenant_id: TenantId,
            pub person_id: PersonId,
            #[pgorm(personal = FullName)]
            pub name: Option<String>,
            #[pgorm(personal = Email)]
            pub email: Option<String>,
        }

        #[derive(Copy, Clone, Debug, Relation)]
        pub enum Relation {}
    }

    #[derive(Clone, Debug, PartialEq, Eq, PartialModel)]
    #[pgorm(entity = scoped_customer::Entity)]
    pub struct ScopedEmail {
        pub id: i32,
        pub email: Option<String>,
    }

    pub fn restrictable_inventory() -> Inventory {
        Inventory::new()
            .entity::<person::Entity>()
            .entity::<analytics_event::Entity>()
            .entity::<order_head::Entity>()
            .entity::<order_item::Entity>()
            .entity::<joint_card::Entity>()
            .entity::<explicit_log::Entity>()
            .entity::<derived_single::Entity>()
            .entity::<derived_double::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), ConsentRecords)
            .restrictable()
            .build()
            .expect("restrictable inventory builds")
    }

    pub fn non_restrictable_inventory() -> Inventory {
        Inventory::new()
            .entity::<person::Entity>()
            .entity::<ungated_memo::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), ConsentRecords)
            .build()
            .expect("non-restrictable inventory builds")
    }

    pub fn scoped_restrictable_inventory() -> Inventory<(), TenantId> {
        Inventory::<(), TenantId>::new()
            .entity::<scoped_parent::Entity>()
            .entity::<scoped_msg::Entity>()
            .entity::<scoped_customer::Entity>()
            .functions(FunctionSecurity::Invoker)
            .evidence(Period::Years(3), ConsentRecords)
            .restrictable()
            .build()
            .expect("scoped restrictable inventory builds")
    }

    pub async fn create_unscoped_schema(db: &DatabaseConnection) -> Result<(), Error> {
        let schema = pgorm::Schema::new();
        for stmt in [
            schema.create_table_from_entity(person::Entity)?,
            schema.create_table_from_entity(analytics_event::Entity)?,
            schema.create_table_from_entity(order_head::Entity)?,
            schema.create_table_from_entity(order_item::Entity)?,
            schema.create_table_from_entity(joint_card::Entity)?,
            schema.create_table_from_entity(explicit_log::Entity)?,
            schema.create_table_from_entity(ungated_memo::Entity)?,
            schema.create_table_from_entity(derived_single::Entity)?,
            schema.create_table_from_entity(derived_double::Entity)?,
        ] {
            db.batch_execute(&stmt.to_string()).await?;
        }
        Ok(())
    }

    pub async fn create_scoped_schema(db: &DatabaseConnection) -> Result<(), Error> {
        let schema = pgorm::Schema::new();
        for stmt in [
            schema.create_table_from_entity(scoped_parent::Entity)?,
            schema.create_table_from_entity(scoped_msg::Entity)?,
            schema.create_table_from_entity(scoped_customer::Entity)?,
        ] {
            db.batch_execute(&stmt.to_string()).await?;
        }
        Ok(())
    }
}

use domain::*;

async fn seed_people(db: &DatabaseConnection) -> Result<(), Error> {
    Insert::many_for(
        &CoreOps,
        [
            person::ActiveModel {
                id: set(PersonId(1)),
                tag: set("alpha"),
                name: set(Some("Ada".to_owned())),
                email: set(Some("ada@example.com".to_owned())),
                secret: set(Some("sec-1".to_owned())),
            },
            person::ActiveModel {
                id: set(PersonId(2)),
                tag: set("beta"),
                name: set(Some("Bob".to_owned())),
                email: set(Some("bob@example.com".to_owned())),
                secret: set(Some("sec-2".to_owned())),
            },
            person::ActiveModel {
                id: set(PersonId(3)),
                tag: set("gamma"),
                name: set(Some("Cam".to_owned())),
                email: set(Some("cam@example.com".to_owned())),
                secret: set(Some("sec-3".to_owned())),
            },
        ],
    )
    .exec(db)
    .await?;
    Ok(())
}

// [spec:pgorm:req:personal.gated/test]    opt_in and opt_out gates exclude rows by latest choice after latest `erased`, inserts are NOT gated, `#[pgorm(gated)]` requires an activity and lets serving activities through, unserving activities fail with `ScopeError::Purpose`, and plain joins into gated tables fail with `ScopeError::NoActivity`
#[pgorm_macros::test]
async fn gates_enforce_choices_erasure_and_refusals() -> Result<(), String> {
    struct Observed {
        before_opt_in_marketing: Vec<PersonId>,
        all_ops_count: usize,
        after_opt_in_ids: Vec<PersonId>,
        streamed_len: usize,
        paged_len: usize,
        cursor_len: usize,
        updated_count: u64,
        tags_after_update: Vec<(PersonId, String)>,
        after_erase_len: usize,
        analytics_initial: Vec<i32>,
        analytics_after_opt_out: Vec<i32>,
        del_opted_out: u64,
        analytics_after_reopt_in: Vec<i32>,
        explicit_ops_len: usize,
        unserving: Result<Vec<(i32,)>, Error>,
        plain_join: Result<Vec<order_head::Model>, Error>,
        exported: SubjectExport,
    }
    async fn run(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let db = ctx.db.get().await?;
            let inv = restrictable_inventory();
            create_unscoped_schema(&db).await?;
            db.batch_execute(inv.migration_file("m1").text()).await?;
            seed_people(&db).await?;

            // Inserts are NOT gated: inserting under Marketing (`opt_in`) succeeds even
            // for PersonId(4) who has made no choice, as long as only Marketing-served
            // (and non-personal) columns are written.
            Insert::one_for(
                &Marketing,
                person::ActiveModel {
                    id: set(PersonId(4)),
                    tag: set("delta"),
                    email: set(Some("dan@example.com".to_owned())),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;

            let before_opt_in_marketing: Vec<PersonId> = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Id)
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await?
                .into_iter()
                .map(|r| r.id)
                .collect();

            let all_ops_count = person::Entity::find_for(&CoreOps)
                .order_by_asc(person::Column::Id)
                .all(&db)
                .await?
                .len();

            inv.opt_in(&db, &PersonId(1), Marketing).await?;
            inv.opt_in(&db, &PersonId(2), Marketing).await?;
            inv.opt_out(&db, &PersonId(2), Marketing).await?;

            let after_opt_in_ids: Vec<PersonId> = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Id)
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await?
                .into_iter()
                .map(|r| r.id)
                .collect();

            let streamed_len = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Id)
                .stream_partial_model::<_, MarketingRecipient>(&db)
                .await?
                .try_collect::<Vec<_>>()
                .await?
                .len();

            let paged_len = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Id)
                .into_partial_model::<MarketingRecipient>()
                .paginate(&db, NonZeroU64::MIN)
                .fetch_page(0)
                .await?
                .len();

            let mut cursor = person::Entity::find_for(&Marketing)
                .select((
                    person::Column::Id,
                    person::Column::Tag,
                    person::Column::Email,
                    person::Column::Secret,
                ))
                .cursor_by(person::Column::Id)
                .into_partial_model::<MarketingRecipient>();
            let cursor_len = cursor.all(&db).await?.len();

            let updated_count = Update::many_for(&Marketing, person::Entity)
                .col_expr(person::Column::Tag, Expr::val("mailed").into())
                .exec(&db)
                .await?;
            let tags_after_update: Vec<(PersonId, String)> = person::Entity::find_for(&CoreOps)
                .select((person::Column::Id, person::Column::Tag))
                .order_by_asc(person::Column::Id)
                .into_tuple()
                .all(&db)
                .await?;

            inv.erase(&db, &PersonId(1)).await?;
            let after_erase_len = person::Entity::find_for(&Marketing)
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await?
                .len();

            Insert::many_for(
                &Analytics,
                [
                    analytics_event::ActiveModel {
                        id: set(1),
                        person_id: set(Some(PersonId(2))),
                        payload: set(Some("click".to_owned())),
                    },
                    analytics_event::ActiveModel {
                        id: set(2),
                        person_id: set(Some(PersonId(3))),
                        payload: set(Some("view".to_owned())),
                    },
                    analytics_event::ActiveModel {
                        id: set(3),
                        person_id: set(None),
                        payload: set(Some("anon".to_owned())),
                    },
                ],
            )
            .exec(&db)
            .await?;

            let analytics_initial: Vec<i32> = analytics_event::Entity::find_for(&Analytics)
                .order_by_asc(analytics_event::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|e| e.id)
                .collect();

            inv.opt_out(&db, &PersonId(2), Analytics).await?;
            let analytics_after_opt_out: Vec<i32> = analytics_event::Entity::find_for(&Analytics)
                .order_by_asc(analytics_event::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|e| e.id)
                .collect();

            let del_opted_out = Delete::one_for(
                &Analytics,
                analytics_event::ActiveModel {
                    id: set(1),
                    ..Default::default()
                },
            )?
            .exec(&db)
            .await?;

            inv.opt_in(&db, &PersonId(2), Analytics).await?;
            let analytics_after_reopt_in: Vec<i32> = analytics_event::Entity::find_for(&Analytics)
                .order_by_asc(analytics_event::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|e| e.id)
                .collect();

            Insert::one_for(
                &CoreOps,
                explicit_log::ActiveModel {
                    id: set(1),
                    person_id: set(PersonId(2)),
                    entry: set(Some("logged".to_owned())),
                },
            )
            .exec(&db)
            .await?;
            let explicit_ops_len = explicit_log::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .len();
            let unserving = explicit_log::Entity::find_for(&Unrelated)
                .select(explicit_log::Column::Id)
                .into_tuple::<(i32,)>()
                .all(&db)
                .await;

            Insert::one(order_head::ActiveModel {
                id: set(10),
                person_id: set(PersonId(2)),
                code: set("ORD-10"),
            })
            .exec(&db)
            .await?;
            let plain_join = order_head::Entity::find()
                .join(JoinType::LeftJoin, order_head::Relation::Person.def())
                .all(&db)
                .await;

            inv.opt_out(&db, &PersonId(2), Analytics).await?;
            let exported = inv.export(&db, &PersonId(2)).await?;

            Ok(Observed {
                before_opt_in_marketing,
                all_ops_count,
                after_opt_in_ids,
                streamed_len,
                paged_len,
                cursor_len,
                updated_count,
                tags_after_update,
                after_erase_len,
                analytics_initial,
                analytics_after_opt_out,
                del_opted_out,
                analytics_after_reopt_in,
                explicit_ops_len,
                unserving,
                plain_join,
                exported,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(observed: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            before_opt_in_marketing,
            all_ops_count,
            after_opt_in_ids,
            streamed_len,
            paged_len,
            cursor_len,
            updated_count,
            tags_after_update,
            after_erase_len,
            analytics_initial,
            analytics_after_opt_out,
            del_opted_out,
            analytics_after_reopt_in,
            explicit_ops_len,
            unserving,
            plain_join,
            exported,
        } = observed?;
        same(
            "marketing before opt-in",
            before_opt_in_marketing,
            Vec::<PersonId>::new(),
        )?;
        same("core ops sees all inserted rows", all_ops_count, 4)?;
        same(
            "marketing after opt-in",
            after_opt_in_ids,
            vec![PersonId(1)],
        )?;
        same("streamed count", streamed_len, 1)?;
        same("paged count", paged_len, 1)?;
        same("cursor count", cursor_len, 1)?;
        same("updated opted-in rows", updated_count, 1)?;
        same(
            "tags after update",
            tags_after_update,
            vec![
                (PersonId(1), "mailed".to_owned()),
                (PersonId(2), "beta".to_owned()),
                (PersonId(3), "gamma".to_owned()),
                (PersonId(4), "delta".to_owned()),
            ],
        )?;
        same("marketing after erase", after_erase_len, 0)?;
        same("analytics initial", analytics_initial, vec![1, 2, 3])?;
        same(
            "analytics after opt-out keeps NULL subject",
            analytics_after_opt_out,
            vec![2, 3],
        )?;
        same("delete opted-out row affects 0", del_opted_out, 0)?;
        same(
            "analytics after re-opt-in",
            analytics_after_reopt_in,
            vec![1, 2, 3],
        )?;
        same("explicit gated table under CoreOps", explicit_ops_len, 1)?;
        if !matches!(
            unserving,
            Err(Error::Scope(ScopeError::Purpose {
                ref table,
                field: None,
                category: None,
                ref activity,
            })) if table == "explicit_log" && activity == "unrelated"
        ) {
            return Err(format!("unexpected unserving result: {unserving:?}"));
        }
        if !matches!(
            plain_join,
            Err(Error::Scope(ScopeError::NoActivity { ref table })) if table == "person"
        ) {
            return Err(format!("unexpected plain join result: {plain_join:?}"));
        }
        same(
            "inventory export is not gated",
            exported.tables.iter().any(|t| t.table == "analytics_event"),
            true,
        )?;
        Ok(())
    }
    let ctx = TestContext::new("personal_gates_opt_in_out").await;
    verify(run(&ctx).await)
}

// [spec:pgorm:req:personal.gated/test]    links through `via(E)`, `any(..)`, `all(..)`, joins (`ON`), `SelectGraph`, and `Pipeline::from_for` exclude rows for subjects failing the activity's gate
#[pgorm_macros::test]
async fn gates_cover_links_joins_graphs_and_pipelines() -> Result<(), String> {
    struct Observed {
        via_ids: Vec<i32>,
        joined: Vec<(i32, Option<String>)>,
        graph_presence: Vec<(i32, bool)>,
        cards_initial: Vec<i32>,
        cards_after_p2: Vec<i32>,
        cards_after_guest: Vec<i32>,
        piped_emails: Vec<(PersonId, Option<String>)>,
        piped_via: Vec<(i32, Option<String>)>,
        joined_pipe: Vec<(i32, Option<String>)>,
    }
    async fn run(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let db = ctx.db.get().await?;
            let inv = restrictable_inventory();
            create_unscoped_schema(&db).await?;
            db.batch_execute(inv.migration_file("m1").text()).await?;
            seed_people(&db).await?;

            Insert::many([
                order_head::ActiveModel {
                    id: set(10),
                    person_id: set(PersonId(1)),
                    code: set("O-1"),
                },
                order_head::ActiveModel {
                    id: set(20),
                    person_id: set(PersonId(2)),
                    code: set("O-2"),
                },
            ])
            .exec(&db)
            .await?;
            Insert::many_for(
                &CoreOps,
                [
                    order_item::ActiveModel {
                        id: set(100),
                        order_id: set(10),
                        note: set(Some("gift wrap".to_owned())),
                    },
                    order_item::ActiveModel {
                        id: set(200),
                        order_id: set(20),
                        note: set(Some("express".to_owned())),
                    },
                ],
            )
            .exec(&db)
            .await?;

            inv.opt_in(&db, &PersonId(1), Marketing).await?;
            let via_ids: Vec<i32> = order_item::Entity::find_for(&Marketing)
                .order_by_asc(order_item::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|i| i.id)
                .collect();

            let joined: Vec<(i32, Option<String>)> = order_head::Entity::find()
                .left_join_for(&Marketing, person::Entity)
                .select((order_head::Column::Id, person::Column::Email))
                .order_by_asc(order_head::Column::Id)
                .into_tuple()
                .all(&db)
                .await?;

            let graph_presence: Vec<(i32, bool)> = order_head::Entity::graph_for(&Marketing)
                .join_maybe::<order_item::Entity>(order_item::Relation::OrderHead.def().rev())
                .order_by_asc(order_head::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|(head, item)| (head.id, item.is_some()))
                .collect();

            Insert::many_for(
                &CoreOps,
                [
                    joint_card::ActiveModel {
                        id: set(1),
                        giver_id: set(Some(PersonId(1))),
                        receiver_id: set(Some(PersonId(2))),
                        guest_id: set(Some(GuestId(9))),
                        any_note: set(Some("from 1 with guest 9".to_owned())),
                        all_card: set(Some("shared 1 and 2".to_owned())),
                    },
                    joint_card::ActiveModel {
                        id: set(2),
                        giver_id: set(Some(PersonId(1))),
                        receiver_id: set(Some(PersonId(1))),
                        guest_id: set(None),
                        any_note: set(Some("solo 1".to_owned())),
                        all_card: set(Some("self 1".to_owned())),
                    },
                ],
            )
            .exec(&db)
            .await?;

            let cards_initial: Vec<i32> = joint_card::Entity::find_for(&Marketing)
                .order_by_asc(joint_card::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|c| c.id)
                .collect();

            inv.opt_in(&db, &PersonId(2), Marketing).await?;
            let cards_after_p2: Vec<i32> = joint_card::Entity::find_for(&Marketing)
                .order_by_asc(joint_card::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|c| c.id)
                .collect();

            inv.opt_in(&db, &GuestId(9), Marketing).await?;
            let cards_after_guest: Vec<i32> = joint_card::Entity::find_for(&Marketing)
                .order_by_asc(joint_card::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|c| c.id)
                .collect();

            inv.opt_out(&db, &PersonId(2), Marketing).await?;
            let piped_emails: Vec<(PersonId, Option<String>)> =
                Pipeline::from_for(&Marketing, person::Entity)
                    .select((person::Column::Id, person::Column::Email))
                    .sort(person::Column::Id)
                    .into_tuple()?
                    .all(&db)
                    .await?;

            let piped_via: Vec<(i32, Option<String>)> =
                Pipeline::from_for(&Marketing, order_item::Entity)
                    .select((order_item::Column::Id, order_item::Column::Note))
                    .sort(order_item::Column::Id)
                    .into_tuple()?
                    .all(&db)
                    .await?;

            let gated_people = Pipeline::from_for(&Marketing, person::Entity)
                .select((person::Column::Id, person::Column::Email));
            let joined_pipe: Vec<(i32, Option<String>)> = {
                use pgorm::pipeline::ExprOps as _;
                Pipeline::from(order_head::Entity)
                    .join(
                        JoinSide::Inner,
                        gated_people,
                        order_head::Column::PersonId.eq(alias("id")),
                    )
                    .select((order_head::Column::Id, alias("email")))
                    .sort(order_head::Column::Id)
                    .into_tuple()?
                    .all(&db)
                    .await?
            };

            Ok(Observed {
                via_ids,
                joined,
                graph_presence,
                cards_initial,
                cards_after_p2,
                cards_after_guest,
                piped_emails,
                piped_via,
                joined_pipe,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(observed: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            via_ids,
            joined,
            graph_presence,
            cards_initial,
            cards_after_p2,
            cards_after_guest,
            piped_emails,
            piped_via,
            joined_pipe,
        } = observed?;
        same("via(order_head) ids", via_ids, vec![100])?;
        same(
            "left_join_for ON gate",
            joined,
            vec![(10, Some("ada@example.com".to_owned())), (20, None)],
        )?;
        same(
            "SelectGraph join_maybe ON gate",
            graph_presence,
            vec![(10, true), (20, false)],
        )?;
        same("joint_card before p2/guest opt-in", cards_initial, vec![2])?;
        same("joint_card before guest opt-in", cards_after_p2, vec![2])?;
        same("joint_card after all opt-in", cards_after_guest, vec![1, 2])?;
        same(
            "pipeline from_for direct gate",
            piped_emails,
            vec![(PersonId(1), Some("ada@example.com".to_owned()))],
        )?;
        same(
            "pipeline from_for via gate",
            piped_via,
            vec![(100, Some("gift wrap".to_owned()))],
        )?;
        same(
            "pipeline joined gated source",
            joined_pipe,
            vec![(10, Some("ada@example.com".to_owned()))],
        )?;
        Ok(())
    }
    let ctx = TestContext::new("personal_gates_links_joins_pipe").await;
    verify(run(&ctx).await)
}

// [spec:pgorm:req:personal.purpose/test]    run-time purpose limitation refuses disallowed personal fields in dynamic projections, filters, orderings, group/having, join conditions, ActiveModel Set fields, ON CONFLICT updates, and pipelines with `ScopeError::Purpose` before sending anything; classified, non-personal, and no-activity statements are outside purposes
#[pgorm_macros::test]
async fn purpose_limitation_refuses_dynamic_reads_and_writes_unsent() -> Result<(), String> {
    struct Observed {
        allowed_secret: Option<String>,
        allowed_len: usize,
        select_err: Result<Vec<(PersonId, Option<String>)>, Error>,
        filter_err: Result<Vec<MarketingRecipient>, Error>,
        order_err: Result<Vec<MarketingRecipient>, Error>,
        group_err: Result<Vec<(Option<String>,)>, Error>,
        join_err: Result<Vec<(i32,)>, Error>,
        insert_err: Result<u64, Error>,
        inserted_p99: bool,
        on_conflict_err: Result<u64, Error>,
        update_set_err: Result<u64, Error>,
        update_filter_err: Result<u64, Error>,
        ada_after_refusals: (Option<String>, Option<String>),
        delete_err: Result<u64, Error>,
        total_people_after_delete_refusal: usize,
        pipeline_errs: Vec<Result<String, PipelineError>>,
        ungated_memo_len: usize,
    }
    async fn run(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let db = ctx.db.get().await?;
            let inv = restrictable_inventory();
            create_unscoped_schema(&db).await?;
            db.batch_execute(inv.migration_file("m1").text()).await?;
            seed_people(&db).await?;
            inv.opt_in(&db, &PersonId(1), Marketing).await?;

            let ok: Vec<MarketingRecipient> = person::Entity::find_for(&Marketing)
                .filter(person::Column::Tag.eq("alpha"))
                .filter(person::Column::Secret.eq("sec-1"))
                .order_by_asc(person::Column::Email)
                .into_partial_model()
                .all(&db)
                .await?;
            let allowed_len = ok.len();
            let allowed_secret = ok.first().and_then(|r| r.secret.clone());

            let select_err = person::Entity::find_for(&Marketing)
                .select((person::Column::Id, person::Column::Name))
                .into_tuple::<(PersonId, Option<String>)>()
                .all(&db)
                .await;

            let filter_err = person::Entity::find_for(&Marketing)
                .filter(person::Column::Name.eq("Ada"))
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await;

            let order_err = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Name)
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await;

            let group_err = person::Entity::find_for(&Marketing)
                .select(person::Column::Email)
                .group_by(person::Column::Name)
                .group_by(person::Column::Email)
                .into_tuple::<(Option<String>,)>()
                .all(&db)
                .await;

            let join_err = order_head::Entity::find()
                .join_for(
                    &Marketing,
                    pgorm::JoinType::InnerJoin,
                    order_head::Relation::Person.def(),
                )
                .filter(person::Column::Name.eq("Ada"))
                .select(order_head::Column::Id)
                .into_tuple::<(i32,)>()
                .all(&db)
                .await;

            let insert_err = Insert::one_for(
                &Marketing,
                person::ActiveModel {
                    id: set(PersonId(99)),
                    tag: set("bad"),
                    name: set(Some("ShouldNotInsert".to_owned())),
                    email: set(Some("bad@example.com".to_owned())),
                    secret: ActiveValue::NotSet,
                },
            )
            .exec(&db)
            .await;
            let inserted_p99 = person::Entity::find_by_id_for(&CoreOps, PersonId(99))
                .one_opt(&db)
                .await?
                .is_some();

            let on_conflict_err = Insert::one_for(
                &Marketing,
                person::ActiveModel {
                    id: set(PersonId(1)),
                    tag: set("conflict"),
                    email: set(Some("new@example.com".to_owned())),
                    ..Default::default()
                },
            )
            .on_conflict(
                OnConflict::column(person::Column::Id)
                    .value(person::Column::Name, Expr::val("Overwritten"))
                    .to_owned(),
            )
            .exec(&db)
            .await;

            let update_set_err = Update::many_for(&Marketing, person::Entity)
                .set(person::ActiveModel {
                    name: set(Some("Changed".to_owned())),
                    ..Default::default()
                })
                .exec(&db)
                .await;

            let update_filter_err = Update::many_for(&Marketing, person::Entity)
                .col_expr(person::Column::Email, Expr::val("x@y.z").into())
                .filter(person::Column::Name.eq("Ada"))
                .exec(&db)
                .await;
            let ada = person::Entity::find_by_id_for(&CoreOps, PersonId(1))
                .one(&db)
                .await?;
            let ada_after_refusals = (ada.name, ada.email);

            let delete_err = Delete::many_for(&Marketing, person::Entity)
                .filter(person::Column::Name.eq("Ada"))
                .exec(&db)
                .await;
            let total_people_after_delete_refusal =
                person::Entity::find_for(&CoreOps).all(&db).await?.len();

            let pipeline_errs = {
                use pgorm::pipeline::ExprOps as _;
                [
                    Pipeline::from_for(&Marketing, person::Entity),
                    Pipeline::from_for(&Marketing, person::Entity)
                        .select((person::Column::Id, person::Column::Name)),
                    Pipeline::from_for(&Marketing, person::Entity)
                        .filter(person::Column::Name.eq("Ada"))
                        .select(person::Column::Email),
                    Pipeline::from_for(&Marketing, person::Entity)
                        .sort(person::Column::Name)
                        .select(person::Column::Email),
                ]
                .into_iter()
                .map(|p| p.into_sql().map(|(sql, _)| sql))
                .collect()
            };

            Insert::one(ungated_memo::ActiveModel {
                id: set(1),
                person_id: set(PersonId(1)),
                memo: set(Some("plain read".to_owned())),
            })
            .exec(&db)
            .await?;
            let ungated_memo_len = ungated_memo::Entity::find().all(&db).await?.len();

            Ok(Observed {
                allowed_secret,
                allowed_len,
                select_err,
                filter_err,
                order_err,
                group_err,
                join_err,
                insert_err,
                inserted_p99,
                on_conflict_err,
                update_set_err,
                update_filter_err,
                ada_after_refusals,
                delete_err,
                total_people_after_delete_refusal,
                pipeline_errs,
                ungated_memo_len,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(observed: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            allowed_secret,
            allowed_len,
            select_err,
            filter_err,
            order_err,
            group_err,
            join_err,
            insert_err,
            inserted_p99,
            on_conflict_err,
            update_set_err,
            update_filter_err,
            ada_after_refusals,
            delete_err,
            total_people_after_delete_refusal,
            pipeline_errs,
            ungated_memo_len,
        } = observed?;
        let check_name_purpose = |label: &str, err: Option<&Error>| -> Result<(), String> {
            match err {
                Some(Error::Scope(ScopeError::Purpose {
                    table,
                    field: Some(field),
                    category: Some(category),
                    activity,
                })) if table == "person"
                    && field == "name"
                    && category == "full_name"
                    && activity == "marketing" =>
                {
                    Ok(())
                }
                other => Err(format!(
                    "{label}: expected name purpose error, got {other:?}"
                )),
            }
        };
        same("allowed read count", allowed_len, 1)?;
        same(
            "allowed classified secret",
            allowed_secret.as_deref(),
            Some("sec-1"),
        )?;
        check_name_purpose("select", select_err.as_ref().err())?;
        check_name_purpose("filter", filter_err.as_ref().err())?;
        check_name_purpose("order", order_err.as_ref().err())?;
        check_name_purpose("group", group_err.as_ref().err())?;
        check_name_purpose("join", join_err.as_ref().err())?;
        check_name_purpose("insert", insert_err.as_ref().err())?;
        same("refused insert sent nothing", inserted_p99, false)?;
        check_name_purpose("on_conflict", on_conflict_err.as_ref().err())?;
        check_name_purpose("update set", update_set_err.as_ref().err())?;
        check_name_purpose("update filter", update_filter_err.as_ref().err())?;
        same(
            "ada untouched after update refusals",
            ada_after_refusals,
            (Some("Ada".to_owned()), Some("ada@example.com".to_owned())),
        )?;
        check_name_purpose("delete filter", delete_err.as_ref().err())?;
        same(
            "all 3 people untouched after delete refusal",
            total_people_after_delete_refusal,
            3,
        )?;
        same("pipeline refusal count", pipeline_errs.len(), 4)?;
        for (idx, result) in pipeline_errs.iter().enumerate() {
            if !matches!(
                result,
                Err(PipelineError::Scope(ScopeError::Purpose {
                    table,
                    field: Some(field),
                    category: Some(category),
                    activity,
                })) if table == "person"
                    && field == "name"
                    && category == "full_name"
                    && activity == "marketing"
            ) {
                return Err(format!("pipeline #{idx}: unexpected {result:?}"));
            }
        }
        same("ungated table under no activity", ungated_memo_len, 1)?;
        Ok(())
    }
    let ctx = TestContext::new("personal_gates_purpose").await;
    verify(run(&ctx).await)
}

// [spec:pgorm:sem:personal.derived-consent/test]    a `derived` category carries every `opt_in` gate of its activities into every activity serving it, including `gate = none` activities, and withdrawing any single carried `opt_in` excludes the subject's rows everywhere
#[pgorm_macros::test]
async fn derived_category_carries_all_opt_in_gates() -> Result<(), String> {
    struct Observed {
        single_before: usize,
        double_before: usize,
        single_after_profiling: Vec<i32>,
        piped_after_profiling: Vec<(i32, Option<i32>)>,
        double_ops_after_profiling: usize,
        double_prof_after_profiling: usize,
        double_ops_after_both: usize,
        double_prof_after_both: usize,
        double_ops_after_withdraw: usize,
        double_ad_after_withdraw: usize,
        updated_after_withdraw: u64,
    }
    async fn run(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let db = ctx.db.get().await?;
            let inv = restrictable_inventory();
            create_unscoped_schema(&db).await?;
            db.batch_execute(inv.migration_file("m1").text()).await?;
            seed_people(&db).await?;

            Insert::many_for(
                &CoreOps,
                [
                    derived_single::ActiveModel {
                        id: set(1),
                        person_id: set(PersonId(1)),
                        score: set(Some(90)),
                    },
                    derived_single::ActiveModel {
                        id: set(2),
                        person_id: set(PersonId(2)),
                        score: set(Some(50)),
                    },
                ],
            )
            .exec(&db)
            .await?;
            Insert::one_for(
                &CoreOps,
                derived_double::ActiveModel {
                    id: set(1),
                    person_id: set(PersonId(1)),
                    score: set(Some(77)),
                },
            )
            .exec(&db)
            .await?;

            let single_before = derived_single::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .len();
            let double_before = derived_double::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .len();

            inv.opt_in(&db, &PersonId(1), Profiling).await?;
            let single_after_profiling: Vec<i32> = derived_single::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .into_iter()
                .map(|r| r.id)
                .collect();
            let piped_after_profiling: Vec<(i32, Option<i32>)> =
                Pipeline::from_for(&CoreOps, derived_single::Entity)
                    .select((derived_single::Column::Id, derived_single::Column::Score))
                    .into_tuple()?
                    .all(&db)
                    .await?;
            let double_ops_after_profiling = derived_double::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .len();
            let double_prof_after_profiling = derived_double::Entity::find_for(&Profiling)
                .all(&db)
                .await?
                .len();

            inv.opt_in(&db, &PersonId(1), AdTargeting).await?;
            let double_ops_after_both = derived_double::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .len();
            let double_prof_after_both = derived_double::Entity::find_for(&Profiling)
                .all(&db)
                .await?
                .len();

            inv.opt_out(&db, &PersonId(1), Profiling).await?;
            let double_ops_after_withdraw = derived_double::Entity::find_for(&CoreOps)
                .all(&db)
                .await?
                .len();
            let double_ad_after_withdraw = derived_double::Entity::find_for(&AdTargeting)
                .all(&db)
                .await?
                .len();
            let updated_after_withdraw = Update::many_for(&CoreOps, derived_single::Entity)
                .col_expr(derived_single::Column::Score, Expr::val(Some(99)).into())
                .exec(&db)
                .await?;

            Ok(Observed {
                single_before,
                double_before,
                single_after_profiling,
                piped_after_profiling,
                double_ops_after_profiling,
                double_prof_after_profiling,
                double_ops_after_both,
                double_prof_after_both,
                double_ops_after_withdraw,
                double_ad_after_withdraw,
                updated_after_withdraw,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(observed: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            single_before,
            double_before,
            single_after_profiling,
            piped_after_profiling,
            double_ops_after_profiling,
            double_prof_after_profiling,
            double_ops_after_both,
            double_prof_after_both,
            double_ops_after_withdraw,
            double_ad_after_withdraw,
            updated_after_withdraw,
        } = observed?;
        same("derived_single before opt-in", single_before, 0)?;
        same("derived_double before opt-in", double_before, 0)?;
        same(
            "derived_single after Profiling opt-in",
            single_after_profiling,
            vec![1],
        )?;
        same(
            "pipeline derived_single after Profiling opt-in",
            piped_after_profiling,
            vec![(1, Some(90))],
        )?;
        same(
            "derived_double CoreOps still excluded without AdTargeting",
            double_ops_after_profiling,
            0,
        )?;
        same(
            "derived_double Profiling still excluded without AdTargeting",
            double_prof_after_profiling,
            0,
        )?;
        same(
            "derived_double CoreOps visible after both opt-ins",
            double_ops_after_both,
            1,
        )?;
        same(
            "derived_double Profiling visible after both opt-ins",
            double_prof_after_both,
            1,
        )?;
        same(
            "derived_double CoreOps excluded after Profiling withdrawal",
            double_ops_after_withdraw,
            0,
        )?;
        same(
            "derived_double AdTargeting excluded after Profiling withdrawal",
            double_ad_after_withdraw,
            0,
        )?;
        same(
            "update derived_single after withdrawal affects 0",
            updated_after_withdraw,
            0,
        )?;
        Ok(())
    }
    let ctx = TestContext::new("personal_gates_derived").await;
    verify(run(&ctx).await)
}

// [spec:pgorm:req:personal.restriction/test]    `restrictable()` refuses ungated personal tables at `build()`, non-restrictable inventories omit restriction functions and refuse `restrict`/`unrestrict` with `PersonalError::NotRestrictable` before sending, `restrict`/`unrestrict` append entries and report every reached recipient across activities, active restriction excludes rows under every activity unless `when_restricted = continue` while inserts and inventory calls continue, and `unrestrict` or `erased` lifts the restriction
#[pgorm_macros::test]
async fn restriction_lifecycle_and_when_restricted_continue() -> Result<(), String> {
    struct Observed {
        ungated_build_err: Option<Error>,
        plain_sql: String,
        plain_restrict: Result<ChoiceReport, Error>,
        plain_unrestrict: Result<ChoiceReport, Error>,
        plain_choice_restrict: Result<ChoiceReport, Error>,
        layer_sql: String,
        restricted: ChoiceReport,
        restricted_debug: String,
        ops_while_restricted: Vec<PersonId>,
        mkt_while_restricted: Vec<PersonId>,
        pipe_while_restricted: Vec<(PersonId,)>,
        updated_while_restricted: u64,
        legal_while_restricted: Vec<PersonId>,
        legal_pipe_while_restricted: Vec<(PersonId,)>,
        exported_while_restricted: SubjectExport,
        unrestricted: ChoiceReport,
        ops_after_unrestrict: usize,
        mkt_after_unrestrict: Vec<PersonId>,
        ops_after_p2_restrict: usize,
        ops_after_p2_erase: usize,
    }
    async fn run(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let db = ctx.db.get().await?;

            let ungated_build_err = Inventory::<()>::new()
                .entity::<person::Entity>()
                .entity::<ungated_memo::Entity>()
                .functions(FunctionSecurity::Invoker)
                .evidence(Period::Years(3), ConsentRecords)
                .restrictable()
                .build()
                .err();

            let plain = non_restrictable_inventory();
            let plain_sql = plain.migration_file("plain").text().to_owned();
            let plain_restrict = plain.restrict(&db, &PersonId(1)).await;
            let plain_unrestrict = plain.unrestrict(&db, &PersonId(1)).await;
            let plain_choice_restrict = plain.choice("v1", "ada").restrict(&db, &PersonId(1)).await;

            let inv = restrictable_inventory();
            let layer_sql = inv.migration_file("m1").text().to_owned();
            create_unscoped_schema(&db).await?;
            db.batch_execute(&layer_sql).await?;
            seed_people(&db).await?;
            inv.opt_in(&db, &PersonId(1), Marketing).await?;
            inv.opt_in(&db, &PersonId(2), Marketing).await?;

            db.batch_execute(
                "INSERT INTO pgorm_personal.disclosed_person \
                   (id, recipient, activity, categories, source, authority) VALUES \
                 (1, 'mailer', 'marketing', ARRAY['email'], 'campaign', 'consent')",
            )
            .await?;

            let restricted = inv
                .choice("dispute-2026", "ada@example.com")
                .restrict(&db, &PersonId(1))
                .await?;
            let restricted_debug = format!("{restricted:?}");

            let ops_while_restricted: Vec<PersonId> = person::Entity::find_for(&CoreOps)
                .order_by_asc(person::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|p| p.id)
                .collect();

            let mkt_while_restricted: Vec<PersonId> = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Id)
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await?
                .into_iter()
                .map(|p| p.id)
                .collect();

            let pipe_while_restricted: Vec<(PersonId,)> =
                Pipeline::from_for(&CoreOps, person::Entity)
                    .select(person::Column::Id)
                    .sort(person::Column::Id)
                    .into_tuple()?
                    .all(&db)
                    .await?;

            let updated_while_restricted = Update::many_for(&CoreOps, person::Entity)
                .filter(person::Column::Id.eq(PersonId(1)))
                .col_expr(person::Column::Tag, Expr::val("blocked").into())
                .exec(&db)
                .await?;

            let legal_while_restricted: Vec<PersonId> = person::Entity::find_for(&LegalAudit)
                .order_by_asc(person::Column::Id)
                .all(&db)
                .await?
                .into_iter()
                .map(|p| p.id)
                .collect();
            let legal_pipe_while_restricted: Vec<(PersonId,)> =
                Pipeline::from_for(&LegalAudit, person::Entity)
                    .select(person::Column::Id)
                    .sort(person::Column::Id)
                    .into_tuple()?
                    .all(&db)
                    .await?;

            Insert::one_for(
                &CoreOps,
                explicit_log::ActiveModel {
                    id: set(1),
                    person_id: set(PersonId(1)),
                    entry: set(Some("stored while restricted".to_owned())),
                },
            )
            .exec(&db)
            .await?;
            let exported_while_restricted = inv.export(&db, &PersonId(1)).await?;

            let unrestricted = inv.unrestrict(&db, &PersonId(1)).await?;
            let ops_after_unrestrict = person::Entity::find_for(&CoreOps).all(&db).await?.len();
            let mkt_after_unrestrict: Vec<PersonId> = person::Entity::find_for(&Marketing)
                .order_by_asc(person::Column::Id)
                .into_partial_model::<MarketingRecipient>()
                .all(&db)
                .await?
                .into_iter()
                .map(|p| p.id)
                .collect();

            inv.restrict(&db, &PersonId(2)).await?;
            let ops_after_p2_restrict = person::Entity::find_for(&CoreOps).all(&db).await?.len();
            inv.erase(&db, &PersonId(2)).await?;
            let ops_after_p2_erase = person::Entity::find_for(&CoreOps).all(&db).await?.len();

            Ok(Observed {
                ungated_build_err,
                plain_sql,
                plain_restrict,
                plain_unrestrict,
                plain_choice_restrict,
                layer_sql,
                restricted,
                restricted_debug,
                ops_while_restricted,
                mkt_while_restricted,
                pipe_while_restricted,
                updated_while_restricted,
                legal_while_restricted,
                legal_pipe_while_restricted,
                exported_while_restricted,
                unrestricted,
                ops_after_unrestrict,
                mkt_after_unrestrict,
                ops_after_p2_restrict,
                ops_after_p2_erase,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(observed: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            ungated_build_err,
            plain_sql,
            plain_restrict,
            plain_unrestrict,
            plain_choice_restrict,
            layer_sql,
            restricted,
            restricted_debug,
            ops_while_restricted,
            mkt_while_restricted,
            pipe_while_restricted,
            updated_while_restricted,
            legal_while_restricted,
            legal_pipe_while_restricted,
            exported_while_restricted,
            unrestricted,
            ops_after_unrestrict,
            mkt_after_unrestrict,
            ops_after_p2_restrict,
            ops_after_p2_erase,
        } = observed?;
        if !matches!(
            ungated_build_err,
            Some(Error::Personal(PersonalError::Declaration(ref reasons)))
                if reasons
                    .iter()
                    .any(|r| r.contains("ungated_memo") && r.contains("not gated"))
        ) {
            return Err(format!("unexpected build refusal: {ungated_build_err:?}"));
        }
        same(
            "plain layer omits restrict_person",
            plain_sql.contains("restrict_person"),
            false,
        )?;
        same(
            "plain layer omits unrestrict_person",
            plain_sql.contains("unrestrict_person"),
            false,
        )?;
        if !matches!(
            plain_restrict,
            Err(Error::Personal(PersonalError::NotRestrictable {
                call: "restrict"
            }))
        ) {
            return Err(format!("unexpected plain restrict: {plain_restrict:?}"));
        }
        if !matches!(
            plain_unrestrict,
            Err(Error::Personal(PersonalError::NotRestrictable {
                call: "unrestrict"
            }))
        ) {
            return Err(format!("unexpected plain unrestrict: {plain_unrestrict:?}"));
        }
        if !matches!(
            plain_choice_restrict,
            Err(Error::Personal(PersonalError::NotRestrictable {
                call: "restrict"
            }))
        ) {
            return Err(format!(
                "unexpected plain choice restrict: {plain_choice_restrict:?}"
            ));
        }
        same(
            "restrictable layer emits restrict_person",
            layer_sql.contains("restrict_person"),
            true,
        )?;
        same(
            "restrictable layer emits unrestrict_person",
            layer_sql.contains("unrestrict_person"),
            true,
        )?;
        same(
            "restricted entry",
            (
                restricted.entry.kind,
                restricted.entry.activity.as_deref(),
                restricted.entry.statement.as_deref(),
                restricted.entry.by.as_deref(),
            ),
            (
                ChoiceKind::Restrict,
                None,
                Some("dispute-2026"),
                Some("ada@example.com"),
            ),
        )?;
        same(
            "ChoiceReport Debug masks personal by",
            restricted_debug.contains("ada@example.com"),
            false,
        )?;
        let declared_names: Vec<&str> = restricted
            .recipients
            .declared
            .iter()
            .map(|r| r.name())
            .collect();
        same(
            "restricted declared recipients",
            declared_names,
            vec!["hosting", "mailer"],
        )?;
        same(
            "restricted disclosed recipients",
            restricted
                .recipients
                .disclosed
                .iter()
                .map(|d| d.recipient.as_str())
                .collect::<Vec<_>>(),
            vec!["mailer"],
        )?;
        same(
            "CoreOps excludes restricted subject",
            ops_while_restricted,
            vec![PersonId(2), PersonId(3)],
        )?;
        same(
            "Marketing excludes restricted subject",
            mkt_while_restricted,
            vec![PersonId(2)],
        )?;
        same(
            "Pipeline CoreOps excludes restricted subject",
            pipe_while_restricted,
            vec![(PersonId(2),), (PersonId(3),)],
        )?;
        same(
            "Update excludes restricted subject",
            updated_while_restricted,
            0,
        )?;
        same(
            "LegalAudit when_restricted=continue sees restricted subject",
            legal_while_restricted,
            vec![PersonId(1), PersonId(2), PersonId(3)],
        )?;
        same(
            "Pipeline LegalAudit sees restricted subject",
            legal_pipe_while_restricted,
            vec![(PersonId(1),), (PersonId(2),), (PersonId(3),)],
        )?;
        same(
            "export includes rows stored while restricted",
            exported_while_restricted
                .tables
                .iter()
                .any(|t| t.table == "explicit_log"),
            true,
        )?;
        same(
            "export includes restrict choice entry",
            exported_while_restricted
                .choices
                .iter()
                .any(|c| c.kind == ChoiceKind::Restrict),
            true,
        )?;
        same(
            "unrestrict entry kind",
            unrestricted.entry.kind,
            ChoiceKind::Unrestrict,
        )?;
        same("CoreOps after unrestrict", ops_after_unrestrict, 3)?;
        same(
            "Marketing after unrestrict",
            mkt_after_unrestrict,
            vec![PersonId(1), PersonId(2)],
        )?;
        same("CoreOps after p2 restrict", ops_after_p2_restrict, 2)?;
        same(
            "CoreOps after p2 erase lifts restriction",
            ops_after_p2_erase,
            3,
        )?;
        Ok(())
    }
    let ctx = TestContext::new("personal_gates_restriction").await;
    verify(run(&ctx).await)
}

// [spec:pgorm:req:personal.gated/test]    `#[derive(ScopeContext)]` with `#[pgorm(activity)]` beside scopes holds both scopes and activity; choices and restrictions recorded under one scope value (or `Every`) gate only statements under those scope values, including scoped `via(E)` links
// [spec:pgorm:req:personal.restriction/test]    `restrict_for` and `unrestrict_for` scope restrictions to the context's scope values (`NULL` for `Every`)
#[pgorm_macros::test]
async fn scoped_activity_contexts_and_scoped_restrictions() -> Result<(), String> {
    struct Observed {
        t1_emails: Vec<Option<String>>,
        t1_msgs: Vec<Option<String>>,
        t2_emails_len: usize,
        t2_msgs_len: usize,
        every_emails_before: usize,
        every_emails_after: usize,
        t1_ops_restricted: usize,
        t1_mkt_restricted: usize,
        t1_legal_restricted: usize,
        t2_ops_restricted: usize,
        every_ops_restricted: usize,
        t1_ops_unrestricted: usize,
    }
    async fn run(ctx: &TestContext) -> Result<Observed, String> {
        let produced: Result<Observed, Error> = async {
            let db = ctx.db.get().await?;
            let inv = scoped_restrictable_inventory();
            create_scoped_schema(&db).await?;
            db.batch_execute(inv.migration_file("m1").text()).await?;

            let t1_ops = TenantCoreOps {
                tenant: TenantId(1),
                activity: CoreOps,
            };
            let t2_ops = TenantCoreOps {
                tenant: TenantId(2),
                activity: CoreOps,
            };
            let t1_mkt = TenantMarketing {
                tenant: TenantId(1),
                activity: Marketing,
            };
            let t2_mkt = TenantMarketing {
                tenant: TenantId(2),
                activity: Marketing,
            };
            let t1_legal = TenantLegalAudit {
                tenant: TenantId(1),
                activity: LegalAudit,
            };
            let every_mkt = EveryTenantMarketing {
                tenant: Every::new(),
                activity: Marketing,
            };
            let every_ops = EveryTenantCoreOps {
                tenant: Every::new(),
                activity: CoreOps,
            };

            Insert::one_for(
                &t1_ops,
                scoped_customer::ActiveModel {
                    id: set(1),
                    person_id: set(PersonId(1)),
                    name: set(Some("Ada T1".to_owned())),
                    email: set(Some("ada@t1.example".to_owned())),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;
            Insert::one_for(
                &t2_ops,
                scoped_customer::ActiveModel {
                    id: set(2),
                    person_id: set(PersonId(1)),
                    name: set(Some("Ada T2".to_owned())),
                    email: set(Some("ada@t2.example".to_owned())),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;
            Insert::one_for(
                &TenantId(1),
                scoped_parent::ActiveModel {
                    id: set(10),
                    person_id: set(PersonId(1)),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;
            Insert::one_for(
                &TenantId(2),
                scoped_parent::ActiveModel {
                    id: set(20),
                    person_id: set(PersonId(1)),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;
            Insert::one_for(
                &t1_ops,
                scoped_msg::ActiveModel {
                    id: set(100),
                    parent_id: set(10),
                    body: set(Some("hello t1".to_owned())),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;
            Insert::one_for(
                &t2_ops,
                scoped_msg::ActiveModel {
                    id: set(200),
                    parent_id: set(20),
                    body: set(Some("hello t2".to_owned())),
                    ..Default::default()
                },
            )
            .exec(&db)
            .await?;

            inv.opt_in_for(&db, &TenantId(1), &PersonId(1), Marketing)
                .await?;

            let t1_emails: Vec<Option<String>> = scoped_customer::Entity::find_for(&t1_mkt)
                .into_partial_model::<ScopedEmail>()
                .all(&db)
                .await?
                .into_iter()
                .map(|r| r.email)
                .collect();
            let t1_msgs: Vec<Option<String>> = scoped_msg::Entity::find_for(&t1_mkt)
                .all(&db)
                .await?
                .into_iter()
                .map(|m| m.body)
                .collect();
            let t2_emails_len = scoped_customer::Entity::find_for(&t2_mkt)
                .into_partial_model::<ScopedEmail>()
                .all(&db)
                .await?
                .len();
            let t2_msgs_len = scoped_msg::Entity::find_for(&t2_mkt).all(&db).await?.len();
            let every_emails_before = scoped_customer::Entity::find_for(&every_mkt)
                .into_partial_model::<ScopedEmail>()
                .all(&db)
                .await?
                .len();

            inv.opt_in_for(&db, &Every::<TenantId>::new(), &PersonId(1), Marketing)
                .await?;
            let every_emails_after = scoped_customer::Entity::find_for(&every_mkt)
                .order_by_asc(scoped_customer::Column::Id)
                .into_partial_model::<ScopedEmail>()
                .all(&db)
                .await?
                .len();

            inv.choice("tenant-1-dispute", "admin")
                .restrict_for(&db, &TenantId(1), &PersonId(1))
                .await?;
            let t1_ops_restricted = scoped_customer::Entity::find_for(&t1_ops)
                .all(&db)
                .await?
                .len();
            let t1_mkt_restricted = scoped_customer::Entity::find_for(&t1_mkt)
                .into_partial_model::<ScopedEmail>()
                .all(&db)
                .await?
                .len();
            let t1_legal_restricted = scoped_customer::Entity::find_for(&t1_legal)
                .all(&db)
                .await?
                .len();
            let t2_ops_restricted = scoped_customer::Entity::find_for(&t2_ops)
                .all(&db)
                .await?
                .len();
            let every_ops_restricted = scoped_customer::Entity::find_for(&every_ops)
                .all(&db)
                .await?
                .len();

            inv.unrestrict_for(&db, &TenantId(1), &PersonId(1)).await?;
            let t1_ops_unrestricted = scoped_customer::Entity::find_for(&t1_ops)
                .all(&db)
                .await?
                .len();

            Ok(Observed {
                t1_emails,
                t1_msgs,
                t2_emails_len,
                t2_msgs_len,
                every_emails_before,
                every_emails_after,
                t1_ops_restricted,
                t1_mkt_restricted,
                t1_legal_restricted,
                t2_ops_restricted,
                every_ops_restricted,
                t1_ops_unrestricted,
            })
        }
        .await;
        produced.map_err(|error| error.to_string())
    }
    fn verify(observed: Result<Observed, String>) -> Result<(), String> {
        let Observed {
            t1_emails,
            t1_msgs,
            t2_emails_len,
            t2_msgs_len,
            every_emails_before,
            every_emails_after,
            t1_ops_restricted,
            t1_mkt_restricted,
            t1_legal_restricted,
            t2_ops_restricted,
            every_ops_restricted,
            t1_ops_unrestricted,
        } = observed?;
        same(
            "tenant 1 marketing emails",
            t1_emails,
            vec![Some("ada@t1.example".to_owned())],
        )?;
        same(
            "tenant 1 via scoped_parent messages",
            t1_msgs,
            vec![Some("hello t1".to_owned())],
        )?;
        same("tenant 2 marketing emails", t2_emails_len, 0)?;
        same("tenant 2 via messages", t2_msgs_len, 0)?;
        same("every before Every opt-in", every_emails_before, 0)?;
        same("every after Every opt-in", every_emails_after, 2)?;
        same("tenant 1 CoreOps while restricted", t1_ops_restricted, 0)?;
        same("tenant 1 Marketing while restricted", t1_mkt_restricted, 0)?;
        same(
            "tenant 1 LegalAudit while restricted",
            t1_legal_restricted,
            1,
        )?;
        same("tenant 2 CoreOps unaffected", t2_ops_restricted, 1)?;
        same("Every CoreOps unaffected", every_ops_restricted, 2)?;
        same("tenant 1 CoreOps after unrestrict", t1_ops_unrestricted, 1)?;
        Ok(())
    }
    let ctx = TestContext::new("personal_gates_scoped").await;
    verify(run(&ctx).await)
}
