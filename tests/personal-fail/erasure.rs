use pgorm::entity::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Scope)]
pub struct TenantId(pub i64);

mod profile {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "profile")]
    pub struct Model {
        #[pgorm(primary_key, personal = pgorm::tests_cfg::personal::Replaced)]
        pub id: i32,
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled)]
        pub name: String,
        #[pgorm(personal = pgorm::tests_cfg::personal::Replaced)]
        pub age: i32,
        #[pgorm(unique, personal = pgorm::tests_cfg::personal::Replaced)]
        pub handle: String,
        #[pgorm(personal = pgorm::tests_cfg::personal::Pseudonymised)]
        pub badge: i64,
        #[pgorm(identity, personal = pgorm::tests_cfg::personal::Zeroed)]
        pub serial: i64,
        #[pgorm(immutable, personal = pgorm::tests_cfg::personal::Replaced)]
        pub signature: String,
        #[pgorm(scope, personal = pgorm::tests_cfg::personal::Zeroed)]
        pub tenant: crate::TenantId,
        #[pgorm(ignore, personal = pgorm::tests_cfg::personal::Nulled)]
        pub cached: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod enrolment {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "enrolment")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = pgorm::tests_cfg::personal::Zeroed)]
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        #[pgorm(classified = pgorm::tests_cfg::personal::Token)]
        pub teacher_id: pgorm::tests_cfg::personal::TeacherId,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {}
