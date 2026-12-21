//! Constant-evaluated checks for the Australian Privacy Principles regime.
//!
//! Every check here is a `const fn` returning [`Refusal`]: the derives in
//! `pgorm-app-derive` evaluate them at compile time, and [`Apps`](crate::Apps)'s
//! [`Regime::refusals`](pgorm::personal::Regime::refusals) evaluates the same
//! functions when an inventory is built from runtime declarations, so every
//! refusal is worded identically in both paths.

use pgorm::personal::Gate;
use pgorm::personal::check::{Refusal, position};

use crate::{ActivityFacts, CategoryCheckFacts, HoldFacts, Purpose};

/// Australia's ISO 3166-1 alpha-2 country code.
pub const AUSTRALIA: &str = "AU";

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Whether `text` is empty or contains only ASCII whitespace.
pub(crate) const fn is_blank(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_whitespace() {
            return false;
        }
        index += 1;
    }
    true
}

/// Refuse an activity naming no APP 6 `purpose`.
// [spec:pgorm:req:app.checks]
pub const fn purpose<'a>(activity: &'a str, facts: &ActivityFacts) -> Refusal<'a> {
    if facts.purpose.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` names no `purpose`: APP 6 asks `purpose = Primary`, `Consent`, `Expected(Related)`, \
         `Expected(DirectlyRelated)`, `AuthorisedByLaw`, `PermittedGeneralSituation`, \
         `PermittedHealthSituation` or `Enforcement`",
    ])
}

/// Refuse an activity not stating whether it is `direct_marketing`.
// [spec:pgorm:req:app.checks]
pub const fn direct_marketing<'a>(activity: &'a str, facts: &ActivityFacts) -> Refusal<'a> {
    if facts.direct_marketing.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` does not say whether it is `direct_marketing`: APP 7 asks `direct_marketing = true` \
         or `false`",
    ])
}

/// Refuse an activity whose `purpose` is `Consent` (APP 6.1(a)) and whose gate
/// is not `opt_in`.
// [spec:pgorm:req:app.checks]
pub const fn consent_gate<'a>(activity: &'a str, gate: Gate, facts: &ActivityFacts) -> Refusal<'a> {
    if !matches!(facts.purpose, Some(Purpose::Consent)) || matches!(gate, Gate::OptIn) {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` rests on `purpose = Consent` under APP 6.1(a) and its gate is not `opt_in`: the \
         consent is what the gate records",
    ])
}

/// Refuse a `direct_marketing` activity whose gate is `none` (APP 7).
// [spec:pgorm:req:app.checks]
pub const fn direct_marketing_gate<'a>(
    activity: &'a str,
    gate: Gate,
    facts: &ActivityFacts,
) -> Refusal<'a> {
    if !matches!(facts.direct_marketing, Some(true)) || !matches!(gate, Gate::None) {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` is `direct_marketing` under APP 7 and its gate is `none`: APP 7 lets an individual \
         ask not to receive direct marketing, so its gate must be `opt_out` or `opt_in`",
    ])
}

/// Refuse one `overseas` entry at `index` on a recipient: naming `"AU"`,
/// naming a country not in `countries`, or listing a country more than once.
// [spec:pgorm:req:app.checks]
pub const fn overseas_entry<'a>(
    recipient: &'a str,
    countries: &[&'a str],
    overseas: &[&'a str],
    index: usize,
) -> Refusal<'a> {
    if index >= overseas.len() {
        return Refusal::NONE;
    }
    let code = overseas[index];
    if same(code, AUSTRALIA) {
        return Refusal::of(&[
            "the recipient `",
            recipient,
            "` names `AU` in `overseas`: APP 8 applies only to overseas recipients, not Australia",
        ]);
    }
    if position(countries, code).is_none() {
        return Refusal::of(&[
            "the recipient `",
            recipient,
            "` names `",
            code,
            "` in `overseas`, which its `countries` does not list",
        ]);
    }
    let mut earlier = 0;
    while earlier < index {
        if same(overseas[earlier], code) {
            return Refusal::of(&[
                "the recipient `",
                recipient,
                "` lists `",
                code,
                "` in `overseas` more than once",
            ]);
        }
        earlier += 1;
    }
    Refusal::NONE
}

/// Refuse a single country code of a recipient that is outside Australia and
/// has no APP 8 ground in `overseas`.
// [spec:pgorm:req:app.checks]
pub const fn overseas_country_covered<'a>(
    recipient: &'a str,
    code: &'a str,
    overseas: &[&'a str],
) -> Refusal<'a> {
    if same(code, AUSTRALIA) || position(overseas, code).is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the recipient `",
        recipient,
        "` discloses to `",
        code,
        "`, outside Australia, with no APP 8 ground in `overseas`",
    ])
}

/// Refuse a recipient with any country outside Australia missing from
/// `overseas`.
// [spec:pgorm:req:app.checks]
pub const fn overseas_missing<'a>(
    recipient: &'a str,
    countries: &[&'a str],
    overseas: &[&'a str],
) -> Refusal<'a> {
    let mut index = 0;
    while index < countries.len() {
        let refusal = overseas_country_covered(recipient, countries[index], overseas);
        if refusal.is_refused() {
            return refusal;
        }
        index += 1;
    }
    Refusal::NONE
}

/// Refuse a sensitive category without `sensitive_collection`, a non-sensitive
/// category carrying `sensitive_collection`, or an empty `Exception("")`.
// [spec:pgorm:req:app.checks]
pub const fn sensitive_collection<'a>(
    category: &'a str,
    facts: &CategoryCheckFacts,
) -> Refusal<'a> {
    let sensitive = facts.sensitive.is_some();
    if sensitive && !facts.has_sensitive_collection {
        return Refusal::of(&[
            "the sensitive category `",
            category,
            "` names no `sensitive_collection`: APP 3.3 and 3.4 ask `sensitive_collection = \
             Consent` or `Exception(\"..\")`",
        ]);
    }
    if !sensitive && facts.has_sensitive_collection {
        return Refusal::of(&[
            "the category `",
            category,
            "` names `sensitive_collection` without a `sensitive` kind: APP 3.3 and 3.4 apply \
             only to sensitive information",
        ]);
    }
    if facts.empty_sensitive_exception {
        return Refusal::of(&[
            "the sensitive category `",
            category,
            "` names an empty `sensitive_collection` exception: `Exception(\"..\")` must name the \
             APP 3.4 exception",
        ]);
    }
    Refusal::NONE
}

/// Refuse a category whose source is a third party without `collected_from`
/// (APP 3.6).
// [spec:pgorm:req:app.checks]
pub const fn collected_from<'a>(
    category: &'a str,
    third_party_source: bool,
    facts: &CategoryCheckFacts,
) -> Refusal<'a> {
    if !third_party_source || facts.collected_from.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the category `",
        category,
        "` is collected from a third party and names no `collected_from`: APP 3.6 asks \
         `collected_from = Consent`, `AuthorisedByLaw` or `Impracticable`",
    ])
}

const fn sensitive_activity_refusal<'a>(
    category: &'a str,
    sensitive: bool,
    activity: Option<&'a str>,
    role: &'a str,
    reason: &'a str,
) -> Refusal<'a> {
    if !sensitive {
        return Refusal::NONE;
    }
    let Some(activity) = activity else {
        return Refusal::NONE;
    };
    Refusal::of(&[
        "the sensitive category `",
        category,
        "` is processed by the ",
        role,
        " `",
        activity,
        "`, ",
        reason,
    ])
}

/// Refuse a sensitive category processed by an activity resting on
/// `Expected(Related)` (APP 6.2(a) requires `Expected(DirectlyRelated)`).
// [spec:pgorm:req:app.checks]
pub const fn sensitive_expected_related<'a>(
    category: &'a str,
    facts: &CategoryCheckFacts,
    expected_related: Option<&'a str>,
) -> Refusal<'a> {
    sensitive_activity_refusal(
        category,
        facts.sensitive.is_some(),
        expected_related,
        "activity",
        "which rests on `Expected(Related)`: APP 6.2(a) requires a secondary purpose for \
         sensitive information to be `Expected(DirectlyRelated)`",
    )
}

/// Refuse a sensitive category processed by a `direct_marketing` activity
/// whose gate is not `opt_in` (APP 7.4).
// [spec:pgorm:req:app.checks]
pub const fn sensitive_direct_marketing<'a>(
    category: &'a str,
    facts: &CategoryCheckFacts,
    unconsented_direct_marketing: Option<&'a str>,
) -> Refusal<'a> {
    sensitive_activity_refusal(
        category,
        facts.sensitive.is_some(),
        unconsented_direct_marketing,
        "`direct_marketing` activity",
        "whose gate is not `opt_in`: APP 7.4 allows sensitive information to be used for \
         direct marketing only with the individual's consent",
    )
}

/// Refuse a hold naming no APP 11.2 `reason`.
// [spec:pgorm:req:app.checks]
pub const fn hold_reason<'a>(hold: &'a str, facts: &HoldFacts) -> Refusal<'a> {
    if facts.reason.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the hold `",
        hold,
        "` names no `reason`: APP 11.2 asks `reason = RequiredByLaw` or `CommonwealthRecord`",
    ])
}
