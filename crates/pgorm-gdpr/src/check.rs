//! Constant-evaluated checks shared between the compile-time derives and
//! runtime [`Regime::refusals`](pgorm::personal::Regime::refusals), so a
//! declaration is refused in the same words at either time.

use pgorm::personal::check::{Refusal, position};
use pgorm::personal::{Gate, WhenRestricted};

use crate::facts::{ActivityFacts, CategoryFacts, Ground, HoldFacts, RecipientFacts};

/// ISO 3166-1 alpha-2 codes of the 30 European Economic Area states (the 27 EU
/// member states plus Iceland, Liechtenstein and Norway), in alphabetical
/// order.
///
/// Under [`Gdpr`](crate::Gdpr), any country outside this list is a third
/// country requiring a Chapter V transfer safeguard.
// [spec:pgorm:def:gdpr.recipient]
pub const EEA_COUNTRIES: [&str; 30] = [
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GR", "HR", "HU", "IE", "IS",
    "IT", "LI", "LT", "LU", "LV", "MT", "NL", "NO", "PL", "PT", "RO", "SE", "SI", "SK",
];

/// ISO 3166-1 alpha-2 code of the United Kingdom.
///
/// Under [`UkGdpr`](crate::UkGdpr), any country other than `"GB"` is a third
/// country requiring a Chapter V transfer safeguard.
// [spec:pgorm:def:gdpr.recipient]
pub const UK_COUNTRY: &str = "GB";

/// Which of the two regimes a check evaluates under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegimeKind {
    /// Regulation (EU) 2016/679 (`gdpr`).
    Gdpr,
    /// UK GDPR as amended including DUAA 2025 (`uk_gdpr`).
    UkGdpr,
}

const GDPR_SAFEGUARDS: [&str; 7] = [
    "Adequacy",
    "BindingCorporateRules",
    "StandardClauses",
    "CodeOfConduct",
    "Certification",
    "AuthorisedClauses",
    "Derogation",
];

const UK_GDPR_SAFEGUARDS: [&str; 5] = [
    "Adequacy",
    "BindingCorporateRules",
    "Idta",
    "Addendum",
    "Derogation",
];

const GDPR_BASES: [&str; 6] = [
    "Consent",
    "Contract",
    "LegalObligation",
    "VitalInterests",
    "PublicTask",
    "LegitimateInterests",
];

const UK_GDPR_BASES: [&str; 7] = [
    "Consent",
    "Contract",
    "LegalObligation",
    "VitalInterests",
    "PublicTask",
    "LegitimateInterests",
    "RecognisedLegitimateInterest",
];

const SPECIAL_CONDITIONS: [&str; 10] = [
    "ExplicitConsent",
    "Employment",
    "VitalInterests",
    "NotForProfit",
    "MadePublic",
    "LegalClaims",
    "SubstantialPublicInterest",
    "HealthOrSocialCare",
    "PublicHealth",
    "ArchivingOrResearch",
];

const SPECIAL_CATEGORIES: [&str; 8] = [
    "RacialOrEthnicOrigin",
    "PoliticalOpinions",
    "ReligiousOrPhilosophicalBeliefs",
    "TradeUnionMembership",
    "Genetic",
    "Biometric",
    "Health",
    "SexLifeOrOrientation",
];

const RESTRICTED_GROUNDS: [&str; 4] = ["Consent", "LegalClaims", "OthersRights", "PublicInterest"];

const HOLD_GROUNDS: [&str; 5] = [
    "Expression",
    "LegalObligation",
    "PublicHealth",
    "ArchivingOrResearch",
    "LegalClaims",
];

const fn eq_str(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether `code` is counted as a third country under `regime`.
// [spec:pgorm:def:gdpr.recipient]
pub const fn is_third_country(regime: RegimeKind, code: &str) -> bool {
    match regime {
        RegimeKind::Gdpr => position(&EEA_COUNTRIES, code).is_none(),
        RegimeKind::UkGdpr => !eq_str(code, UK_COUNTRY),
    }
}

/// Whether `safeguard` is a valid Chapter V safeguard under `regime`.
// [spec:pgorm:def:gdpr.recipient]
pub const fn is_safeguard(regime: RegimeKind, safeguard: &str) -> bool {
    match regime {
        RegimeKind::Gdpr => position(&GDPR_SAFEGUARDS, safeguard).is_some(),
        RegimeKind::UkGdpr => position(&UK_GDPR_SAFEGUARDS, safeguard).is_some(),
    }
}

/// Whether an Art. 9(2) condition is allowed for automated decision-making under
/// Art. 22(4): `ExplicitConsent` (point (a)) or `SubstantialPublicInterest`
/// (point (g)).
// [spec:pgorm:req:gdpr.checks]
pub const fn allows_automated_special(condition: &str) -> bool {
    eq_str(condition, "ExplicitConsent") || eq_str(condition, "SubstantialPublicInterest")
}

/// Whether an activity's lawful basis is `Consent` or `Contract` (Art. 6(1)(a)
/// or (b)), the bases supporting Art. 20(1) portability.
// [spec:pgorm:req:gdpr.portable]
pub const fn is_portable_basis(basis: &str) -> bool {
    eq_str(basis, "Consent") || eq_str(basis, "Contract")
}

/// Check a recipient's transfers and international-organisation safeguard
/// against its core `countries` under `regime`.
// [spec:pgorm:def:gdpr.recipient]
// [spec:pgorm:req:gdpr.checks]
pub const fn recipient<'a>(
    regime: RegimeKind,
    name: &'a str,
    countries: &'a [&'a str],
    facts: &RecipientFacts<'a>,
) -> Refusal<'a> {
    let mut i = 0;
    while i < facts.transfers.len() {
        let transfer = facts.transfers[i];
        if position(countries, transfer.country).is_none() {
            return Refusal::of(&[
                "the recipient `",
                name,
                "` declares a transfer to `",
                transfer.country,
                "`, which its `countries` does not list",
            ]);
        }
        let mut j = 0;
        while j < i {
            if eq_str(facts.transfers[j].country, transfer.country) {
                return Refusal::of(&[
                    "the recipient `",
                    name,
                    "` declares more than one transfer to `",
                    transfer.country,
                    "`",
                ]);
            }
            j += 1;
        }
        if !is_third_country(regime, transfer.country) {
            return match regime {
                RegimeKind::Gdpr => Refusal::of(&[
                    "the recipient `",
                    name,
                    "` declares a transfer to `",
                    transfer.country,
                    "`, which is in the European Economic Area and not a third country under the \
                     GDPR",
                ]),
                RegimeKind::UkGdpr => Refusal::of(&[
                    "the recipient `",
                    name,
                    "` declares a transfer to `",
                    transfer.country,
                    "`, which is the United Kingdom and not a third country under the UK GDPR",
                ]),
            };
        }
        if !is_safeguard(regime, transfer.safeguard) {
            return match regime {
                RegimeKind::Gdpr => Refusal::of(&[
                    "the recipient `",
                    name,
                    "`'s transfer to `",
                    transfer.country,
                    "` names `",
                    transfer.safeguard,
                    "`, which is no Chapter V safeguard of the GDPR: use `Adequacy`, \
                     `BindingCorporateRules`, `StandardClauses`, `CodeOfConduct`, \
                     `Certification`, `AuthorisedClauses` or `Derogation`",
                ]),
                RegimeKind::UkGdpr => Refusal::of(&[
                    "the recipient `",
                    name,
                    "`'s transfer to `",
                    transfer.country,
                    "` names `",
                    transfer.safeguard,
                    "`, which is no Chapter V safeguard of the UK GDPR: use `Adequacy`, \
                     `BindingCorporateRules`, `Idta`, `Addendum` or `Derogation`",
                ]),
            };
        }
        i += 1;
    }

    let mut c = 0;
    while c < countries.len() {
        let country = countries[c];
        if is_third_country(regime, country) {
            let mut found = false;
            let mut t = 0;
            while t < facts.transfers.len() {
                if eq_str(facts.transfers[t].country, country) {
                    found = true;
                    break;
                }
                t += 1;
            }
            if !found {
                return match regime {
                    RegimeKind::Gdpr => Refusal::of(&[
                        "the recipient `",
                        name,
                        "` holds data in `",
                        country,
                        "`, a third country outside the European Economic Area, with no transfer \
                         safeguard: add `(\"",
                        country,
                        "\", <safeguard>)` to `transfers`",
                    ]),
                    RegimeKind::UkGdpr => Refusal::of(&[
                        "the recipient `",
                        name,
                        "` holds data in `",
                        country,
                        "`, a third country outside the United Kingdom, with no transfer \
                         safeguard: add `(\"",
                        country,
                        "\", <safeguard>)` to `transfers`",
                    ]),
                };
            }
        }
        c += 1;
    }

    if let Some(safeguard) = facts.organisation
        && !is_safeguard(regime, safeguard)
    {
        return match regime {
            RegimeKind::Gdpr => Refusal::of(&[
                "the recipient `",
                name,
                "`'s `organisation` names `",
                safeguard,
                "`, which is no Chapter V safeguard of the GDPR: use `Adequacy`, \
                 `BindingCorporateRules`, `StandardClauses`, `CodeOfConduct`, `Certification`, \
                 `AuthorisedClauses` or `Derogation`",
            ]),
            RegimeKind::UkGdpr => Refusal::of(&[
                "the recipient `",
                name,
                "`'s `organisation` names `",
                safeguard,
                "`, which is no Chapter V safeguard of the UK GDPR: use `Adequacy`, \
                 `BindingCorporateRules`, `Idta`, `Addendum` or `Derogation`",
            ]),
        };
    }

    Refusal::NONE
}

/// Check an activity's Art. 6(1) `basis` under `regime`.
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_basis<'a>(
    regime: RegimeKind,
    activity: &'a str,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    match facts.basis {
        None => match regime {
            RegimeKind::Gdpr => Refusal::of(&[
                "the activity `",
                activity,
                "` names no lawful basis: the GDPR requires `basis` (Art. 6(1)), one of \
                 `Consent`, `Contract`, `LegalObligation`, `VitalInterests`, `PublicTask` or \
                 `LegitimateInterests`",
            ]),
            RegimeKind::UkGdpr => Refusal::of(&[
                "the activity `",
                activity,
                "` names no lawful basis: the UK GDPR requires `basis` (Art. 6(1)), one of \
                 `Consent`, `Contract`, `LegalObligation`, `VitalInterests`, `PublicTask`, \
                 `LegitimateInterests` or `RecognisedLegitimateInterest`",
            ]),
        },
        Some(basis) => match regime {
            RegimeKind::Gdpr => {
                if position(&GDPR_BASES, basis).is_some() {
                    Refusal::NONE
                } else if eq_str(basis, "RecognisedLegitimateInterest") {
                    Refusal::of(&[
                        "the activity `",
                        activity,
                        "` rests on `RecognisedLegitimateInterest`, which is point (ea) of the \
                         UK GDPR's Art. 6(1) and not a lawful basis of the GDPR: write it under \
                         `#[uk_gdpr(..)]`",
                    ])
                } else {
                    Refusal::of(&[
                        "the activity `",
                        activity,
                        "` rests on `",
                        basis,
                        "`, which is no lawful basis of the GDPR (Art. 6(1)): use `Consent`, \
                         `Contract`, `LegalObligation`, `VitalInterests`, `PublicTask` or \
                         `LegitimateInterests`",
                    ])
                }
            }
            RegimeKind::UkGdpr => {
                if position(&UK_GDPR_BASES, basis).is_some() {
                    Refusal::NONE
                } else {
                    Refusal::of(&[
                        "the activity `",
                        activity,
                        "` rests on `",
                        basis,
                        "`, which is no lawful basis of the UK GDPR (Art. 6(1)): use `Consent`, \
                         `Contract`, `LegalObligation`, `VitalInterests`, `PublicTask`, \
                         `LegitimateInterests` or `RecognisedLegitimateInterest`",
                    ])
                }
            }
        },
    }
}

/// Check that an activity declares `direct_marketing`.
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_direct_marketing<'a>(
    activity: &'a str,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    if facts.direct_marketing.is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` does not say whether it is direct marketing: require `direct_marketing = true` or \
         `false` (Art. 21(2))",
    ])
}

/// Refuse an activity resting on `Consent` behind a gate other than `opt_in`
/// (Art. 7(3)).
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_consent_gate<'a>(
    activity: &'a str,
    gate: Gate,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    if matches!(facts.basis, Some(b) if eq_str(b, "Consent")) && !matches!(gate, Gate::OptIn) {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` rests on `Consent` (Art. 6(1)(a)) and its gate is not `opt_in`: the gate records \
             consent and stops processing on withdrawal (Art. 7(3))",
        ]);
    }
    Refusal::NONE
}

/// Refuse a `direct_marketing = true` activity whose gate is `none` (Art. 21(3)).
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_direct_marketing_gate<'a>(
    activity: &'a str,
    gate: Gate,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    if matches!(facts.direct_marketing, Some(true)) && matches!(gate, Gate::None) {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` processes data for direct marketing and its gate is `none`: a subject's objection \
             must end it (Art. 21(3)), so its gate must be `opt_out` or `opt_in`",
        ]);
    }
    Refusal::NONE
}

/// Check an activity's Art. 9(2) `special` condition and its gate when
/// `ExplicitConsent`.
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_special<'a>(
    activity: &'a str,
    gate: Gate,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    let Some(special) = facts.special else {
        return Refusal::NONE;
    };
    if position(&SPECIAL_CONDITIONS, special).is_none() {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` names `",
            special,
            "`, which is no Art. 9(2) condition: use `ExplicitConsent`, `Employment`, \
             `VitalInterests`, `NotForProfit`, `MadePublic`, `LegalClaims`, \
             `SubstantialPublicInterest`, `HealthOrSocialCare`, `PublicHealth` or \
             `ArchivingOrResearch`",
        ]);
    }
    if eq_str(special, "ExplicitConsent") && !matches!(gate, Gate::OptIn) {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` relies on `ExplicitConsent` (Art. 9(2)(a)) and its gate is not `opt_in`: the gate \
             records consent and stops processing on withdrawal (Art. 7(3))",
        ]);
    }
    Refusal::NONE
}

/// Check an activity's Art. 10 `criminal` authority.
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_criminal<'a>(activity: &'a str, facts: &ActivityFacts<'a>) -> Refusal<'a> {
    let Some(Ground { kind, law }) = facts.criminal else {
        return Refusal::NONE;
    };
    if eq_str(kind, "OfficialAuthority") {
        if law.is_some() {
            return Refusal::of(&[
                "the activity `",
                activity,
                "`'s Art. 10 authority `OfficialAuthority` takes no law",
            ]);
        }
        return Refusal::NONE;
    }
    if eq_str(kind, "AuthorisedByLaw") {
        return match law {
            Some(name) if !name.is_empty() => Refusal::NONE,
            _ => Refusal::of(&[
                "the activity `",
                activity,
                "`'s Art. 10 authority `AuthorisedByLaw` must name the law: \
                 `AuthorisedByLaw(\"..\")`",
            ]),
        };
    }
    Refusal::of(&[
        "the activity `",
        activity,
        "` names `",
        kind,
        "`, which is no Art. 10 authority: use `OfficialAuthority` or `AuthorisedByLaw(\"..\")`",
    ])
}

/// Check an activity's Art. 22(2) `automated` ground against its core
/// `automated_decisions` and gate.
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_automated<'a>(
    activity: &'a str,
    automated_count: usize,
    gate: Gate,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    match (automated_count > 0, facts.automated) {
        (true, None) => Refusal::of(&[
            "the activity `",
            activity,
            "` makes automated decisions and names no Art. 22(2) `automated` ground: use \
             `Contract`, `AuthorisedByLaw(\"..\")` or `ExplicitConsent`",
        ]),
        (false, Some(_)) => Refusal::of(&[
            "the activity `",
            activity,
            "` declares an Art. 22(2) `automated` ground, yet its `automated_decisions` is empty",
        ]),
        (false, None) => Refusal::NONE,
        (true, Some(Ground { kind, law })) => {
            if eq_str(kind, "Contract") {
                if law.is_some() {
                    return Refusal::of(&[
                        "the activity `",
                        activity,
                        "`'s Art. 22(2) ground `Contract` takes no law",
                    ]);
                }
                Refusal::NONE
            } else if eq_str(kind, "ExplicitConsent") {
                if law.is_some() {
                    return Refusal::of(&[
                        "the activity `",
                        activity,
                        "`'s Art. 22(2) ground `ExplicitConsent` takes no law",
                    ]);
                }
                if !matches!(gate, Gate::OptIn) {
                    return Refusal::of(&[
                        "the activity `",
                        activity,
                        "`'s automated decisions rest on `ExplicitConsent` (Art. 22(2)(c)) and \
                         its gate is not `opt_in`: the gate records consent and stops processing \
                         on withdrawal (Art. 7(3))",
                    ]);
                }
                Refusal::NONE
            } else if eq_str(kind, "AuthorisedByLaw") {
                match law {
                    Some(name) if !name.is_empty() => Refusal::NONE,
                    _ => Refusal::of(&[
                        "the activity `",
                        activity,
                        "`'s Art. 22(2) ground `AuthorisedByLaw` must name the law: \
                         `AuthorisedByLaw(\"..\")`",
                    ]),
                }
            } else {
                Refusal::of(&[
                    "the activity `",
                    activity,
                    "` names `",
                    kind,
                    "`, which is no Art. 22(2) ground: use `Contract`, `AuthorisedByLaw(\"..\")` \
                     or `ExplicitConsent`",
                ])
            }
        }
    }
}

/// Check an activity's Art. 18(2) `restricted` ground against its core
/// `when_restricted` and gate.
// [spec:pgorm:def:gdpr.activity]
// [spec:pgorm:req:gdpr.checks]
pub const fn activity_restricted<'a>(
    activity: &'a str,
    when_restricted: WhenRestricted,
    gate: Gate,
    facts: &ActivityFacts<'a>,
) -> Refusal<'a> {
    if matches!(when_restricted, WhenRestricted::Continue) && facts.restricted.is_none() {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` continues under restriction (`when_restricted = continue`) and names no Art. 18(2) \
             `restricted` ground: use `Consent`, `LegalClaims`, `OthersRights` or `PublicInterest`",
        ]);
    }
    let Some(ground) = facts.restricted else {
        return Refusal::NONE;
    };
    if position(&RESTRICTED_GROUNDS, ground).is_none() {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` names `",
            ground,
            "`, which is no Art. 18(2) ground: use `Consent`, `LegalClaims`, `OthersRights` or \
             `PublicInterest`",
        ]);
    }
    if eq_str(ground, "Consent") && !matches!(gate, Gate::OptIn) {
        return Refusal::of(&[
            "the activity `",
            activity,
            "` continues under restriction on `Consent` (Art. 18(2)) and its gate is not \
             `opt_in`: the gate records consent and stops processing on withdrawal (Art. 7(3))",
        ]);
    }
    Refusal::NONE
}

/// Check a category's own `special` and `criminal` keys (valid Art. 9(1) kind,
/// and never both `special` and `criminal`).
// [spec:pgorm:def:gdpr.category]
// [spec:pgorm:req:gdpr.checks]
pub const fn category_kind<'a>(category: &'a str, facts: &CategoryFacts<'a>) -> Refusal<'a> {
    if let Some(special) = facts.special {
        if facts.criminal {
            return Refusal::of(&[
                "the category `",
                category,
                "` is marked both `special` (Art. 9) and `criminal` (Art. 10): declare one or \
                 neither",
            ]);
        }
        if position(&SPECIAL_CATEGORIES, special).is_none() {
            return Refusal::of(&[
                "the category `",
                category,
                "` names `",
                special,
                "`, which is no Art. 9(1) special category: use `RacialOrEthnicOrigin`, \
                 `PoliticalOpinions`, `ReligiousOrPhilosophicalBeliefs`, `TradeUnionMembership`, \
                 `Genetic`, `Biometric`, `Health` or `SexLifeOrOrientation`",
            ]);
        }
    }
    Refusal::NONE
}

/// Refuse a special category processed by an activity that names no Art. 9(2)
/// `special` condition.
// [spec:pgorm:req:gdpr.checks]
pub const fn category_special<'a>(
    category: &'a str,
    facts: &CategoryFacts<'a>,
    without_special: Option<&'a str>,
) -> Refusal<'a> {
    match without_special {
        Some(activity) if facts.special.is_some() => Refusal::of(&[
            "the special category `",
            category,
            "` (Art. 9) is processed by the activity `",
            activity,
            "`, which names no Art. 9(2) `special` condition",
        ]),
        _ => Refusal::NONE,
    }
}

/// Refuse a criminal category processed by an activity that names no Art. 10
/// `criminal` authority.
// [spec:pgorm:req:gdpr.checks]
pub const fn category_criminal<'a>(
    category: &'a str,
    facts: &CategoryFacts<'a>,
    without_criminal: Option<&'a str>,
) -> Refusal<'a> {
    match without_criminal {
        Some(activity) if facts.criminal => Refusal::of(&[
            "the criminal category `",
            category,
            "` (Art. 10) is processed by the activity `",
            activity,
            "`, which names no Art. 10 `criminal` authority",
        ]),
        _ => Refusal::NONE,
    }
}

/// Refuse a special category processed by an activity making automated
/// decisions under an Art. 9(2) condition other than `ExplicitConsent` or
/// `SubstantialPublicInterest` (Art. 22(4)).
// [spec:pgorm:req:gdpr.checks]
pub const fn category_automated_special<'a>(
    category: &'a str,
    facts: &CategoryFacts<'a>,
    disallowed: Option<(&'a str, &'a str)>,
) -> Refusal<'a> {
    match disallowed {
        Some((activity, condition)) if facts.special.is_some() => Refusal::of(&[
            "the special category `",
            category,
            "` is processed by the activity `",
            activity,
            "`, which makes automated decisions under `",
            condition,
            "`: Art. 22(4) allows automated decisions on special categories only under \
             `ExplicitConsent` or `SubstantialPublicInterest`",
        ]),
        _ => Refusal::NONE,
    }
}

/// Check a hold's Art. 17(3) `ground`.
// [spec:pgorm:def:gdpr.hold]
// [spec:pgorm:req:gdpr.checks]
pub const fn hold_ground<'a>(hold: &'a str, facts: &HoldFacts<'a>) -> Refusal<'a> {
    let Some(ground) = facts.ground else {
        return Refusal::of(&[
            "the hold `",
            hold,
            "` names no Art. 17(3) `ground`: use `Expression`, `LegalObligation`, \
             `PublicHealth`, `ArchivingOrResearch` or `LegalClaims`",
        ]);
    };
    if position(&HOLD_GROUNDS, ground).is_some() {
        return Refusal::NONE;
    }
    Refusal::of(&[
        "the hold `",
        hold,
        "` rests on `",
        ground,
        "`, which is no Art. 17(3) exception: use `Expression`, `LegalObligation`, \
         `PublicHealth`, `ArchivingOrResearch` or `LegalClaims`",
    ])
}
