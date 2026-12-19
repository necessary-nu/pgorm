//! Declarations of personal and classified data, each of which compiles,
//! which the personal-data compile-fail fixtures' models name.

use crate as pgorm;
use crate::ValueType;
use crate::personal::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
#[pgorm(subject(name = "student"))]
pub struct StudentId(pub i64);

impl From<i64> for StudentId {
    fn from(id: i64) -> Self {
        Self(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueType, Subject)]
#[pgorm(subject(name = "teacher"))]
pub struct TeacherId(pub i64);

#[derive(Debug, Activity)]
#[pgorm(purposes = ["teaching"], gate = none, automated_decisions = [])]
pub struct Teaching;

#[derive(Debug, Hold)]
pub struct TaxRecords;

#[derive(Clone, Copy, Debug, Classification)]
pub enum Level {
    Public,
    Restricted,
}

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain = until_erasure, erase = null)]
pub struct Nulled;

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain = until_erasure, erase = delete_row)]
pub struct Deleted;

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain = until_erasure, erase = replace("[erased]"))]
pub struct Replaced;

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain = until_erasure, erase = replace(0i64))]
pub struct Zeroed;

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain = until_erasure, erase = pseudonymise)]
pub struct Pseudonymised;

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain(for = years(6)), erase = null, hold = TaxRecords)]
pub struct Timed;

#[derive(Debug, PersonalData)]
#[pgorm(activity = Teaching, retain(for = years(6), from = created_at), erase = null)]
pub struct Dated;

#[derive(Debug, ClassifiedData)]
#[pgorm(retain = until_deleted, erase = delete_row, level = Level::Restricted)]
pub struct Token;

#[derive(Debug)]
pub struct NotACategory;
