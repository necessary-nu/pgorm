use pgorm::DatabaseConnection;
use pgorm::personal::{Inventory, SubjectValue};
use pgorm::tests_cfg::scoped::{CompanyId, Member};

fn calls(db: &DatabaseConnection, member: &Inventory<(), Member>, company: &Inventory<(), CompanyId>) {
    let ada = SubjectValue::new("educator", 1_i64);
    drop(member.export(db, &ada));
    drop(company.erase(db, &ada));
    drop(member.export_for(db, &CompanyId(7), &ada));
}

fn main() {
    drop(calls);
}
