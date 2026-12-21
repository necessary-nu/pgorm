use pgorm::{ConnectionMut, DatabaseConnection};
use pgorm::personal::{Disclosure, Inventory, SubjectValue};
use pgorm::tests_cfg::scoped::{CompanyId, Member};

fn calls(
    db: &DatabaseConnection,
    plain: &Inventory,
    member: &Inventory<(), Member>,
    company: &Inventory<(), CompanyId>,
    disclosure: &Disclosure,
) {
    let ada = SubjectValue::new("educator", 1_i64);
    drop(member.disclose(db, &ada, disclosure));
    drop(company.recipients(db, &ada));
    drop(member.disclose_for(db, &CompanyId(7), &ada, disclosure));
    drop(member.recipients_for(db, &CompanyId(7), &ada));
    drop(plain.disclose(&db.read_only(), &ada, disclosure));
}

fn main() {
    drop(calls);
}
