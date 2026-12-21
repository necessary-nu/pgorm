//! Typed facts stored under the GDPR and UK GDPR regimes and serialized into
//! each declaration's [`RegimeFacts`](pgorm::personal::RegimeFacts) JSON.

use std::fmt;

use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A third-country transfer and its Chapter V safeguard, as written in a
/// recipient's facts.
// [spec:pgorm:def:gdpr.recipient]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Transfer<'a> {
    /// ISO 3166-1 alpha-2 country code.
    pub country: &'a str,
    /// Chapter V safeguard name.
    pub safeguard: &'a str,
}

/// Owned form of [`Transfer`] used when reading recipient facts back from JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedTransfer {
    pub(crate) country: String,
    pub(crate) safeguard: String,
}

/// A recipient's facts under the GDPR or UK GDPR.
// [spec:pgorm:def:gdpr.recipient]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RecipientFacts<'a> {
    /// Third-country transfers and their Chapter V safeguards.
    pub transfers: &'a [Transfer<'a>],
    /// Chapter V safeguard when the recipient is an international organisation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organisation: Option<&'a str>,
}

/// Owned form of [`RecipientFacts`] deserialized from JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedRecipientFacts {
    #[serde(default)]
    pub(crate) transfers: Vec<OwnedTransfer>,
    #[serde(default)]
    pub(crate) organisation: Option<String>,
}

/// An authority or ground that may name a law: either a bare identifier (such
/// as `OfficialAuthority`, `Contract` or `ExplicitConsent`) or a name paired
/// with a law string (`AuthorisedByLaw("..")`).
///
/// Serializes as a JSON string when `law` is `None` and as a single-entry JSON
/// object `{"<kind>": "<law>"}` when `law` is `Some`.
// [spec:pgorm:def:gdpr.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ground<'a> {
    /// Variant name as written (`OfficialAuthority`, `AuthorisedByLaw`,
    /// `Contract`, `ExplicitConsent`).
    pub kind: &'a str,
    /// The law named in `AuthorisedByLaw("..")`, if any.
    pub law: Option<&'a str>,
}

impl fmt::Display for Ground<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.law {
            Some(law) => write!(f, "{}({law})", self.kind),
            None => f.write_str(self.kind),
        }
    }
}

impl Serialize for Ground<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.law {
            None => serializer.serialize_str(self.kind),
            Some(law) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry(self.kind, law)?;
                map.end()
            }
        }
    }
}

/// Owned form of [`Ground`], used in deserialized facts and generated reports.
// [spec:pgorm:def:gdpr.activity]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedGround {
    /// Variant name (`OfficialAuthority`, `AuthorisedByLaw`, `Contract`,
    /// `ExplicitConsent`).
    pub kind: String,
    /// The law named in `AuthorisedByLaw("..")`, if any.
    pub law: Option<String>,
}

impl OwnedGround {
    /// View this owned ground as the borrowed [`Ground`] accepted by the
    /// constant-evaluated checks in [`check`](crate::check).
    pub fn as_borrowed(&self) -> Ground<'_> {
        Ground {
            kind: &self.kind,
            law: self.law.as_deref(),
        }
    }
}

impl fmt::Display for OwnedGround {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_borrowed().fmt(f)
    }
}

impl Serialize for OwnedGround {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_borrowed().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OwnedGround {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct GroundVisitor;

        impl<'de> Visitor<'de> for GroundVisitor {
            type Value = OwnedGround;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(
                    r#"a ground name string or single-entry object like {"AuthorisedByLaw": "..."}"#,
                )
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(OwnedGround {
                    kind: value.to_owned(),
                    law: None,
                })
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let Some((kind, law)) = map.next_entry::<String, String>()? else {
                    return Err(de::Error::custom("expected a single-entry ground object"));
                };
                if map.next_entry::<String, serde_json::Value>()?.is_some() {
                    return Err(de::Error::custom(
                        "expected a single-entry ground object, found extra keys",
                    ));
                }
                Ok(OwnedGround {
                    kind,
                    law: Some(law),
                })
            }
        }

        deserializer.deserialize_any(GroundVisitor)
    }
}

/// An activity's facts under the GDPR or UK GDPR.
// [spec:pgorm:def:gdpr.activity]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityFacts<'a> {
    /// Lawful basis under Art. 6(1): required.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<&'a str>,
    /// Condition under Art. 9(2) for special categories, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special: Option<&'a str>,
    /// Authority under Art. 10 for criminal conviction/offence data, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub criminal: Option<Ground<'a>>,
    /// Whether the activity processes data for direct marketing (Art. 21(2)):
    /// required.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_marketing: Option<bool>,
    /// Ground under Art. 22(2) for automated decisions, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automated: Option<Ground<'a>>,
    /// Ground under Art. 18(2) for continuing under restriction, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restricted: Option<&'a str>,
}

/// Owned form of [`ActivityFacts`] deserialized from JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedActivityFacts {
    #[serde(default)]
    pub(crate) basis: Option<String>,
    #[serde(default)]
    pub(crate) special: Option<String>,
    #[serde(default)]
    pub(crate) criminal: Option<OwnedGround>,
    #[serde(default)]
    pub(crate) direct_marketing: Option<bool>,
    #[serde(default)]
    pub(crate) automated: Option<OwnedGround>,
    #[serde(default)]
    pub(crate) restricted: Option<String>,
}

impl OwnedActivityFacts {
    pub(crate) fn as_borrowed(&self) -> ActivityFacts<'_> {
        ActivityFacts {
            basis: self.basis.as_deref(),
            special: self.special.as_deref(),
            criminal: self.criminal.as_ref().map(OwnedGround::as_borrowed),
            direct_marketing: self.direct_marketing,
            automated: self.automated.as_ref().map(OwnedGround::as_borrowed),
            restricted: self.restricted.as_deref(),
        }
    }
}

/// A personal category's facts under the GDPR or UK GDPR.
// [spec:pgorm:def:gdpr.category]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CategoryFacts<'a> {
    /// Special category of Art. 9(1), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub special: Option<&'a str>,
    /// Whether the category holds criminal convictions/offences data (Art. 10).
    pub criminal: bool,
}

/// Owned form of [`CategoryFacts`] deserialized from JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedCategoryFacts {
    #[serde(default)]
    pub(crate) special: Option<String>,
    #[serde(default)]
    pub(crate) criminal: bool,
}

impl OwnedCategoryFacts {
    pub(crate) fn as_borrowed(&self) -> CategoryFacts<'_> {
        CategoryFacts {
            special: self.special.as_deref(),
            criminal: self.criminal,
        }
    }
}

/// A hold's facts under the GDPR or UK GDPR.
// [spec:pgorm:def:gdpr.hold]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HoldFacts<'a> {
    /// Exception under Art. 17(3): required.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ground: Option<&'a str>,
}

/// Owned form of [`HoldFacts`] deserialized from JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnedHoldFacts {
    #[serde(default)]
    pub(crate) ground: Option<String>,
}

impl OwnedHoldFacts {
    pub(crate) fn as_borrowed(&self) -> HoldFacts<'_> {
        HoldFacts {
            ground: self.ground.as_deref(),
        }
    }
}
