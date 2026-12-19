mod invoice {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "invoice")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(personal = pgorm::tests_cfg::personal::Timed)]
        pub number: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Dated)]
        pub total: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod receipt {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "receipt")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        pub created_at: String,
        #[pgorm(personal = pgorm::tests_cfg::personal::Dated)]
        pub total: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod contract {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "contract")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(retain_from)]
        pub ended_on: Option<String>,
        #[pgorm(retain_from)]
        pub closed_at: Option<DateTimeWithTimeZone>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Timed)]
        pub terms: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {}
