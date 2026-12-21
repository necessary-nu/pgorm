use pgorm::personal::{Inventory, SubjectValue};
use pgorm::tests_cfg::scoped::{CompanyId, Member};
use pgorm::{DatabaseConnection, ReadOnlyConnection};

fn restriction_calls(
    db: &DatabaseConnection,
    ro: &ReadOnlyConnection,
    plain: &Inventory,
    member: &Inventory<(), Member>,
    company: &Inventory<(), CompanyId>,
) {
    let ada = SubjectValue::new("educator", 1_i64);
    drop(member.restrict(db, &ada));
    drop(company.unrestrict(db, &ada));
    drop(member.choice("v1", "ada").restrict(db, &ada));
    drop(member.unrestrict_for(db, &CompanyId(7), &ada));
    drop(plain.restrict(ro, &ada));
    drop(plain.unrestrict(ro, &ada));
}

fn main() {
    drop(restriction_calls);
}
