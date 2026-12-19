mod teacher {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "teacher")]
    pub struct Model {
        #[pgorm(primary_key, auto_increment = false)]
        pub id: pgorm::tests_cfg::personal::TeacherId,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod unlinked {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "unlinked")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled)]
        pub body: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod message {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "message")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        pub sender_id: pgorm::tests_cfg::personal::StudentId,
        pub teacher_id: Option<pgorm::tests_cfg::personal::TeacherId>,
        pub sent_at: i64,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled)]
        pub body: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = sent_at)]
        pub subject: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = any(sender_id))]
        pub one: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = all(teacher_id, teacher_id))]
        pub twice: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = via(crate::teacher::Entity))]
        pub unrelated: Option<String>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

mod joint {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "joint")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = pgorm::tests_cfg::personal::Deleted)]
        pub student_id: pgorm::tests_cfg::personal::StudentId,
        pub teacher_id: Option<pgorm::tests_cfg::personal::TeacherId>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Deleted)]
        pub other_teacher_id: Option<pgorm::tests_cfg::personal::TeacherId>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = all(student_id, teacher_id))]
        pub not_nullable: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = all(teacher_id, other_teacher_id))]
        pub not_personal: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Nulled, of = all(other_teacher_id, teacher_id))]
        pub not_nulled: Option<String>,
        #[pgorm(personal = pgorm::tests_cfg::personal::Deleted, of = student_id)]
        pub teacher_two_id: Option<pgorm::tests_cfg::personal::TeacherId>,
    }

    #[derive(Copy, Clone, Debug, Relation)]
    pub enum Relation {}
}

fn main() {}
