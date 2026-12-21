//! Compile-fail snapshots for `pgorm-gdpr`'s derives and cross-declaration
//! constant checks.

use pgorm::personal::{Declaration, HoldDef, Regime};
use pgorm_gdpr::Gdpr;

fn snapshot_messages() -> String {
    let mut text = String::new();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/gdpr-fail");
    for entry in std::fs::read_dir(dir).expect("gdpr-fail directory") {
        let path = entry.expect("snapshot entry").path();
        if path.extension().is_some_and(|ext| ext == "stderr") {
            text.push_str(&std::fs::read_to_string(&path).expect("read snapshot"));
        }
    }
    text
}

// [spec:pgorm:def:gdpr.regime/test]
// [spec:pgorm:req:gdpr.checks/test]
#[test]
fn gdpr_compile_fail() -> Result<(), String> {
    struct Compiled {
        snapshots: String,
        runtime_hold_refusal: Vec<String>,
    }
    fn compiled() -> Compiled {
        trybuild::TestCases::new().compile_fail("tests/gdpr-fail/*.rs");
        let hold = HoldDef::new("hold_without_ground");
        Compiled {
            snapshots: snapshot_messages(),
            runtime_hold_refusal: Gdpr::refusals(Declaration::Hold(&hold), "{}"),
        }
    }
    fn verify(
        Compiled {
            snapshots,
            runtime_hold_refusal,
        }: Compiled,
    ) -> Result<(), String> {
        for expected in [
            "`UkFraudSignal` declares no facts of the regime `pgorm_gdpr::Gdpr`",
            "`UkFraud` declares no facts of the regime `pgorm_gdpr::Gdpr`",
            "`UkHosting` declares no facts of the regime `pgorm_gdpr::Gdpr`",
            "`EuHosting` declares no facts of the regime `pgorm_gdpr::UkGdpr`",
            "Art. 22(4) allows automated decisions on special categories only under",
            "which is point (ea) of the UK GDPR's Art. 6(1)",
            "a third country outside the European Economic Area",
            "a third country outside the United Kingdom",
        ] {
            if !snapshots.contains(expected) {
                return Err(format!("no snapshot holds `{expected}`"));
            }
        }
        if runtime_hold_refusal.len() != 1 {
            return Err(format!(
                "expected 1 hold refusal, got {runtime_hold_refusal:?}"
            ));
        }
        if !snapshots.contains(&runtime_hold_refusal[0]) {
            return Err(format!(
                "runtime refusal `{}` not in snapshots",
                runtime_hold_refusal[0]
            ));
        }
        Ok(())
    }
    verify(compiled())
}
