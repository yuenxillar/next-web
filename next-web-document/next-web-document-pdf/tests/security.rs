use std::path::PathBuf;

use next_web_document_pdf::operations::encrypt::{EncryptionAlgorithm, Permissions, PdfEncryptOptions};
use next_web_document_pdf::operations::signature::{
    DigitalSignOptions, SignatureCredential, SignatureFormat, verify_signatures,
};
use next_web_document_pdf::operations::watermark::WatermarkLayout;
use next_web_document_pdf::PdfProcessor;
use lopdf::Document;

fn example_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/example.pdf")
}

#[test]
fn incremental_update_preserves_original_bytes() {
    let original = std::fs::read(example_path()).unwrap();
    let edited = PdfProcessor::from_bytes(&original)
        .unwrap()
        .watermark_text(
            "INCREMENTAL",
            Some("Helvetica"),
            24.0,
            (0.8, 0.1, 0.1),
            WatermarkLayout::centered(),
            0.0,
            0.4,
        )
        .unwrap();

    let incremental = edited.incremental_bytes().unwrap();
    assert!(
        incremental.starts_with(&original),
        "incremental output must keep original bytes verbatim"
    );
    assert!(incremental.len() > original.len());

    let reloaded = PdfProcessor::from_bytes(&incremental).unwrap();
    assert!(reloaded.extract_text().unwrap().contains("Hello"));
    let page_id = reloaded.document().get_pages()[&1];
    let resources = next_web_document_pdf::core::page::page_resources(reloaded.document(), page_id).unwrap();
    assert!(resources.get(b"ExtGState").is_ok(), "watermark should be applied");
    let _ = Document::load_from(incremental.as_slice()).unwrap();
}

#[test]
fn aes128_encryption_with_custom_permissions() {
    let original = std::fs::read(example_path()).unwrap();
    let permissions = Permissions::PRINTABLE | Permissions::COPYABLE_FOR_ACCESSIBILITY;
    let encrypted = PdfProcessor::from_bytes(&original)
        .unwrap()
        .encrypt_with_options(
            PdfEncryptOptions::new("owner-secret", "user-secret")
                .with_algorithm(EncryptionAlgorithm::Aes128)
                .with_permissions(permissions),
        )
        .unwrap()
        .into_bytes()
        .unwrap();

    let doc = Document::load_from(encrypted.as_slice()).unwrap();
    assert!(doc.is_encrypted());

    // Wrong user password must fail to decrypt.
    let wrong = PdfProcessor::from_bytes(&encrypted)
        .unwrap()
        .decrypt("not-the-password");
    assert!(wrong.is_err(), "wrong password should not decrypt");

    let decrypted = PdfProcessor::from_bytes(&encrypted)
        .unwrap()
        .decrypt("user-secret")
        .unwrap();
    assert!(decrypted.extract_text().unwrap().contains("Hello"));
}

#[test]
fn aes256_options_keep_custom_permissions() {
    let original = std::fs::read(example_path()).unwrap();
    let encrypted = PdfProcessor::from_bytes(&original)
        .unwrap()
        .encrypt_with_options(
            PdfEncryptOptions::new("owner", "user")
                .with_algorithm(EncryptionAlgorithm::Aes256)
                .with_permissions(Permissions::PRINTABLE),
        )
        .unwrap()
        .into_bytes()
        .unwrap();
    let doc = Document::load_from(encrypted.as_slice()).unwrap();
    assert!(doc.is_encrypted());
    let decrypted = PdfProcessor::from_bytes(&encrypted)
        .unwrap()
        .decrypt("user")
        .unwrap();
    assert_eq!(decrypted.page_count(), 1);
}

fn create_self_signed_cert(dir: &std::path::Path) -> (PathBuf, PathBuf) {
    let key_path = dir.join("key.pem");
    let cert_path = dir.join("cert.pem");
    let output = std::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
        ])
        .arg(&key_path)
        .arg("-out")
        .arg(&cert_path)
        .args(["-days", "1", "-subj", "/CN=next-web-test"])
        .output()
        .expect("openssl should be available");
    assert!(
        output.status.success(),
        "openssl req failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    (cert_path, key_path)
}

#[cfg(feature = "digital-signature")]
#[test]
fn signs_verifies_and_incrementally_counter_signs() {
    let temp_dir = std::env::temp_dir().join(format!(
        "next-web-pdf-sign-test-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let (cert_path, key_path) = create_self_signed_cert(&temp_dir);

    let base = std::fs::read(example_path()).unwrap();
    let signed = PdfProcessor::from_bytes(&base)
        .unwrap()
        .digital_sign(DigitalSignOptions {
            credential: SignatureCredential::Pem {
                cert_path: cert_path.clone(),
                key_path: key_path.clone(),
                key_password: None,
            },
            reason: Some("Approval".to_string()),
            location: Some("Shanghai".to_string()),
            signer_name: Some("Alice".to_string()),
            ..DigitalSignOptions::default()
        })
        .unwrap()
        .into_bytes();

    let signatures = verify_signatures(&signed).unwrap();
    assert_eq!(signatures.len(), 1, "one signature expected: {signatures:?}");
    assert!(signatures[0].valid, "signature invalid: {:?}", signatures[0].error);
    assert!(signatures[0].covers_whole_document);
    assert_eq!(signatures[0].signer_name.as_deref(), Some("Alice"));
    assert_eq!(signatures[0].reason.as_deref(), Some("Approval"));
    assert_eq!(signatures[0].sub_filter, "adbe.pkcs7.detached");
    assert_eq!(signatures[0].field_name.as_deref(), Some("Signature1"));

    // Modify the document and append an incremental revision: first signature stays valid.
    let modified = PdfProcessor::from_bytes(&signed)
        .unwrap()
        .add_attachment("notes.txt", "notes.txt", b"post-sign notes", None)
        .unwrap();
    let incremental = modified.incremental_bytes().unwrap();
    assert!(incremental.starts_with(&signed));

    let still_valid = verify_signatures(&incremental).unwrap();
    assert_eq!(still_valid.len(), 1);
    assert!(still_valid[0].valid, "first signature broken: {:?}", still_valid[0].error);

    // Counter-sign incrementally using PAdES baseline B.
    let resigned = PdfProcessor::from_bytes(&incremental)
        .unwrap()
        .digital_sign_incremental(DigitalSignOptions {
            credential: SignatureCredential::Pem {
                cert_path: cert_path.clone(),
                key_path: key_path.clone(),
                key_password: None,
            },
            signer_name: Some("Bob".to_string()),
            format: SignatureFormat::PadesBaselineB,
            ..DigitalSignOptions::default()
        })
        .unwrap()
        .into_bytes();
    assert!(resigned.starts_with(&incremental), "second signature must append incrementally");

    let both = verify_signatures(&resigned).unwrap();
    assert_eq!(both.len(), 2, "two signatures expected: {both:?}");
    assert!(both.iter().all(|sig| sig.valid), "signatures: {both:?}");
    assert!(both.iter().any(|sig| sig.sub_filter == "ETSI.CAdES.detached"));

    let reloaded = PdfProcessor::from_bytes(&resigned).unwrap();
    assert!(reloaded.extract_text().unwrap().contains("Hello"));
    let _ = std::fs::remove_dir_all(&temp_dir);
}
