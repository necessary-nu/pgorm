use pgorm::Redacted;

fn main() {
    let secret = Redacted::new("sk_live_secret".to_owned());
    let _ = format!("{secret}");
}
