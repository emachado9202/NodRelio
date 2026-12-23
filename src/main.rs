mod address;

fn main() -> anyhow::Result<()> {
    let id = iroh::SecretKey::generate().public();
    let number = address::format(id);
    assert_eq!(address::parse(&number)?, id);
    println!("NodRelio · Prueba de dirección temporal\n{number}");
    Ok(())
}
