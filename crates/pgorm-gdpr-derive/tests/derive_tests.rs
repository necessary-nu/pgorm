//! Direct expansion tests for `pgorm-gdpr-derive`'s four derive macros:
//! `Recipient`, `Activity`, `Category` and `Hold`.

use pgorm::personal::{PersonalData, Under};
use pgorm_gdpr::{
    ActivitiesOf, ActivityFacts, ActivityOf, CategoryFacts, CategoryOf, Gdpr, Ground, HoldFacts,
    HoldOf, RecipientFacts, RecipientOf, Transfer, UkGdpr,
};

mod fixtures {
    use pgorm::personal::*;
    use pgorm_gdpr as gdpr;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(kind = Processor, countries = ["DE"])]
    pub struct EuOnly;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(kind = Processor, countries = ["GB"])]
    #[uk_gdpr]
    pub struct UkOnly;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(kind = Processor, countries = ["US"])]
    #[gdpr(transfers = [("US", Adequacy)])]
    pub struct SharedTransfer;

    #[derive(Recipient, gdpr::Recipient)]
    #[pgorm(kind = ThirdParty, countries = ["US", "CH"])]
    #[gdpr(
        transfers = [("US", StandardClauses), ("CH", Adequacy)],
        organisation = Derogation,
    )]
    #[uk_gdpr(
        transfers = [("US", Idta), ("CH", Adequacy)],
        organisation = Adequacy,
    )]
    pub struct DualTransfer;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        purposes = ["fulfilment"],
        recipients = (SharedTransfer,),
        gate = none,
        automated_decisions = [],
    )]
    #[gdpr(basis = Contract, direct_marketing = false)]
    pub struct SharedOrder;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        purposes = ["clinical review"],
        recipients = (DualTransfer,),
        gate = opt_in,
        automated_decisions = ["risk score"],
        when_restricted = continue,
    )]
    #[gdpr(
        basis = Consent,
        special = ExplicitConsent,
        criminal = OfficialAuthority,
        direct_marketing = false,
        automated = ExplicitConsent,
        restricted = Consent,
    )]
    #[uk_gdpr(
        basis = Consent,
        special = SubstantialPublicInterest,
        criminal = AuthorisedByLaw("DPA 2018"),
        direct_marketing = false,
        automated = AuthorisedByLaw("DPA 2018"),
        restricted = PublicInterest,
    )]
    pub struct ClinicalReview;

    #[derive(Activity, gdpr::Activity)]
    #[pgorm(
        purposes = ["fraud checks"],
        recipients = (UkOnly,),
        gate = none,
        automated_decisions = [],
    )]
    #[uk_gdpr(basis = RecognisedLegitimateInterest, direct_marketing = false)]
    pub struct UkFraud;

    #[derive(Hold, gdpr::Hold)]
    #[gdpr(ground = LegalObligation)]
    pub struct SharedHold;

    #[derive(Hold, gdpr::Hold)]
    #[gdpr(ground = LegalObligation)]
    #[uk_gdpr(ground = LegalClaims)]
    pub struct DualHold;

    #[derive(Hold, gdpr::Hold)]
    #[uk_gdpr(ground = PublicHealth)]
    pub struct UkOnlyHold;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(activity = SharedOrder, retain = until_erasure, erase = null)]
    pub struct OrdinaryNoAttr;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(activity = ClinicalReview, retain = until_erasure, erase = null)]
    #[gdpr(special = Health)]
    pub struct SpecialShared;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(activity = ClinicalReview, retain = until_erasure, erase = null)]
    #[gdpr(criminal)]
    pub struct CriminalShared;

    #[derive(PersonalData, gdpr::Category)]
    #[pgorm(activity = UkFraud, retain = until_erasure, erase = null)]
    #[uk_gdpr]
    pub struct UkOnlyCategory;
}

#[test]
fn recipient_derive_emits_typed_facts_and_json() {
    assert_eq!(
        <fixtures::EuOnly as RecipientOf<Gdpr>>::FACTS,
        RecipientFacts {
            transfers: &[],
            organisation: None,
        }
    );
    assert_eq!(
        <fixtures::UkOnly as RecipientOf<UkGdpr>>::FACTS,
        RecipientFacts {
            transfers: &[],
            organisation: None,
        }
    );
    assert_eq!(
        <fixtures::SharedTransfer as RecipientOf<Gdpr>>::FACTS,
        <fixtures::SharedTransfer as RecipientOf<UkGdpr>>::FACTS,
    );
    assert_eq!(
        <fixtures::DualTransfer as RecipientOf<Gdpr>>::FACTS,
        RecipientFacts {
            transfers: &[
                Transfer {
                    country: "US",
                    safeguard: "StandardClauses",
                },
                Transfer {
                    country: "CH",
                    safeguard: "Adequacy",
                },
            ],
            organisation: Some("Derogation"),
        }
    );
    assert_eq!(
        <fixtures::DualTransfer as RecipientOf<UkGdpr>>::FACTS,
        RecipientFacts {
            transfers: &[
                Transfer {
                    country: "US",
                    safeguard: "Idta",
                },
                Transfer {
                    country: "CH",
                    safeguard: "Adequacy",
                },
            ],
            organisation: Some("Adequacy"),
        }
    );
    assert_eq!(
        <fixtures::SharedTransfer as Under<Gdpr>>::facts(),
        r#"{"transfers":[{"country":"US","safeguard":"Adequacy"}]}"#,
    );
}

#[test]
fn activity_derive_emits_typed_facts_and_inheritance() {
    assert_eq!(
        <fixtures::SharedOrder as ActivityOf<Gdpr>>::FACTS,
        ActivityFacts {
            basis: Some("Contract"),
            special: None,
            criminal: None,
            direct_marketing: Some(false),
            automated: None,
            restricted: None,
        }
    );
    assert_eq!(
        <fixtures::SharedOrder as ActivityOf<Gdpr>>::FACTS,
        <fixtures::SharedOrder as ActivityOf<UkGdpr>>::FACTS,
    );
    assert_eq!(
        <fixtures::ClinicalReview as ActivityOf<Gdpr>>::FACTS,
        ActivityFacts {
            basis: Some("Consent"),
            special: Some("ExplicitConsent"),
            criminal: Some(Ground {
                kind: "OfficialAuthority",
                law: None,
            }),
            direct_marketing: Some(false),
            automated: Some(Ground {
                kind: "ExplicitConsent",
                law: None,
            }),
            restricted: Some("Consent"),
        }
    );
    assert_eq!(
        <fixtures::ClinicalReview as ActivityOf<UkGdpr>>::FACTS,
        ActivityFacts {
            basis: Some("Consent"),
            special: Some("SubstantialPublicInterest"),
            criminal: Some(Ground {
                kind: "AuthorisedByLaw",
                law: Some("DPA 2018"),
            }),
            direct_marketing: Some(false),
            automated: Some(Ground {
                kind: "AuthorisedByLaw",
                law: Some("DPA 2018"),
            }),
            restricted: Some("PublicInterest"),
        }
    );
    assert_eq!(
        <fixtures::UkFraud as ActivityOf<UkGdpr>>::FACTS.basis,
        Some("RecognisedLegitimateInterest"),
    );
    assert_eq!(
        <fixtures::SharedOrder as Under<Gdpr>>::facts(),
        r#"{"basis":"Contract","direct_marketing":false}"#,
    );
}

#[test]
fn category_and_hold_derives_emit_facts() {
    assert_eq!(
        <fixtures::OrdinaryNoAttr as CategoryOf<Gdpr>>::FACTS,
        CategoryFacts {
            special: None,
            criminal: false,
        }
    );
    assert_eq!(
        <fixtures::SpecialShared as CategoryOf<Gdpr>>::FACTS,
        CategoryFacts {
            special: Some("Health"),
            criminal: false,
        }
    );
    assert_eq!(
        <fixtures::CriminalShared as CategoryOf<UkGdpr>>::FACTS,
        CategoryFacts {
            special: None,
            criminal: true,
        }
    );
    assert_eq!(
        <fixtures::UkOnlyCategory as CategoryOf<UkGdpr>>::FACTS,
        CategoryFacts {
            special: None,
            criminal: false,
        }
    );
    assert_eq!(
        <<fixtures::OrdinaryNoAttr as PersonalData>::Activities as ActivitiesOf<Gdpr>>::WITHOUT_SPECIAL,
        Some("shared_order"),
    );
    assert_eq!(
        <<fixtures::SpecialShared as PersonalData>::Activities as ActivitiesOf<Gdpr>>::WITHOUT_SPECIAL,
        None,
    );
    assert_eq!(
        <<fixtures::SpecialShared as PersonalData>::Activities as ActivitiesOf<UkGdpr>>::AUTOMATED_SPECIAL_DISALLOWED,
        None,
    );
    assert_eq!(
        <<fixtures::CriminalShared as PersonalData>::Activities as ActivitiesOf<UkGdpr>>::WITHOUT_CRIMINAL,
        None,
    );

    assert_eq!(
        <fixtures::SharedHold as HoldOf<Gdpr>>::FACTS,
        HoldFacts {
            ground: Some("LegalObligation"),
        }
    );
    assert_eq!(
        <fixtures::SharedHold as HoldOf<UkGdpr>>::FACTS,
        HoldFacts {
            ground: Some("LegalObligation"),
        }
    );
    assert_eq!(
        <fixtures::DualHold as HoldOf<Gdpr>>::FACTS.ground,
        Some("LegalObligation"),
    );
    assert_eq!(
        <fixtures::DualHold as HoldOf<UkGdpr>>::FACTS.ground,
        Some("LegalClaims"),
    );
    assert_eq!(
        <fixtures::UkOnlyHold as HoldOf<UkGdpr>>::FACTS.ground,
        Some("PublicHealth"),
    );
}
