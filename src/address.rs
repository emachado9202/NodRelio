use anyhow::{Result, ensure};
use iroh::EndpointId;
use num_bigint::BigUint;

// A 256-bit endpoint always fits into 78 decimal digits. Preserve leading zeroes.
pub fn format(id: EndpointId) -> String {
    let number = BigUint::from_bytes_be(id.as_bytes()).to_string();
    let padded = format!("{number:0>78}");
    (0..78)
        .step_by(6)
        .map(|i| &padded[i..i + 6])
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse(input: &str) -> Result<EndpointId> {
    let digits: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    ensure!(
        digits.len() == 78 && digits.bytes().all(|b| b.is_ascii_digit()),
        "Pega los 78 dígitos de la dirección"
    );
    let bytes = digits.parse::<BigUint>()?.to_bytes_be();
    ensure!(bytes.len() <= 32, "Dirección fuera de rango");
    let mut key = [0; 32];
    key[32 - bytes.len()..].copy_from_slice(&bytes);
    Ok(EndpointId::from_bytes(&key)?)
}

#[test]
fn numeric_addresses() {
    for _ in 0..50 {
        let id = iroh::SecretKey::generate().public();
        assert_eq!(parse(&format(id)).unwrap(), id);
        assert_eq!(parse(&format(id).replace(' ', "")).unwrap(), id);
    }
    assert!(parse("1234").is_err());
    assert!(parse(&"9".repeat(78)).is_err());
    assert!(parse(&"x".repeat(78)).is_err());
}
