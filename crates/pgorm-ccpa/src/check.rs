//! Constant-evaluated CCPA consistency checks shared by the derives and
//! [`Ccpa`](crate::Ccpa)'s [`Regime::refusals`](pgorm::personal::Regime::refusals).
//!
//! Because both compile-time derives and run-time inventory checks call the
//! same `const fn` checks, a declaration built as data is refused in the exact
//! same words as a derived one.

use pgorm::personal::Gate;
use pgorm::personal::check::{Refusal, position};

use crate::types::{
    ActivityFacts, BusinessPurpose, CategoryFacts, DeletionException, HoldFacts, PersonalCategory,
    RecipientFacts, RecipientKind, SensitiveKind, SensitiveUse, SignificantDecision, same_str,
};

/// Refuse a recipient missing `kind` or naming an unknown CCPA recipient kind.
// [spec:pgorm:def:ccpa.recipient]
// [spec:pgorm:req:ccpa.checks]
pub const fn recipient_kind<'a>(recipient: &'a str, facts: &RecipientFacts<'a>) -> Refusal<'a> {
    match facts.kind {
        None => Refusal::of(&[
            "the recipient `",
            recipient,
            "` names no CCPA kind: CCPA asks `kind = ServiceProvider`, `Contractor` or \
             `ThirdParty`",
        ]),
        Some(kind) if RecipientKind::from_name(kind).is_none() => Refusal::of(&[
            "the recipient `",
            recipient,
            "` has kind `",
            kind,
            "`, which is no CCPA recipient kind: a kind is `ServiceProvider`, `Contractor` or \
             `ThirdParty`",
        ]),
        Some(_) => Refusal::NONE,
    }
}

/// Refuse an activity with neither a business purpose nor a commercial purpose,
/// or naming an unknown §1798.140 business purpose.
// [spec:pgorm:def:ccpa.activity]
// [spec:pgorm:req:ccpa.checks]
pub const fn purposes<'a>(activity: &'a str, facts: &ActivityFacts<'a>) -> Refusal<'a> {
    if facts.business_purposes.is_empty() && facts.commercial_purposes.is_empty() {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` names no business or commercial purpose: CCPA asks at least one \
             `business_purposes` or `commercial_purposes` entry",
        ]);
    }
    let mut index = 0;
    while index < facts.business_purposes.len() {
        let purpose = facts.business_purposes[index];
        if BusinessPurpose::from_name(purpose).is_none() {
            return Refusal::of(&[
                "the activity `",
                activity,
                "` names business purpose `",
                purpose,
                "`, which is no §1798.140 business purpose: a business purpose is `Auditing`, \
                 `Security`, `Debugging`, `ShortTermTransient`, `PerformingServices`, \
                 `AdvertisingAndMarketing`, `InternalResearch` or `QualityAndSafety`",
            ]);
        }
        index += 1;
    }
    Refusal::NONE
}

/// Refuse an activity that does not state whether it sells personal information.
// [spec:pgorm:def:ccpa.activity]
// [spec:pgorm:req:ccpa.checks]
pub const fn sold<'a>(activity: &'a str, facts: &ActivityFacts<'_>) -> Refusal<'a> {
    if facts.sold.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` does not say whether it sells personal information: CCPA asks `sold = true` or `false`",
    ])
}

/// Refuse an activity that does not state whether it shares personal information
/// for cross-context behavioral advertising.
// [spec:pgorm:def:ccpa.activity]
// [spec:pgorm:req:ccpa.checks]
pub const fn shared<'a>(activity: &'a str, facts: &ActivityFacts<'_>) -> Refusal<'a> {
    if facts.shared.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` does not say whether it shares personal information: CCPA asks `shared = true` or \
         `false`",
    ])
}

/// Refuse an activity that sells or shares personal information behind a gate
/// of `none` (§1798.120).
// [spec:pgorm:req:ccpa.checks]
pub const fn sale_or_sharing_gate<'a>(
    activity: &'a str,
    gate: Gate,
    facts: &ActivityFacts<'_>,
) -> Refusal<'a> {
    let sells = matches!(facts.sold, Some(true));
    let shares = matches!(facts.shared, Some(true));
    if !(sells || shares) || !matches!(gate, Gate::None) {
        return Refusal::NONE;
    }
    let action = match (sells, shares) {
        (true, true) => "sells and shares",
        (true, false) => "sells",
        _ => "shares",
    };
    Refusal::of(&[
        "the activity `",
        activity,
        "` ",
        action,
        " personal information and its gate is `none`: §1798.120 requires a gate of `opt_out` \
         or `opt_in`",
    ])
}

/// Refuse an activity whose `sensitive_use`, when stated, is not `Permitted`,
/// `NotInferring` or `Beyond`.
// [spec:pgorm:def:ccpa.activity]
// [spec:pgorm:req:ccpa.checks]
pub const fn sensitive_use_kind<'a>(activity: &'a str, facts: &ActivityFacts<'a>) -> Refusal<'a> {
    match facts.sensitive_use {
        Some(use_kind) if SensitiveUse::from_name(use_kind).is_none() => Refusal::of(&[
            "the activity `",
            activity,
            "` declares `sensitive_use = ",
            use_kind,
            "`, which is no CCPA sensitive use: `sensitive_use` is `Permitted`, `NotInferring` \
             or `Beyond`",
        ]),
        _ => Refusal::NONE,
    }
}

/// Constant predicate evaluated by [`CcpaActivities`](crate::CcpaActivities) to
/// detect `sensitive_use = Beyond` across declarations.
pub const fn is_sensitive_use_beyond(facts: &ActivityFacts<'_>) -> bool {
    matches!(
        facts.sensitive_use,
        Some(use_kind) if matches!(SensitiveUse::from_name(use_kind), Some(SensitiveUse::Beyond))
    )
}

/// Refuse an activity whose `significant_decisions` contains an unknown kind or
/// does not name each of its core `automated_decisions` entries exactly once.
// [spec:pgorm:def:ccpa.activity]
// [spec:pgorm:req:ccpa.checks]
pub const fn significant_decisions<'a>(
    activity: &'a str,
    automated_decisions: &'a [&'a str],
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    let entries = facts.significant_decisions;
    let mut index = 0;
    while index < entries.len() {
        let (decision, kind) = entries[index];
        if SignificantDecision::from_name(kind).is_none() {
            return Refusal::of(&[
                "the activity `",
                activity,
                "` classifies automated decision `",
                decision,
                "` as `",
                kind,
                "`, which is no CCPA significant-decision kind: use `FinancialOrLending`, \
                 `Housing`, `Education`, `Employment`, `Healthcare` or `NotSignificant`",
            ]);
        }
        if position(automated_decisions, decision).is_none() {
            return Refusal::of(&[
                "the activity `",
                activity,
                "` names `",
                decision,
                "` in `significant_decisions`, which is not in its core `automated_decisions`",
            ]);
        }
        let mut earlier = 0;
        while earlier < index {
            if same_str(entries[earlier].0, decision) {
                return Refusal::of(&[
                    "the activity `",
                    activity,
                    "` names `",
                    decision,
                    "` more than once in `significant_decisions`: each core \
                     `automated_decisions` entry must be named exactly once",
                ]);
            }
            earlier += 1;
        }
        index += 1;
    }

    let mut auto_index = 0;
    while auto_index < automated_decisions.len() {
        let decision = automated_decisions[auto_index];
        let mut found = false;
        let mut entry_index = 0;
        while entry_index < entries.len() {
            if same_str(entries[entry_index].0, decision) {
                found = true;
                break;
            }
            entry_index += 1;
        }
        if !found {
            return Refusal::of(&[
                "the activity `",
                activity,
                "` does not classify its automated decision `",
                decision,
                "` in `significant_decisions`: name each core `automated_decisions` entry \
                 exactly once",
            ]);
        }
        auto_index += 1;
    }

    Refusal::NONE
}

/// Refuse an activity that makes a significant automated decision without
/// `appeal` and with a gate of `none`.
// [spec:pgorm:req:ccpa.checks]
pub const fn significant_decision_gate<'a>(
    activity: &'a str,
    gate: Gate,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    if facts.appeal || !matches!(gate, Gate::None) {
        return Refusal::NONE;
    }
    let mut index = 0;
    while index < facts.significant_decisions.len() {
        let (decision, kind) = facts.significant_decisions[index];
        if matches!(SignificantDecision::from_name(kind), Some(d) if d.is_significant()) {
            return Refusal::of(&[
                "the activity `",
                activity,
                "` makes significant automated decision `",
                decision,
                "` without `appeal` and its gate is `none`: the Agency's regulations require \
                 an `opt_out` or `opt_in` gate or a human-reviewer `appeal`",
            ]);
        }
        index += 1;
    }
    Refusal::NONE
}

/// Refuse a personal category missing `category` or naming an unknown
/// §1798.140(v)(1)(A)–(K) term.
// [spec:pgorm:def:ccpa.category]
// [spec:pgorm:req:ccpa.checks]
pub const fn personal_category<'a>(category: &'a str, facts: &CategoryFacts<'a>) -> Refusal<'a> {
    match facts.category {
        None => Refusal::of(&[
            "the category `",
            category,
            "` names no CCPA category: CCPA asks `category` from §1798.140(v)(1)(A)-(K)",
        ]),
        Some(term) if PersonalCategory::from_name(term).is_none() => Refusal::of(&[
            "the category `",
            category,
            "` names `",
            term,
            "`, which is no §1798.140(v)(1)(A)-(K) category: use `Identifiers`, \
             `CustomerRecords`, `ProtectedClassifications`, `Commercial`, `Biometric`, \
             `InternetActivity`, `Geolocation`, `Sensory`, `Professional`, `Education` or \
             `Inferences`",
        ]),
        Some(_) => Refusal::NONE,
    }
}

/// Refuse a personal category whose `sensitive`, when stated, is not one of the
/// 13 §1798.140(ae) kinds of sensitive personal information.
// [spec:pgorm:def:ccpa.category]
// [spec:pgorm:req:ccpa.checks]
pub const fn sensitive_kind<'a>(category: &'a str, facts: &CategoryFacts<'a>) -> Refusal<'a> {
    match facts.sensitive {
        Some(kind) if SensitiveKind::from_name(kind).is_none() => Refusal::of(&[
            "the category `",
            category,
            "` names sensitive kind `",
            kind,
            "`, which is no §1798.140(ae) sensitive personal information kind",
        ]),
        _ => Refusal::NONE,
    }
}

/// Refuse a sensitive category processed by an activity that does not state
/// `sensitive_use`.
// [spec:pgorm:req:ccpa.checks]
pub const fn sensitive_activity_missing_use<'a>(
    category: &'a str,
    facts: &CategoryFacts<'_>,
    missing_activity: Option<&'a str>,
) -> Refusal<'a> {
    match missing_activity {
        Some(activity) if matches!(facts.sensitive, Some(kind) if SensitiveKind::from_name(kind).is_some()) => {
            Refusal::of(&[
                "the sensitive category `",
                category,
                "` is processed by the activity `",
                activity,
                "`, which does not state `sensitive_use`: CCPA asks `Permitted`, `NotInferring` or \
                 `Beyond`",
            ])
        }
        _ => Refusal::NONE,
    }
}

/// Refuse a sensitive category processed by an activity declaring
/// `sensitive_use = Beyond` under a gate of `none` (§1798.121).
// [spec:pgorm:req:ccpa.checks]
pub const fn sensitive_activity_beyond_ungated<'a>(
    category: &'a str,
    facts: &CategoryFacts<'_>,
    ungated_activity: Option<&'a str>,
) -> Refusal<'a> {
    match ungated_activity {
        Some(activity) if matches!(facts.sensitive, Some(kind) if SensitiveKind::from_name(kind).is_some()) => {
            Refusal::of(&[
                "the sensitive category `",
                category,
                "` is processed by the activity `",
                activity,
                "` with `sensitive_use = Beyond` under a gate of `none`: §1798.121 requires an \
                 `opt_out` or `opt_in` gate to honour the right to limit",
            ])
        }
        _ => Refusal::NONE,
    }
}

/// Refuse a personal category retained until erasure without `retention_criteria`
/// (§1798.100(a)(3)).
// [spec:pgorm:def:ccpa.category]
// [spec:pgorm:req:ccpa.checks]
pub const fn retention_criteria<'a>(
    category: &'a str,
    timed: bool,
    facts: &CategoryFacts<'_>,
) -> Refusal<'a> {
    if timed {
        return Refusal::NONE;
    }
    match facts.retention_criteria {
        Some(criteria) if !criteria.is_empty() => Refusal::NONE,
        _ => Refusal::of(&[
            "the category `",
            category,
            "` is retained until erasure without `retention_criteria`: §1798.100(a)(3) requires \
             stating the criteria used to determine its retention period",
        ]),
    }
}

/// Refuse a hold missing `exception` or naming an unknown §1798.105(d) deletion
/// exception.
// [spec:pgorm:def:ccpa.hold]
// [spec:pgorm:req:ccpa.checks]
pub const fn deletion_exception<'a>(hold: &'a str, facts: &HoldFacts<'a>) -> Refusal<'a> {
    match facts.exception {
        None => Refusal::of(&[
            "the hold `",
            hold,
            "` names no CCPA deletion exception: CCPA asks `exception` from §1798.105(d)(1)-(8)",
        ]),
        Some(exception) if DeletionException::from_name(exception).is_none() => Refusal::of(&[
            "the hold `",
            hold,
            "` rests on `",
            exception,
            "`, which is no §1798.105(d) deletion exception: use `Transaction`, `Security`, \
             `Debugging`, `FreeSpeech`, `CalEcpa`, `Research`, `InternalUses` or \
             `LegalObligation`",
        ]),
        Some(_) => Refusal::NONE,
    }
}
