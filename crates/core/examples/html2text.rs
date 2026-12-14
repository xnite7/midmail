//! cargo run -p midmail-core --example html2text < mail.html
fn main() {
    let mut s = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).unwrap();
    print!("{}", midmail_core::html::to_text(&s));
}
