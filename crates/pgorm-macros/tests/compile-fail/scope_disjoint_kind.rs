use pgorm::entity::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct CompanyId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct UserId(pub i64);

mod asset {
    use super::{AssetKind, CompanyId};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "asset")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i64,
        #[pgorm(scope)]
        pub company_id: CompanyId,
        pub kind: AssetKind,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod secret_doc {
    use super::{CompanyId, UserId, asset};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, Entity)]
    #[pgorm(table_name = "secret_doc")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: i64,
        #[pgorm(scope)]
        pub company_id: CompanyId,
        #[pgorm(scope)]
        pub owner_id: UserId,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(
            belongs_to = asset::Entity,
            from = Column::Id,
            to = asset::Column::Id
        )]
        Asset,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Disjoint)]
#[pgorm(base = asset::Entity, kind = asset::Column::Kind, enum_name = "asset_kind")]
pub enum Asset {
    Secret(secret_doc::Model),
    Placeholder,
}

fn main() {
    let _ = Asset::find();
    let _ = Asset::find_for(&CompanyId(1));
}
