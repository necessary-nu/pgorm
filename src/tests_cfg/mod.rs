#![allow(unused_imports, dead_code)]

//! Configurations for test cases and examples. Not intended for actual use.

pub mod active_enums;
pub mod archive_exhibit;
pub mod cake;
pub mod cake_filling;
pub mod cake_filling_price;
pub mod car;
pub mod comment;
pub mod entity_linked;
pub mod filling;
pub mod flat;
pub mod fruit;
pub mod gallery_exhibit;
pub mod indexes;
pub mod listing;
pub mod loan_exhibit;
pub mod lunch_set;
pub mod personal;
pub mod photo;
pub mod post;
pub mod rust_keyword;
pub mod scoped;
pub mod shop;
pub mod storefront;
pub mod tenant_cake;
pub mod truck;
pub mod vehicle;
pub mod vendor;
pub mod web_shop;

pub use cake::Entity as Cake;
pub use cake_filling::Entity as CakeFilling;
pub use cake_filling_price::Entity as CakeFillingPrice;
pub use filling::Entity as Filling;
pub use fruit::Entity as Fruit;
pub use lunch_set::Entity as LunchSet;
pub use rust_keyword::Entity as RustKeyword;
pub use vendor::Entity as Vendor;
