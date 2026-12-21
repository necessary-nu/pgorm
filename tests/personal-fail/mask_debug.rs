mod personal_model {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "personal_model")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled)]
        pub email: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod classified_model {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "classified_model", no_personal_data)]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(classified = pgorm::tests_cfg::personal::Token)]
        pub token: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {}
