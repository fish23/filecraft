// G.00 sonda: použije gix (isolated open, strom commitu, SSH ref_map), ureq+rustls(ring) a Secret Service.
use std::sync::Arc;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let repo = gix::open_opts(&a[1], gix::open::Options::isolated()).expect("open");
    let tree = repo.head_commit().expect("head").tree().expect("tree");
    for e in tree.iter() {
        println!("{}", e.expect("entry").filename());
    }
    if let Ok(r) = repo.remote_at(a[2].as_str()) {
        if let Ok(c) = r.connect(gix::remote::Direction::Fetch) {
            let c = c.with_credentials(|_| Ok(None));
            if let Ok((m, _)) = c.ref_map(gix::progress::Discard, Default::default()) {
                println!("{} refs", m.remote_refs.len());
            }
        }
    }
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::Rustls).unversioned_rustls_crypto_provider(crypto).build())
        .build()
        .new_agent();
    let _ = agent.get(&a[3]).call().map(|r| println!("{}", r.status()));
    if let Ok(s) = zbus_secret_service_keyring_store::Store::new() {
        keyring_core::set_default_store(s);
        let mut secret = zeroize::Zeroizing::new(String::from("x"));
        secret.push('y');
    }
}
