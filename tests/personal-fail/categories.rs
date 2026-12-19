mod note {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "note")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(personal = pgorm::tests_cfg::personal::NotACategory)]
        pub body: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Token)]
        pub token: Option<String>,
        #[pgorm(classified = pgorm::tests_cfg::personal::Nulled)]
        pub secret: Option<String>,
        #[pgorm(classified = pgorm::tests_cfg::personal::NotACategory)]
        pub hash: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {}
