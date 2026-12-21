use pgorm::personal::PseudonymKey;

fn serialized<T: serde::Serialize>(_: &T) {}

fn shown(key: &PseudonymKey) -> (String, &[u8]) {
    serialized(key);
    (format!("{key}"), key)
}

fn main() {
    drop(shown);
}
