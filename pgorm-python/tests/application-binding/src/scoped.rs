//! A company's notes, each held to its company and to the user who wrote
//! it: scoped entities, registered with their scopes so every statement
//! Python builds on them carries the scopes, as Rust's `_for` forms do.

use pgorm::entity::prelude::*;

/// A company, the scope its members' notes are held to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct CompanyId(pub i64);

/// A user, the scope what one member wrote is held to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct UserId(pub i64);

/// A participant in a message (sender or recipient): a written `ScopeOn`
/// scope that is not itself a column `ValueType`, registered with `scope_with`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Scope)]
pub struct Recipient(pub UserId);

pub mod company {
    use super::CompanyId;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "python_scopes", table_name = "company")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false, scope)]
        pub id: CompanyId,
        pub name: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(has_many = super::note::Entity)]
        Note,
        #[pgorm(has_many = super::message::Entity)]
        Message,
    }
}

pub mod note {
    use super::{CompanyId, UserId};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "python_scopes", table_name = "note")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i64,
        #[pgorm(scope)]
        pub company_id: CompanyId,
        #[pgorm(scope)]
        pub author_id: UserId,
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::company::Entity,
            from = Column::CompanyId,
            to = super::company::Column::Id
        )]
        Company,
    }
}

pub mod message {
    use super::{Recipient, UserId};
    use pgorm::entity::prelude::*;
    use pgorm::pgorm_query::Name;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(
        schema_name = "python_scopes",
        table_name = "message",
        scope(Recipient)
    )]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        pub company_id: i64,
        #[pgorm(immutable)]
        pub sender_id: UserId,
        pub recipient_id: UserId,
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::company::Entity,
            from = Column::CompanyId,
            to = super::company::Column::Id
        )]
        Company,
    }

    impl ScopeOn<Entity> for Recipient {
        fn condition(&self, table: Name) -> Condition {
            Condition::any()
                .add(Expr::col((table.clone(), Column::SenderId)).eq(self.0))
                .add(Expr::col((table, Column::RecipientId)).eq(self.0))
        }

        fn insert(&self, row: &mut ActiveModel) -> Result<(), ScopeError> {
            match &row.sender_id {
                ActiveValue::NotSet => {
                    row.sender_id = set(self.0);
                    Ok(())
                }
                ActiveValue::Set(sender) | ActiveValue::Unchanged(sender) if *sender == self.0 => {
                    Ok(())
                }
                _ => Err(ScopeError::Refused(
                    "a message is sent by the user writing it".to_owned(),
                )),
            }
        }
    }
}

pub mod pin {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "python_scopes", table_name = "pin")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        pub note_id: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = super::note::Entity,
            from = Column::NoteId,
            to = super::note::Column::Id
        )]
        Note,
    }

    #[derive(Clone, Debug, OneOf)]
    #[pgorm(entity = Entity)]
    pub enum ScopedPinned {
        #[pgorm(column = Column::NoteId)]
        Note(super::note::Entity),
        None,
    }
}

pub mod item {
    use super::CompanyId;
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "python_scopes", table_name = "item")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        #[pgorm(scope)]
        pub company_id: CompanyId,
        pub kind: ScopedEntryKind,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}

    #[derive(Clone, Debug, PartialEq, Eq, Disjoint)]
    #[pgorm(base = Entity, schema_name = "python_scopes")]
    pub enum ScopedEntry {
        Doc(super::doc::Model),
        Link(super::link::Model),
        Blank,
    }
}

pub mod doc {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "python_scopes", table_name = "doc")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

pub mod link {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(schema_name = "python_scopes", table_name = "link")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        pub url: String,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}
