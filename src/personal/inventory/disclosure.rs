//! Recording a disclosure of a subject's personal data, and reading the
//! recipients a subject's data reached.

use serde::Deserialize;

use super::super::{
    Activity, CategoryDef, DataCategory, PersonalData, PersonalError, Recipient, RecipientDef,
};
use super::Inventory;
use super::exported::{Named, declared};
use super::records::{DisclosureRecord, Recipients};
use crate::Error;

/// One category named in a [`Disclosure`]: a derived [`PersonalData`] type,
/// a [`CategoryDef`], or a category's name.
// [spec:pgorm:req:personal.disclose]
pub trait CategoryItem {
    /// The category's name and, where known from the type or definition,
    /// its [`CategoryDef`] so [`Disclosure::new`] checks that the activity
    /// serves it before anything is sent.
    #[doc(hidden)]
    fn into_category_item(self) -> (String, Option<CategoryDef>);
}

impl<C: PersonalData> CategoryItem for C {
    fn into_category_item(self) -> (String, Option<CategoryDef>) {
        (
            <C as DataCategory>::NAME.to_owned(),
            Some(<C as DataCategory>::def()),
        )
    }
}

impl CategoryItem for CategoryDef {
    fn into_category_item(self) -> (String, Option<CategoryDef>) {
        let name = self.name().to_owned();
        (name, Some(self))
    }
}

impl CategoryItem for &CategoryDef {
    fn into_category_item(self) -> (String, Option<CategoryDef>) {
        (self.name().to_owned(), Some(self.clone()))
    }
}

impl CategoryItem for &str {
    fn into_category_item(self) -> (String, Option<CategoryDef>) {
        (self.to_owned(), None)
    }
}

impl CategoryItem for String {
    fn into_category_item(self) -> (String, Option<CategoryDef>) {
        (self, None)
    }
}

/// One or more categories named in a [`Disclosure`]: a single
/// [`CategoryItem`], a homogeneous array, slice or `Vec` of them, or a
/// tuple of distinct derived [`PersonalData`] types such as `(Contact,
/// Email)`.
// [spec:pgorm:req:personal.disclose]
pub trait CategoryList {
    /// The categories, in the order written.
    #[doc(hidden)]
    fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)>;
}

impl<C: PersonalData> CategoryList for C {
    fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)> {
        vec![self.into_category_item()]
    }
}

macro_rules! impl_category_list_single {
    ($item:ty) => {
        impl CategoryList for $item {
            fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)> {
                vec![self.into_category_item()]
            }
        }
    };
}

impl_category_list_single!(CategoryDef);
impl_category_list_single!(&CategoryDef);
impl_category_list_single!(&str);
impl_category_list_single!(String);

impl<T: CategoryItem, const N: usize> CategoryList for [T; N] {
    fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)> {
        self.into_iter()
            .map(CategoryItem::into_category_item)
            .collect()
    }
}

impl<T: CategoryItem + Clone> CategoryList for &[T] {
    fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)> {
        self.iter()
            .cloned()
            .map(CategoryItem::into_category_item)
            .collect()
    }
}

impl<T: CategoryItem> CategoryList for Vec<T> {
    fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)> {
        self.into_iter()
            .map(CategoryItem::into_category_item)
            .collect()
    }
}

macro_rules! impl_category_list_tuple {
    ($($name:ident),+) => {
        impl<$($name: CategoryItem),+> CategoryList for ($($name,)+) {
            #[allow(non_snake_case)]
            fn into_category_items(self) -> Vec<(String, Option<CategoryDef>)> {
                let ($($name,)+) = self;
                vec![$($name.into_category_item()),+]
            }
        }
    };
}

impl_category_list_tuple!(C1);
impl_category_list_tuple!(C1, C2);
impl_category_list_tuple!(C1, C2, C3);
impl_category_list_tuple!(C1, C2, C3, C4);
impl_category_list_tuple!(C1, C2, C3, C4, C5);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6, C7);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6, C7, C8);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6, C7, C8, C9);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6, C7, C8, C9, C10);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6, C7, C8, C9, C10, C11);
impl_category_list_tuple!(C1, C2, C3, C4, C5, C6, C7, C8, C9, C10, C11, C12);

/// A disclosure of a subject's personal data to record: which categories of
/// their data went to which declared recipient, under which activity, and
/// optionally from where and on what authority, and never a value.
///
/// [`Disclosure::new`] builds one from derived declarations and refuses
/// with [`PersonalError::Undeclared`] before anything is sent when `R` is
/// not one of `A`'s recipients, no category is named, or a category is not
/// served by `A`. [`Inventory::disclose`] checks it against the inventory's
/// declarations too before anything is sent.
///
/// ```
/// use pgorm::personal::*;
///
/// #[derive(Recipient)]
/// #[pgorm(kind = Processor, countries = ["NO"])]
/// struct Hosting;
///
/// #[derive(Recipient)]
/// #[pgorm(kind = Processor, countries = ["IE"])]
/// struct Mailer;
///
/// #[derive(Activity)]
/// #[pgorm(
///     purposes = ["fulfilling orders"],
///     recipients = (Hosting,),
///     gate = none,
///     automated_decisions = [],
/// )]
/// struct Orders;
///
/// #[derive(PersonalData)]
/// #[pgorm(activity = Orders, retain = until_erasure, erase = null)]
/// struct Contact;
///
/// let disclosure = Disclosure::new::<Orders, Hosting>(Contact)?
///     .with_source("support desk")
///     .with_authority("ticket #42");
/// assert_eq!(disclosure.activity(), "orders");
/// assert_eq!(disclosure.recipient(), "hosting");
/// assert_eq!(disclosure.categories(), ["contact"]);
/// assert!(matches!(
///     Disclosure::new::<Orders, Mailer>(Contact),
///     Err(PersonalError::Undeclared(_))
/// ));
/// # Ok::<(), PersonalError>(())
/// ```
// [spec:pgorm:req:personal.disclose]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disclosure {
    activity: String,
    recipient: String,
    categories: Vec<String>,
    source: Option<String>,
    authority: Option<String>,
}

impl Disclosure {
    /// A disclosure of `categories` to the recipient `R` under the activity
    /// `A`, refused with [`PersonalError::Undeclared`] when `R` is not one
    /// of `A`'s declared recipients, `categories` is empty, or a category
    /// is not personal or not served by `A`.
    // [spec:pgorm:req:personal.disclose]
    pub fn new<A: Activity, R: Recipient>(
        categories: impl CategoryList,
    ) -> Result<Self, PersonalError> {
        let activity = A::def();
        if !activity
            .recipients()
            .iter()
            .any(|declared| declared.name() == R::NAME)
        {
            return Err(PersonalError::Undeclared(format!(
                "the recipient `{}` is not one of the activity `{}`'s declared recipients",
                R::NAME,
                A::NAME
            )));
        }
        Self::of(A::NAME, R::NAME, categories)
    }

    /// A disclosure of `categories` to `recipient` under `activity`, by
    /// name, for declarations built as data. Refused with
    /// [`PersonalError::Undeclared`] when `activity`, `recipient` or
    /// `categories` is empty, or a category carrying its definition is not
    /// personal or not served by `activity`; [`Inventory::disclose`] checks
    /// every name against the inventory's declarations before anything is
    /// sent.
    // [spec:pgorm:req:personal.disclose]
    pub fn of(
        activity: impl Into<String>,
        recipient: impl Into<String>,
        categories: impl CategoryList,
    ) -> Result<Self, PersonalError> {
        let activity = activity.into();
        let recipient = recipient.into();
        if activity.is_empty() {
            return Err(PersonalError::Undeclared(
                "a disclosure names the activity it served".to_owned(),
            ));
        }
        if recipient.is_empty() {
            return Err(PersonalError::Undeclared(format!(
                "a disclosure under the activity `{activity}` names its recipient"
            )));
        }
        let items = categories.into_category_items();
        if items.is_empty() {
            return Err(PersonalError::Undeclared(format!(
                "a disclosure under the activity `{activity}` names at least one category of \
                 personal data"
            )));
        }
        let mut names = Vec::with_capacity(items.len());
        for (name, def) in items {
            if name.is_empty() {
                return Err(PersonalError::Undeclared(format!(
                    "a disclosure under the activity `{activity}` names a category with an empty \
                     name"
                )));
            }
            if let Some(def) = def {
                if !def.is_personal() {
                    return Err(PersonalError::Undeclared(format!(
                        "the category `{name}` is classified, not personal data, and cannot be \
                         disclosed for a subject"
                    )));
                }
                if !def
                    .activities()
                    .iter()
                    .any(|served| served.name() == activity)
                {
                    return Err(PersonalError::Undeclared(format!(
                        "the category `{name}` is not served by the activity `{activity}`"
                    )));
                }
            }
            if !names.contains(&name) {
                names.push(name);
            }
        }
        Ok(Self {
            activity,
            recipient,
            categories: names,
            source: None,
            authority: None,
        })
    }

    /// Record where the disclosure was made from, as the program states it.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// Record on what authority the disclosure was made, as the program
    /// states it.
    #[must_use]
    pub fn with_authority(mut self, authority: impl Into<String>) -> Self {
        self.authority = Some(authority.into());
        self
    }

    /// The activity the disclosure served, by name.
    pub fn activity(&self) -> &str {
        &self.activity
    }

    /// The recipient the data went to, by name.
    pub fn recipient(&self) -> &str {
        &self.recipient
    }

    /// The categories disclosed, by name, each once.
    pub fn categories(&self) -> &[String] {
        &self.categories
    }

    /// Where the disclosure was made from, where stated.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// On what authority the disclosure was made, where stated.
    pub fn authority(&self) -> Option<&str> {
        self.authority.as_deref()
    }
}

/// What `<layer>.recipients_<subject>` writes as JSON.
#[derive(Deserialize)]
struct WrittenRecipients {
    recipients: Vec<Named>,
    disclosures: Vec<DisclosureRecord>,
}

impl<R, Cx> Inventory<R, Cx> {
    /// Hold `disclosure` to the inventory's declarations before anything is
    /// sent: its activity declared, its recipient one of that activity's,
    /// and each category declared as personal data served by that activity.
    // [spec:pgorm:req:personal.disclose]
    pub(super) fn validate_disclosure(&self, disclosure: &Disclosure) -> Result<(), Error> {
        let Some(activity) = self
            .activities
            .iter()
            .find(|declared| declared.name() == disclosure.activity)
        else {
            return Err(PersonalError::Undeclared(format!(
                "the activity `{}` is not declared in the inventory",
                disclosure.activity
            ))
            .into());
        };
        if !activity
            .recipients()
            .iter()
            .any(|declared| declared.name() == disclosure.recipient)
        {
            return Err(PersonalError::Undeclared(format!(
                "the recipient `{}` is not one of the activity `{}`'s declared recipients",
                disclosure.recipient, disclosure.activity
            ))
            .into());
        }
        if disclosure.categories.is_empty() {
            return Err(PersonalError::Undeclared(format!(
                "a disclosure under the activity `{}` names at least one category of personal data",
                disclosure.activity
            ))
            .into());
        }
        for name in &disclosure.categories {
            let Some(category) = self
                .categories
                .iter()
                .find(|declared| declared.name() == name)
            else {
                return Err(PersonalError::Undeclared(format!(
                    "the category `{name}` is not declared in the inventory"
                ))
                .into());
            };
            if !category.is_personal() {
                return Err(PersonalError::Undeclared(format!(
                    "the category `{name}` is classified, not personal data, and cannot be \
                     disclosed for a subject"
                ))
                .into());
            }
            if !category
                .activities()
                .iter()
                .any(|served| served.name() == disclosure.activity)
            {
                return Err(PersonalError::Undeclared(format!(
                    "the category `{name}` is not served by the activity `{}`",
                    disclosure.activity
                ))
                .into());
            }
        }
        Ok(())
    }

    /// The [`DisclosureRecord`] the layer's `disclose_<subject>` returned.
    // [spec:pgorm:req:personal.disclose]
    pub(super) fn disclosed(&self, json: serde_json::Value) -> Result<DisclosureRecord, Error> {
        serde_json::from_value(json).map_err(|error| {
            Error::Json(format!(
                "the layer's disclosure record cannot be read: {error}"
            ))
        })
    }

    /// The [`Recipients`] the layer's `recipients_<subject>` returned, its
    /// declared recipients the inventory's own and its disclosed recipients
    /// grouped from the subject's disclosures.
    // [spec:pgorm:req:personal.recipients]
    pub(super) fn read_recipients(&self, json: serde_json::Value) -> Result<Recipients, Error> {
        let written: WrittenRecipients = serde_json::from_value(json).map_err(|error| {
            Error::Json(format!("the layer's recipients cannot be read: {error}"))
        })?;
        let declared_recipients = declared(
            &written.recipients,
            &self.recipients,
            RecipientDef::name,
            "recipient",
        )?;
        Ok(Recipients::all(declared_recipients, &written.disclosures))
    }
}
