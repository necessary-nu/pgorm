use pgorm::entity::prelude::*;
use pgorm::Connection;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct CompanyId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct UserId(pub i64);

mod note {
    use super::{CompanyId, UserId};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "note")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i64,
        #[pgorm(scope)]
        pub company_id: CompanyId,
        #[pgorm(scope)]
        pub author_id: UserId,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod post {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "post")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod bookmark {
    use super::{note, post};
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "bookmark")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i64,
        pub post_id: Option<i64>,
        pub note_id: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {
        #[pgorm(belongs_to = post::Entity, from = Column::PostId, to = post::Column::Id)]
        Post,
        #[pgorm(belongs_to = note::Entity, from = Column::NoteId, to = note::Column::Id)]
        Note,
    }
}

#[derive(Clone, Copy, Debug, OneOf)]
#[pgorm(entity = bookmark::Entity)]
pub enum Bookmarked {
    #[pgorm(column = bookmark::Column::PostId)]
    Post(post::Entity),
    #[pgorm(column = bookmark::Column::NoteId)]
    Note(note::Entity),
}

async fn check<C: Connection>(models: &[bookmark::Model], db: &C) {
    let _ = Bookmarked::load(models, db).await;
    let _ = Bookmarked::load_for(&CompanyId(1), models, db).await;
}

fn main() {}
