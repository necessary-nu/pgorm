use pgorm::{DatabaseConnection, ReadOnlyConnection};
use pgorm::personal::{Inventory, SubjectValue};
use pgorm::tests_cfg::scoped::{CompanyId, Member};

fn choice_calls(
    db: &DatabaseConnection,
    ro: &ReadOnlyConnection,
    plain: &Inventory,
    member: &Inventory<(), Member>,
    company: &Inventory<(), CompanyId>,
) {
    let ada = SubjectValue::new("educator", 1_i64);
    drop(member.opt_out(db, &ada, "newsletter"));
    drop(company.opt_in(db, &ada, "newsletter"));
    drop(member.choice("v1", "ada").opt_out(db, &ada, "newsletter"));
    drop(member.opt_in_for(db, &CompanyId(7), &ada, "newsletter"));
    drop(plain.opt_out(ro, &ada, "newsletter"));
    drop(plain.opt_in(ro, &ada, "newsletter"));
}

fn main() {
    drop(choice_calls);
}
