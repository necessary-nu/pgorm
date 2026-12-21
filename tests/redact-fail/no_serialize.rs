use pgorm::Redacted;
use serde::Serialize;

#[derive(Serialize)]
struct Account {
    id: i32,
    api_key: Redacted<String>,
}

fn main() {
    let _ = Account {
        id: 1,
        api_key: Redacted::new("sk_live_secret".to_owned()),
    };
}
