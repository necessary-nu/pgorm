mod login {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "login", no_personal_data)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(classified = pgorm::tests_cfg::personal::Token)]
        pub token: String,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled)]
        pub address: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {}
