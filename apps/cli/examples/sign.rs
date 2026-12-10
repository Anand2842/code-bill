// Maintainer tool: generate the DevMeter pricing signing keypair and sign
// the catalogue manifest. The private key is printed ONCE for the
// maintainer to store offline; it must never be committed.
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let catalogue_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "pricing-catalogue/catalogue.json".into());
    let manifest_path = args.get(2).map(|s| s.clone());
    let secret_hex = args.get(3).cloned();

    let signing = match &secret_hex {
        Some(hexs) => {
            let bytes = hex::decode(hexs).expect("secret hex");
            let arr: [u8; 32] = bytes.try_into().expect("32-byte secret");
            SigningKey::from_bytes(&arr)
        }
        None => {
            use rand_core::OsRng;
            let mut csprng = OsRng;
            SigningKey::generate(&mut csprng)
        }
    };
    let pubkey_hex = hex::encode(signing.verifying_key().to_bytes());
    println!("PUBLIC_KEY_HEX={pubkey_hex}");
    if secret_hex.is_none() {
        println!("PRIVATE_KEY_HEX={}", hex::encode(signing.to_bytes()));
    }

    let catalogue = std::fs::read(&catalogue_path).expect("read catalogue");
    let catalogue_version: String = serde_json::from_slice::<serde_json::Value>(&catalogue)
        .ok()
        .and_then(|v| {
            v.get("catalogue_version")
                .and_then(|x| x.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "1.0.0".into());
    let mut hasher = Sha256::new();
    hasher.update(&catalogue);
    let digest = hasher.finalize();
    let sig = signing.sign(&digest);
    let manifest = serde_json::json!({
        "catalogue_version": catalogue_version.clone(),
        "published_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "schema_version": 1,
        "url": "https://raw.githubusercontent.com/Anand2842/code-bill/main/pricing-catalogue/catalogue.json",
        "sha256": hex::encode(digest),
        "signature": hex::encode(sig.to_bytes()),
        "public_key": pubkey_hex,
        "min_version": "1.0.0"
    });
    let text = serde_json::to_string_pretty(&manifest).unwrap();
    match &manifest_path {
        Some(p) => {
            std::fs::write(p, &text).expect("write manifest");
            println!("manifest written to {p}");
        }
        None => {
            std::io::stdout().write_all(text.as_bytes()).unwrap();
            println!();
        }
    }
}
