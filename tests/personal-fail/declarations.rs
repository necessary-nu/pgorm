use pgorm::ValueType;
use pgorm::personal::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
#[pgorm(subject(name = "a_subject_whose_name_runs_past_the_fifty_two_bytes_pgorm_takes"))]
pub struct LongId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
#[pgorm(subject(name = "Student", layer = ""))]
pub struct StudentId(pub i64);

#[derive(Recipient)]
#[pgorm(kind = Processor, countries = ["AU", "ZZ"])]
pub struct Hosting;

#[derive(Recipient)]
#[pgorm(name = "Mailer", kind = ThirdParty, countries = [])]
pub struct Mailer;

#[derive(Activity)]
#[pgorm(purposes = [], gate = opt_out, automated_decisions = [])]
pub struct Profiling;

#[derive(Hold)]
#[pgorm(name = "tax-records")]
pub struct TaxRecords;

#[derive(Clone, Copy, Debug, Classification)]
#[pgorm(name = "Sensitivity")]
pub enum Level {
    #[pgorm(name = "public data")]
    Public,
    Restricted,
}

pub enum NotAScheme {
    High,
}

#[derive(PersonalData)]
#[pgorm(activity = Profiling, retain = until_erasure, erase = null, hold = TaxRecords)]
pub struct Untimed;

#[derive(PersonalData)]
#[pgorm(activity = Profiling, retain(for = years(0), from = created_at), erase = null)]
pub struct Instant;

#[derive(PersonalData)]
#[pgorm(activity = Profiling, retain = until_erasure, erase = null, level = NotAScheme::High)]
pub struct Unlevelled;

#[derive(PersonalData)]
#[pgorm(activity = (), retain = until_erasure, erase = null)]
pub struct Unprocessed;

#[derive(ClassifiedData)]
#[pgorm(name = "card number", retain = until_deleted, erase = null, level = Level::Secret)]
pub struct CardNumber;

fn main() {
    let _ = (NotAScheme::High, Level::Public, Level::Restricted);
}
