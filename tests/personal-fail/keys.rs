use pgorm::personal::*;

#[derive(Activity)]
pub struct Unpurposed;

#[derive(Activity)]
#[pgorm(purposes = ["teaching"], automated_decisions = [])]
pub struct Ungated;

#[derive(Activity)]
#[pgorm(purposes = ["teaching"], gate = none)]
pub struct Undecided;

#[derive(Activity)]
#[pgorm(purposes = ["teaching"], gate = sometimes, automated_decisions = [])]
pub struct Sometimes;

#[derive(Recipient)]
#[pgorm(countries = ["AU"])]
pub struct Kindless;

#[derive(Recipient)]
#[pgorm(kind = Processor)]
pub struct Nowhere;

#[derive(PersonalData)]
#[pgorm(retain = until_erasure, erase = null)]
pub struct Unprocessed;

#[derive(PersonalData)]
#[pgorm(activity = Unpurposed, erase = null)]
pub struct Unretained;

#[derive(PersonalData)]
#[pgorm(activity = Unpurposed, retain = until_erasure)]
pub struct Unerased;

#[derive(PersonalData)]
#[pgorm(activity = Unpurposed, retain = until_deleted, erase = null)]
pub struct UntilDeleted;

#[derive(ClassifiedData)]
#[pgorm(retain = until_erasure, erase = null)]
pub struct UntilErasure;

#[derive(PersonalData)]
#[pgorm(activity = Unpurposed, retain = until_erasure, erase = null, level = Restricted)]
pub struct BareLevel;

#[derive(ClassifiedData)]
#[pgorm(retain = until_deleted, erase = null, activity = Unpurposed)]
pub struct ClassifiedActivity;

mod twice {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "twice")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = Body, classified = Token)]
        pub body: String,
    }
}

mod classified_of {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "classified_of")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(classified = Token, of = id)]
        pub token: String,
    }
}

mod plain_of {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "plain_of")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(of = id)]
        pub note: String,
    }
}

mod via_in_all {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "via_in_all")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = Body, of = all(id, via(super::twice::Entity)))]
        pub note: String,
    }
}

mod quoted_of {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "quoted_of")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal = Body, of = "id")]
        pub note: String,
    }
}

mod plain_label {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "plain_label")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(personal_label = "Note")]
        pub note: String,
    }
}

mod ignored_clock {
    use pgorm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Entity)]
    #[pgorm(table_name = "ignored_clock")]
    pub struct Model {
        #[pgorm(primary_key)]
        pub id: i32,
        #[pgorm(ignore, retain_from)]
        pub ended_at: Option<Date>,
    }
}

fn main() {}
