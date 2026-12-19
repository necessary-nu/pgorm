use super::*;

#[test]
fn parse_server_first_message() {
    let message = "r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,s=QSXCR+Q6sek8bf92,i=4096";
    let message = Parser::new(message).server_first_message().unwrap();
    assert_eq!(message.nonce, "fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j");
    assert_eq!(message.salt, "QSXCR+Q6sek8bf92");
    assert_eq!(message.iteration_count, 4096);
}

#[test]
fn parse_server_error_message() {
    let message = "e=invalid-proof";
    match Parser::new(message).server_final_message().unwrap() {
        ServerFinalMessage::Error(error) => assert_eq!(error, "invalid-proof"),
        ServerFinalMessage::Verifier(_) => panic!("expected server error"),
    }

    // the error value ends at the first '\0', '=' or ','
    for message in ["invalid-proof\0x", "invalid-proof=x", "invalid-proof,x"] {
        assert_eq!(Parser::new(message).value().unwrap(), "invalid-proof");
    }
}

// recorded auth exchange from psql
#[test]
fn exchange() {
    let password = "foobar";
    let nonce = "9IZ2O01zb9IgiIZ1WJ/zgpJB";

    let client_first = "n,,n=,r=9IZ2O01zb9IgiIZ1WJ/zgpJB";
    let server_first = "r=9IZ2O01zb9IgiIZ1WJ/zgpJBjx/oIRLs02gGSHcw1KEty3eY,s=fs3IXBy7U7+IvVjZ,i\
         =4096";
    let client_final = "c=biws,r=9IZ2O01zb9IgiIZ1WJ/zgpJBjx/oIRLs02gGSHcw1KEty3eY,p=AmNKosjJzS3\
         1NTlQYNs5BTeQjdHdk7lOflDo5re2an8=";
    let server_final = "v=U+ppxD5XUKtradnv8e2MkeupiA8FU87Sg8CXzXHDAzw=";

    let mut scram = ScramSha256::new_inner(
        password.as_bytes(),
        ChannelBinding::unsupported(),
        nonce.to_string(),
    );
    assert_eq!(str::from_utf8(scram.message()).unwrap(), client_first);

    scram.update(server_first.as_bytes()).unwrap();
    assert_eq!(str::from_utf8(scram.message()).unwrap(), client_final);

    scram.finish(server_final.as_bytes()).unwrap();
}

#[test]
fn excessive_iteration_count_is_rejected() {
    // a malicious server cannot force an unbounded PBKDF2 loop; the iteration
    // count is rejected before `hi()` runs.
    let nonce = "9IZ2O01zb9IgiIZ1WJ/zgpJB";
    let server_first =
        "r=9IZ2O01zb9IgiIZ1WJ/zgpJBjx/oIRLs02gGSHcw1KEty3eY,s=fs3IXBy7U7+IvVjZ,i=1000000";

    let mut scram =
        ScramSha256::new_inner(b"foobar", ChannelBinding::unsupported(), nonce.to_string());
    assert!(scram.update(server_first.as_bytes()).is_err());
}
