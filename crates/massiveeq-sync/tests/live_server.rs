//! Two devices syncing through a real sync-server. Skipped unless
//! MASSIVEEQ_SYNC_URL points at one started with DEV_ECHO_CODE=1, e.g.
//! `cd sync-server && npx wrangler dev --var DEV_ECHO_CODE:1`.
use massiveeq_core::Storage;
use massiveeq_sync::{Http, StorageLocal, SyncState, sync};

fn sign_in(url: &str, email: &str, device: &str, dir: &std::path::Path) -> (Storage, SyncState) {
    let mut response = ureq::post(&format!("{url}/v1/auth/start"))
        .send_json(serde_json::json!({ "email": email }))
        .unwrap();
    let body: serde_json::Value = response.body_mut().read_json().unwrap();
    let code = body["code"]
        .as_str()
        .expect("server must echo codes")
        .to_owned();
    let signed = Http::new(url, None)
        .finish_sign_in(email, &code, device)
        .unwrap();
    let storage = Storage::new(dir.join("data"), dir.join("config")).unwrap();
    let mut state = SyncState::new(device);
    state.server = url.to_owned();
    state.email = Some(signed.email);
    state.token = Some(signed.token);
    (storage, state)
}

#[test]
fn two_devices_sync_through_the_server() {
    let Ok(url) = std::env::var("MASSIVEEQ_SYNC_URL") else {
        eprintln!("MASSIVEEQ_SYNC_URL not set; skipping");
        return;
    };
    let email = format!("live-{}@example.com", uuid::Uuid::new_v4());
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a_storage, mut a_state) = sign_in(&url, &email, "PC", a_dir.path());
    let (b_storage, mut b_state) = sign_in(&url, &email, "Phone", b_dir.path());

    let mut library = a_storage.load_library().unwrap();
    let id = a_storage.create_profile(&mut library, "Live").unwrap().id;
    a_storage
        .put_profile(&mut library, &id, "Live", "Preamp: -2 dB\n", -1.5)
        .unwrap();
    std::fs::write(
        a_storage.profile_dir(&id).join("assets/ir.wav"),
        vec![7u8; 300_000],
    )
    .unwrap();

    let mut remote = Http::new(&url, a_state.token.clone());
    let report = sync(
        &mut a_state,
        &mut StorageLocal {
            storage: &a_storage,
        },
        &mut remote,
    )
    .unwrap();
    assert_eq!(report.pushed, 1);

    let mut remote = Http::new(&url, b_state.token.clone());
    let report = sync(
        &mut b_state,
        &mut StorageLocal {
            storage: &b_storage,
        },
        &mut remote,
    )
    .unwrap();
    assert_eq!(report.pulled, 1);
    let library = b_storage.load_library().unwrap();
    assert_eq!(library.profiles[&id].manual_trim_db, -1.5);
    assert_eq!(
        std::fs::read(b_storage.profile_dir(&id).join("assets/ir.wav"))
            .unwrap()
            .len(),
        300_000
    );

    let account = Http::new(&url, b_state.token.clone()).account().unwrap();
    assert_eq!(account.profiles, 1);
    Http::new(&url, a_state.token.clone())
        .delete_account()
        .unwrap();
}

/// TLS with the bundled roots: any HTTPS reply (even an error page) proves
/// the handshake; a network error does not. Needs internet: run with --ignored.
#[test]
#[ignore]
fn tls_handshake_works() {
    match Http::new("https://www.cloudflare.com", Some("x".into())).account() {
        Err(massiveeq_sync::RemoteError::Network(error)) => panic!("TLS failed: {error}"),
        other => eprintln!("reply: {:?}", other.map(|a| a.email)),
    }
}
