#![cfg(feature = "digital-signature")]

//! Pure-Rust signature stack tests: PKCS#12, encrypted PKCS#8, ECDSA P-256,
//! PAdES B-B/B-T/B-LT/LTA, DSS, certificate chain validation, CRL and OCSP.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine;
use next_web_document_pdf::operations::signature::{
    DigitalSignOptions, SignatureCredential, SignatureFormat, verify_signatures,
};
use next_web_document_pdf::{
    DssData, PdfProcessor, RevocationStatus, SignatureVerifyOptions,
    verify_signatures_with_options,
};

fn base_pdf() -> Vec<u8> {
    fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/example.pdf")).unwrap()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "next-web-sig-{tag}-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn openssl(args: &[&str]) -> Output {
    Command::new("openssl").args(args).output().expect("openssl should be available")
}

fn openssl_ok(args: &[&str]) {
    let output = openssl(args);
    assert!(
        output.status.success(),
        "openssl {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn s(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn pem_to_der(path: &Path) -> Vec<u8> {
    let pem = fs::read_to_string(path).unwrap();
    let mut collecting = false;
    let mut body = String::new();
    for line in pem.lines() {
        if line.contains("BEGIN CERTIFICATE") {
            collecting = true;
            continue;
        }
        if line.contains("END CERTIFICATE") {
            break;
        }
        if collecting {
            body.push_str(line.trim());
        }
    }
    base64::engine::general_purpose::STANDARD.decode(body).unwrap()
}

fn self_signed(dir: &Path, name: &str, extra: &[&str]) -> (PathBuf, PathBuf) {
    let key = dir.join(format!("{name}.key"));
    let cert = dir.join(format!("{name}.pem"));
    let mut args = vec![
        "req".to_string(),
        "-x509".to_string(),
        "-newkey".to_string(),
        "rsa:2048".to_string(),
        "-nodes".to_string(),
        "-keyout".to_string(),
        s(&key),
        "-out".to_string(),
        s(&cert),
        "-days".to_string(),
        "30".to_string(),
        "-subj".to_string(),
        format!("/CN={name}"),
    ];
    for item in extra {
        args.push("-addext".to_string());
        args.push((*item).to_string());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    openssl_ok(&refs);
    (cert, key)
}

fn sign_with(credential: SignatureCredential, format: SignatureFormat) -> Vec<u8> {
    PdfProcessor::from_bytes(&base_pdf())
        .unwrap()
        .digital_sign(DigitalSignOptions {
            credential,
            format,
            ..Default::default()
        })
        .unwrap()
        .into_bytes()
}

fn trim_der(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() < 2 || bytes[0] != 0x30 {
        return bytes.to_vec();
    }
    let (header_len, content_len) = if bytes[1] & 0x80 == 0 {
        (2usize, bytes[1] as usize)
    } else {
        let count = (bytes[1] & 0x7F) as usize;
        let mut value = 0usize;
        for byte in &bytes[2..2 + count] {
            value = (value << 8) | usize::from(*byte);
        }
        (2 + count, value)
    };
    bytes[..header_len + content_len].to_vec()
}

// ---------------------------------------------------------------------------
// Credentials: PKCS#12, encrypted PKCS#8, ECDSA
// ---------------------------------------------------------------------------

#[test]
fn pkcs12_encrypted_key_and_ecdsa_credentials() {
    let dir = temp_dir("cred");
    let (cert, key) = self_signed(&dir, "rsa-test", &[]);

    // PKCS#12 (OpenSSL 3 default: PBES2 AES-256-CBC + HMAC-SHA256 MAC).
    let p12 = dir.join("bundle.p12");
    openssl_ok(&[
        "pkcs12",
        "-export",
        "-out",
        &s(&p12),
        "-inkey",
        &s(&key),
        "-in",
        &s(&cert),
        "-passout",
        "pass:secret",
    ]);
    let signed = sign_with(
        SignatureCredential::Pkcs12 {
            path: p12.clone(),
            password: "secret".to_string(),
        },
        SignatureFormat::Pkcs7Detached,
    );
    let sigs = verify_signatures(&signed).unwrap();
    assert!(sigs[0].valid, "pkcs12 signature invalid: {:?}", sigs[0].error);

    let wrong = PdfProcessor::from_bytes(&base_pdf())
        .unwrap()
        .digital_sign(DigitalSignOptions {
            credential: SignatureCredential::Pkcs12 {
                path: p12.clone(),
                password: "wrong".to_string(),
            },
            ..Default::default()
        });
    assert!(wrong.is_err(), "wrong PKCS#12 password must fail");

    // Encrypted PKCS#8 private key.
    let encrypted_key = dir.join("enc_key.pem");
    openssl_ok(&[
        "pkcs8",
        "-topk8",
        "-in",
        &s(&key),
        "-out",
        &s(&encrypted_key),
        "-passout",
        "pass:secret",
    ]);
    let signed = sign_with(
        SignatureCredential::Pem {
            cert_path: cert.clone(),
            key_path: encrypted_key.clone(),
            key_password: Some("secret".to_string()),
        },
        SignatureFormat::Pkcs7Detached,
    );
    let sigs = verify_signatures(&signed).unwrap();
    assert!(sigs[0].valid, "encrypted key signature invalid: {:?}", sigs[0].error);
    assert_eq!(sigs[0].signature_algorithm.as_deref(), Some("RSA PKCS#1 v1.5 (SHA-256)"));

    // ECDSA P-256 (SEC1 EC private key).
    let ec_key = dir.join("ec.key");
    let ec_cert = dir.join("ec.pem");
    openssl_ok(&[
        "ecparam",
        "-name",
        "prime256v1",
        "-genkey",
        "-noout",
        "-out",
        &s(&ec_key),
    ]);
    openssl_ok(&[
        "req",
        "-x509",
        "-new",
        "-key",
        &s(&ec_key),
        "-out",
        &s(&ec_cert),
        "-days",
        "30",
        "-subj",
        "/CN=ec-test",
    ]);
    let signed = sign_with(
        SignatureCredential::Pem {
            cert_path: ec_cert.clone(),
            key_path: ec_key.clone(),
            key_password: None,
        },
        SignatureFormat::PadesBaselineB,
    );
    let sigs = verify_signatures(&signed).unwrap();
    assert!(sigs[0].valid, "ECDSA signature invalid: {:?}", sigs[0].error);
    assert_eq!(sigs[0].signature_algorithm.as_deref(), Some("ECDSA (SHA-256)"));
    assert_eq!(sigs[0].pades_level, "B-B");
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// PAdES-LT, DSS and independent OpenSSL verification
// ---------------------------------------------------------------------------

#[test]
fn pades_lt_embeds_dss_and_interoperates_with_openssl() {
    let dir = temp_dir("lt");
    let (cert, key) = self_signed(&dir, "lt-test", &[]);
    let cert_der = pem_to_der(&cert);
    let credential = SignatureCredential::Pem {
        cert_path: cert.clone(),
        key_path: key.clone(),
        key_password: None,
    };

    let signed = sign_with(credential.clone(), SignatureFormat::PadesBaselineLT);
    let options = SignatureVerifyOptions::default().with_trusted_certs(vec![cert_der.clone()]);
    let sigs = verify_signatures_with_options(&signed, &options).unwrap();
    assert!(sigs[0].valid, "{:?}", sigs[0].error);
    assert_eq!(sigs[0].pades_level, "B-LT");
    assert_eq!(sigs[0].chain_trusted, Some(true));
    assert!(sigs[0].has_dss);
    assert_eq!(sigs[0].certificate_chain.len(), 1);

    // DSS structure: catalog /DSS with /Certs and /VRI.
    let doc = lopdf::Document::load_from(signed.as_slice()).unwrap();
    let catalog = doc.catalog().unwrap();
    let dss = catalog.get(b"DSS").unwrap().as_reference().unwrap();
    let dss_dict = doc.get_object(dss).unwrap().as_dict().unwrap();
    assert!(dss_dict.get(b"Certs").is_ok());
    let vri = dss_dict.get(b"VRI").unwrap().as_dict().unwrap();
    assert_eq!(vri.iter().count(), 1, "one VRI entry for the signature");

    // OpenSSL independently verifies our CMS and PAdES signed attributes.
    let mut der_bytes = Vec::new();
    let mut byte_range = Vec::new();
    for object in doc.objects.values() {
        if let Ok(dict) = object.as_dict() {
            if dict.get(b"SubFilter").is_ok() && dict.get(b"Contents").is_ok() {
                if let Ok(lopdf::Object::String(bytes, _)) = dict.get(b"Contents") {
                    der_bytes = trim_der(bytes);
                }
                if let Ok(lopdf::Object::String(bytes, _)) = dict.get(b"ByteRange") {
                    let text = String::from_utf8_lossy(bytes);
                    byte_range = text
                        .split(|ch: char| !ch.is_ascii_digit())
                        .filter(|part| !part.is_empty())
                        .filter_map(|part| part.parse::<usize>().ok())
                        .collect();
                }
            }
        }
    }
    let mut payload = Vec::new();
    payload.extend_from_slice(&signed[byte_range[0]..byte_range[0] + byte_range[1]]);
    payload.extend_from_slice(&signed[byte_range[2]..byte_range[2] + byte_range[3]]);
    let sig_path = dir.join("sig.der");
    let payload_path = dir.join("payload.bin");
    fs::write(&sig_path, &der_bytes).unwrap();
    fs::write(&payload_path, &payload).unwrap();
    let output = openssl(&[
        "cms",
        "-verify",
        "-binary",
        "-inform",
        "DER",
        "-in",
        &s(&sig_path),
        "-content",
        &s(&payload_path),
        "-noverify",
        "-out",
        "/dev/null",
    ]);
    assert!(
        output.status.success(),
        "openssl rejected our CMS: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // `add_dss` post-processes an existing PAdES-B-B signature incrementally.
    let base_signed = sign_with(credential, SignatureFormat::PadesBaselineB);
    let before = verify_signatures(&base_signed).unwrap();
    assert_eq!(before[0].pades_level, "B-B");
    let with_dss = PdfProcessor::from_bytes(&base_signed)
        .unwrap()
        .add_dss(DssData::new())
        .unwrap()
        .into_bytes();
    assert!(with_dss.starts_with(&base_signed), "DSS must be an incremental update");
    let after = verify_signatures(&with_dss).unwrap();
    assert!(after[0].valid, "{:?}", after[0].error);
    assert!(after[0].has_dss);
    assert_eq!(after[0].pades_level, "B-LT");
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Chain validation, CRL and OCSP
// ---------------------------------------------------------------------------

#[test]
fn certificate_chain_trust_and_revocation_crl_ocsp() {
    let dir = temp_dir("chain");
    let ca_dir = dir.join("ca");
    fs::create_dir_all(ca_dir.join("newcerts")).unwrap();
    fs::write(ca_dir.join("index.txt"), "").unwrap();
    fs::write(ca_dir.join("serial"), "1000\n").unwrap();
    fs::write(ca_dir.join("crlnumber"), "1000\n").unwrap();
    let ca_cert = dir.join("ca.pem");
    let ca_key = dir.join("ca.key");
    openssl_ok(&[
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        &s(&ca_key),
        "-out",
        &s(&ca_cert),
        "-days",
        "30",
        "-subj",
        "/CN=TestCA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    ]);
    let config = dir.join("ca.cnf");
    fs::write(
        &config,
        format!(
            "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndir = {}\ndatabase = {}/index.txt\nnew_certs_dir = {}/newcerts\ncertificate = {}\nprivate_key = {}\nserial = {}/serial\ncrlnumber = {}/crlnumber\ndefault_md = sha256\ndefault_days = 365\ndefault_crl_days = 30\npolicy = policy_any\n[ policy_any ]\ncommonName = supplied\n",
            s(&ca_dir),
            s(&ca_dir),
            s(&ca_dir),
            s(&ca_cert),
            s(&ca_key),
            s(&ca_dir),
            s(&ca_dir)
        ),
    )
    .unwrap();
    let leaf_key = dir.join("leaf.key");
    let leaf_csr = dir.join("leaf.csr");
    let leaf_cert = dir.join("leaf.pem");
    openssl_ok(&[
        "req",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        &s(&leaf_key),
        "-out",
        &s(&leaf_csr),
        "-subj",
        "/CN=Leaf",
    ]);
    openssl_ok(&[
        "ca",
        "-batch",
        "-config",
        &s(&config),
        "-in",
        &s(&leaf_csr),
        "-out",
        &s(&leaf_cert),
        "-days",
        "30",
    ]);
    let chain_path = dir.join("chain.pem");
    fs::write(
        &chain_path,
        format!(
            "{}{}",
            fs::read_to_string(&leaf_cert).unwrap(),
            fs::read_to_string(&ca_cert).unwrap()
        ),
    )
    .unwrap();

    // Good CRL + good OCSP before revocation.
    let good_crl_pem = dir.join("good.crl.pem");
    let good_crl = dir.join("good.crl.der");
    openssl_ok(&[
        "ca",
        "-batch",
        "-config",
        &s(&config),
        "-gencrl",
        "-out",
        &s(&good_crl_pem),
    ]);
    openssl_ok(&[
        "crl",
        "-in",
        &s(&good_crl_pem),
        "-outform",
        "DER",
        "-out",
        &s(&good_crl),
    ]);
    let req_der = dir.join("req.der");
    openssl_ok(&[
        "ocsp",
        "-issuer",
        &s(&ca_cert),
        "-cert",
        &s(&leaf_cert),
        "-reqout",
        &s(&req_der),
        "-no_nonce",
    ]);
    let good_ocsp = dir.join("good.ocsp.der");
    let build_ocsp = |output: &Path| {
        openssl_ok(&[
            "ocsp",
            "-index",
            &s(&ca_dir.join("index.txt")),
            "-CA",
            &s(&ca_cert),
            "-rsigner",
            &s(&ca_cert),
            "-rkey",
            &s(&ca_key),
            "-reqin",
            &s(&req_der),
            "-respout",
            &s(output),
            "-ndays",
            "1",
        ]);
    };
    build_ocsp(&good_ocsp);

    let credential = SignatureCredential::Pem {
        cert_path: chain_path,
        key_path: leaf_key.clone(),
        key_password: None,
    };
    let first_signed = sign_with(credential.clone(), SignatureFormat::PadesBaselineB);

    let ca_der = pem_to_der(&ca_cert);
    let trusted = SignatureVerifyOptions::default().with_trusted_certs(vec![ca_der.clone()]);
    let sigs = verify_signatures_with_options(&first_signed, &trusted).unwrap();
    assert!(sigs[0].valid, "{:?}", sigs[0].error);
    assert_eq!(sigs[0].chain_trusted, Some(true));
    assert_eq!(sigs[0].certificate_chain.len(), 2);
    assert!(!sigs[0].certificate_chain[0].is_ca);
    assert!(sigs[0].certificate_chain[1].is_ca);

    // Anchoring at an unrelated CA does not validate the chain.
    let (other_cert, _other_key) = self_signed(&dir, "unrelated-ca", &[]);
    let wrong_anchor =
        SignatureVerifyOptions::default().with_trusted_certs(vec![pem_to_der(&other_cert)]);
    let sigs = verify_signatures_with_options(&first_signed, &wrong_anchor).unwrap();
    assert_eq!(sigs[0].chain_trusted, Some(false));
    assert!(sigs[0].chain_error.is_some());

    // Good CRL / OCSP.
    let mut options = SignatureVerifyOptions::default().with_revocation();
    options.crls = vec![fs::read(&good_crl).unwrap()];
    let sigs = verify_signatures_with_options(&first_signed, &options).unwrap();
    assert_eq!(sigs[0].revocation, RevocationStatus::Good);

    let mut options = SignatureVerifyOptions::default().with_revocation();
    options.ocsp_responses = vec![fs::read(&good_ocsp).unwrap()];
    let sigs = verify_signatures_with_options(&first_signed, &options).unwrap();
    assert_eq!(sigs[0].revocation, RevocationStatus::Good);

    // Revoke the leaf, regenerate CRL + OCSP, then sign a second document.
    openssl_ok(&[
        "ca",
        "-batch",
        "-config",
        &s(&config),
        "-revoke",
        &s(&leaf_cert),
    ]);
    let revoked_crl_pem = dir.join("revoked.crl.pem");
    let revoked_crl = dir.join("revoked.crl.der");
    openssl_ok(&[
        "ca",
        "-batch",
        "-config",
        &s(&config),
        "-gencrl",
        "-out",
        &s(&revoked_crl_pem),
    ]);
    openssl_ok(&[
        "crl",
        "-in",
        &s(&revoked_crl_pem),
        "-outform",
        "DER",
        "-out",
        &s(&revoked_crl),
    ]);
    let revoked_ocsp = dir.join("revoked.ocsp.der");
    build_ocsp(&revoked_ocsp);

    let second_signed = sign_with(credential, SignatureFormat::PadesBaselineB);
    let mut options = SignatureVerifyOptions::default().with_revocation();
    options.crls = vec![fs::read(&revoked_crl).unwrap()];
    let sigs = verify_signatures_with_options(&second_signed, &options).unwrap();
    match &sigs[0].revocation {
        RevocationStatus::Revoked { date, .. } => assert!(date.is_some(), "revocation date expected"),
        other => panic!("expected Revoked, got {other:?}"),
    }

    let mut options = SignatureVerifyOptions::default().with_revocation();
    options.ocsp_responses = vec![fs::read(&revoked_ocsp).unwrap()];
    let sigs = verify_signatures_with_options(&second_signed, &options).unwrap();
    match &sigs[0].revocation {
        RevocationStatus::Revoked { date, .. } => assert!(date.is_some(), "OCSP revocation date expected"),
        other => panic!("expected OCSP Revoked, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// PAdES B-T / B-LT / LTA with a local HTTP TSA (OpenSSL `ts -reply`)
// ---------------------------------------------------------------------------

struct TsaServer {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl TsaServer {
    fn start(dir: PathBuf, config: PathBuf) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let mut index = 0usize;
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        index += 1;
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 4096];
                        let mut header_end = None;
                        let mut content_length = 0usize;
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                        loop {
                            match stream.read(&mut chunk) {
                                Ok(0) => break,
                                Ok(read) => {
                                    buf.extend_from_slice(&chunk[..read]);
                                    if header_end.is_none() {
                                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                            header_end = Some(pos + 4);
                                            let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                                            for line in head.lines() {
                                                if let Some(value) = line.strip_prefix("content-length:") {
                                                    content_length = value.trim().parse().unwrap_or(0);
                                                }
                                            }
                                        }
                                    }
                                    if let Some(he) = header_end {
                                        if buf.len() >= he + content_length {
                                            break;
                                        }
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let he = header_end.unwrap_or(buf.len());
                        let body = &buf[he..buf.len().min(he + content_length)];
                        let query = dir.join(format!("req{index}.tsq"));
                        let reply = dir.join(format!("resp{index}.tsr"));
                        fs::write(&query, body).unwrap();
                        let output = Command::new("openssl")
                            .args(["ts", "-reply", "-config", &s(&config), "-section", "tsa_config1", "-queryfile"])
                            .arg(&query)
                            .arg("-out")
                            .arg(&reply)
                            .output();
                        let response = match output {
                            Ok(out) if out.status.success() => fs::read(&reply).unwrap_or_default(),
                            _ => Vec::new(),
                        };
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/timestamp-reply\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            response.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&response);
                        let _ = stream.flush();
                    }
                    Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://127.0.0.1:{port}/tsa"),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for TsaServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn pades_t_lt_lta_timestamps_with_local_tsa() {
    let dir = temp_dir("tsa");
    let (cert, key) = self_signed(&dir, "signer", &[]);
    let (tsa_cert, tsa_key) = self_signed(
        &dir,
        "tsa",
        &[
            "basicConstraints=critical,CA:FALSE",
            "keyUsage=critical,digitalSignature",
            "extendedKeyUsage=critical,timeStamping",
        ],
    );
    fs::write(dir.join("tsaserial"), "01\n").unwrap();
    let config = dir.join("tsa.cnf");
    let root = s(&dir);
    fs::write(
        &config,
        format!(
            "[ tsa ]\ndefault_tsa = tsa_config1\n[ tsa_config1 ]\ndir = {root}\nserial = $dir/tsaserial\ncrypto_device = builtin\nsigner_cert = $dir/tsa.pem\ncerts = $dir/tsa.pem\nsigner_key = $dir/tsa.key\nsigner_digest = sha256\ndefault_policy = 1.2.3.4.1\nother_policies = 1.2.3.4.5.6\ndigests = sha256\naccuracy = secs:1\nordering = yes\ntsa_name = yes\ness_cert_id_chain = no\ness_cert_id_alg = sha256\n",
        ),
    )
    .unwrap();
    let _ = (&tsa_cert, &tsa_key);

    let server = TsaServer::start(dir.clone(), config);
    let credential = || SignatureCredential::Pem {
        cert_path: cert.clone(),
        key_path: key.clone(),
        key_password: None,
    };

    // PAdES-B-T
    let signed_t = PdfProcessor::from_bytes(&base_pdf())
        .unwrap()
        .digital_sign(DigitalSignOptions {
            credential: credential(),
            format: SignatureFormat::PadesBaselineT,
            tsa_url: Some(server.url.clone()),
            ..Default::default()
        })
        .unwrap()
        .into_bytes();
    let sigs = verify_signatures(&signed_t).unwrap();
    assert!(sigs[0].valid, "{:?}", sigs[0].error);
    assert_eq!(sigs[0].pades_level, "B-T");
    let timestamp = sigs[0].timestamp.as_ref().expect("signature timestamp");
    assert!(timestamp.valid && timestamp.imprint_matches, "{timestamp:?}");
    assert!(timestamp.time.is_some());
    assert_eq!(timestamp.signer_subject.as_deref(), Some("CN=tsa"));

    // B-T without TSA URL must fail early.
    let missing = PdfProcessor::from_bytes(&base_pdf())
        .unwrap()
        .digital_sign(DigitalSignOptions {
            credential: credential(),
            format: SignatureFormat::PadesBaselineT,
            ..Default::default()
        });
    assert!(missing.is_err());

    // PAdES-B-LT (timestamp + DSS)
    let signed_lt = PdfProcessor::from_bytes(&base_pdf())
        .unwrap()
        .digital_sign(DigitalSignOptions {
            credential: credential(),
            format: SignatureFormat::PadesBaselineLT,
            tsa_url: Some(server.url.clone()),
            ..Default::default()
        })
        .unwrap()
        .into_bytes();
    let sigs = verify_signatures(&signed_lt).unwrap();
    assert!(sigs[0].valid, "{:?}", sigs[0].error);
    assert_eq!(sigs[0].pades_level, "B-LT");
    assert!(sigs[0].timestamp.as_ref().unwrap().valid);
    assert!(sigs[0].has_dss);

    // PAdES-LTA: append an RFC 3161 document timestamp incrementally.
    let stamped = PdfProcessor::from_bytes(&signed_lt)
        .unwrap()
        .add_document_timestamp(&server.url)
        .unwrap()
        .into_bytes();
    assert!(stamped.starts_with(&signed_lt));
    let sigs = verify_signatures(&stamped).unwrap();
    assert_eq!(sigs.len(), 2, "signature + document timestamp: {sigs:?}");
    assert!(sigs.iter().all(|sig| sig.valid), "{sigs:?}");
    let doc_ts = sigs.iter().find(|sig| sig.sub_filter == "ETSI.RFC3161").unwrap();
    assert!(doc_ts.timestamp.as_ref().unwrap().valid);
    let signature = sigs.iter().find(|sig| sig.sub_filter == "ETSI.CAdES.detached").unwrap();
    assert_eq!(signature.pades_level, "B-LTA");
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Tamper detection
// ---------------------------------------------------------------------------

#[test]
fn tampered_pdf_fails_signature_verification() {
    let dir = temp_dir("tamper");
    let (cert, key) = self_signed(&dir, "tamper", &[]);
    let signed = sign_with(
        SignatureCredential::Pem {
            cert_path: cert,
            key_path: key,
            key_password: None,
        },
        SignatureFormat::PadesBaselineB,
    );
    let sigs = verify_signatures(&signed).unwrap();
    assert!(sigs[0].valid, "{:?}", sigs[0].error);

    let position = signed
        .windows(5)
        .position(|window| window == b"Hello")
        .expect("example PDF contains Hello");
    let mut tampered = signed.clone();
    tampered[position..position + 5].copy_from_slice(b"Hallo");
    let sigs = verify_signatures(&tampered).unwrap();
    assert!(!sigs[0].valid, "tampered document must not verify");
    assert!(sigs[0].error.is_some());
    let _ = fs::remove_dir_all(&dir);
}
