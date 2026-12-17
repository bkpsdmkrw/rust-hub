mod common;

use std::collections::HashMap;
use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub::actions::applications::{
    IssueCredentialInput, issue_credential,
};
use hub::actions::credentials::store_credential;
use hub::crypto::CredentialBox;
use hub::models::application;
use hub::models::integration::{self, NewIntegration};
use hub::models::oauth_user;
use hub::security::identity_jwt::{IDENTITY_TOKEN_TTL_SECS, decode_identity_token};
use hub::security::jwt::decode_app_token;
use laravel::Application;
use laravel::db;
use laravel::http::client::{self, Request as ClientRequest};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

async fn setup_sim_asn_and_corpu() -> laravel::Result<(Uuid, String, String)> {
    hub::seeders::adapters().await?;

    let sim_int = integration::insert(&NewIntegration {
        id: Uuid::now_v7(),
        application_id: None,
        adapter_key: "sim_asn".to_owned(),
        code: "sim-asn".to_owned(),
        name: "SIM-ASN BKPSDM Karawang".to_owned(),
        category: "identity".to_owned(),
        base_url: Some("https://sim-asn.test".to_owned()),
        auth_type: "oauth2_cc".to_owned(),
        status: "active".to_owned(),
        timeout_ms: 15_000,
        retry_policy: json!({ "max": 3, "backoff_ms": [1000, 5000, 30000] }),
        config: json!({
            "client_id": "hub-broker-simasn-client",
            "authorize_path": "/oauth/authorize",
            "token_path": "/oauth/token",
            "userinfo_path": "/api/user",
            "scope": "openid profile email"
        }),
    })
    .await?;

    let crypto_box = CredentialBox::from_config().expect("APP_KEY tersedia di test");
    store_credential(
        &crypto_box,
        sim_int.id,
        "client_secret",
        "sim-asn-broker-secret",
        None,
    )
    .await
    .expect("simpan client_secret SIM-ASN");

    let corpu = application::insert_with_redirect_uris(
        Uuid::now_v7(),
        "corpu",
        "Karawang Corpu",
        "BKPSDM",
        Some("Aplikasi pembelajaran ASN"),
        &["https://corpu.karawangkab.go.id/auth/callback".to_owned()],
    )
    .await?;

    let cred = issue_credential(IssueCredentialInput {
        application_id: corpu.id,
        name: "corpu-sso".to_owned(),
        scopes: vec!["sim-asn:read".to_owned()],
        expires_at: None,
    })
    .await
    .expect("terbitkan kredensial corpu");

    Ok((corpu.id, cred.credential.client_id, cred.client_secret))
}

fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn pkce_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn parse_query_map(url: &str) -> HashMap<String, String> {
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or_default();
    let query = query.split_once('#').map(|(q, _)| q).unwrap_or(query);
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

fn percent_decode(input: &str) -> String {
    let replaced = input.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Ok(hi), Ok(lo)) = (
                u8::from_str_radix(&replaced[i + 1..i + 2], 16),
                u8::from_str_radix(&replaced[i + 2..i + 3], 16),
            )
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[laravel::test(app = common::app)]
async fn oauth_broker_full_pkce_flow_single_use_code_ttl_900s_refresh_and_users_me(
    app: Application,
) -> laravel::Result<()> {
    let (_corpu_id, client_id, client_secret) = setup_sim_asn_and_corpu().await?;

    let client_verifier = "corpu-pkce-verifier-panjang-minimal-43-karakter-xyz123";
    let client_challenge = pkce_s256(client_verifier);
    let client_state = "corpu-state-acak-01";
    let redirect_uri = "https://corpu.karawangkab.go.id/auth/callback";

    // 1. GET /api/v1/oauth/authorize -> 302 ke SIM-ASN
    let auth_res = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={redirect_uri}&response_type=code&state={client_state}&scope=openid%20profile&code_challenge={client_challenge}&code_challenge_method=S256"
        ))
        .await;
    auth_res.assert_status(302);
    let sim_asn_url = auth_res.header("location").unwrap().to_owned();
    assert!(sim_asn_url.starts_with("https://sim-asn.test/oauth/authorize?"));
    let upstream_params = parse_query_map(&sim_asn_url);
    let broker_state = upstream_params
        .get("state")
        .expect("broker state wajib ada")
        .clone();

    let fake = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", |_req: &ClientRequest| {
            client::response().json(json!({
                "token_type": "Bearer",
                "access_token": "simasn-user-tok-77",
                "expires_in": 3600
            }))
        })
        .with("https://sim-asn.test/api/user", |req: &ClientRequest| {
            if req.header("authorization") == Some("Bearer simasn-user-tok-77") {
                client::response().json(json!({
                    "id": "asn-user-77",
                    "email": "budi.asn@karawangkab.go.id",
                    "given_name": "Budi",
                    "family_name": "Santoso",
                    "full_name": "Budi Santoso",
                    "employee_external_id": null
                }))
            } else {
                client::response().status(401)
            }
        });

    // 2. GET /api/v1/auth/callback -> upsert oauth_users + 302 ke redirect_uri dengan code HUB
    let cb_res = app
        .get(format!(
            "/api/v1/auth/callback?code=simasn-code-77&state={broker_state}"
        ))
        .with_cookies_from(&auth_res)
        .await;
    cb_res.assert_status(302);
    drop(fake);

    let client_cb_url = cb_res.header("location").unwrap().to_owned();
    assert!(client_cb_url.starts_with(redirect_uri));
    let cb_params = parse_query_map(&client_cb_url);
    assert_eq!(cb_params.get("state").map(String::as_str), Some(client_state));
    let hub_code = cb_params.get("code").expect("HUB code wajib ada").clone();

    // Verifikasi code disimpan ter-hash SHA-256 (bukan plaintext) dan berlaku <= 5 menit
    let code_hash = sha256_hex(&hub_code);
    let code_row = db::query!(
        "SELECT code_hash, used_at, EXTRACT(EPOCH FROM (expires_at - created_at))::bigint AS ttl_secs
         FROM oauth_authorization_codes
         WHERE code_hash = {code_hash}"
    )
    .select_one()
    .await?
    .expect("baris authorization code terhash harus ada di DB");
    let ttl_secs: i64 = code_row.try_get("ttl_secs")?;
    assert!(ttl_secs > 0 && ttl_secs <= 300);

    // 3. POST /api/v1/oauth/token -> tukar code + client_secret + code_verifier -> token identitas 900s
    let token_res = app
        .post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "authorization_code",
            "client_id": client_id,
            "client_secret": client_secret,
            "code": hub_code,
            "redirect_uri": redirect_uri,
            "code_verifier": client_verifier,
        }))
        .await;
    token_res.assert_ok();
    let token_json = token_res.json();
    let access_token = token_json["data"]["access_token"].as_str().unwrap().to_owned();
    let refresh_token = token_json["data"]["refresh_token"].as_str().unwrap().to_owned();
    assert_eq!(token_json["data"]["token_type"], "Bearer");
    assert_eq!(token_json["data"]["expires_in"], IDENTITY_TOKEN_TTL_SECS);
    assert_eq!(token_json["data"]["scope"], "openid profile");

    // Verifikasi JWT typ = "identity" & TTL = 900s & ditolak oleh decode_app_token
    let now_secs = Timestamp::from(laravel::now()).as_second();
    let claims = decode_identity_token(&access_token, now_secs).expect("identity JWT harus valid");
    assert_eq!(claims.typ, "identity");
    assert_eq!(claims.exp - claims.iat, 900);
    assert!(decode_app_token(&access_token, now_secs).is_err());

    // 4. Code replay sekali pakai -> harus ditolak 400 invalid-grant
    app.post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "authorization_code",
            "client_id": client_id,
            "client_secret": client_secret,
            "code": hub_code,
            "redirect_uri": redirect_uri,
            "code_verifier": client_verifier,
        }))
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-grant",
        );

    // 5. GET /api/v1/users/me -> 200 OK dengan employee_external_id: null dan TANPA role/scope
    let user = oauth_user::find_by_sim_asn_user_id("asn-user-77")
        .await?
        .expect("oauth_user harus sudah terbuat");
    let me_res = app.get("/api/v1/users/me").token(&access_token).await;
    me_res.assert_ok().assert_json(json!({
        "data": {
            "id": user.id,
            "sim_asn_user_id": "asn-user-77",
            "email": "budi.asn@karawangkab.go.id",
            "given_name": "Budi",
            "family_name": "Santoso",
            "full_name": "Budi Santoso",
            "employee_external_id": null,
        }
    }));
    let me_data = &me_res.json()["data"];
    assert!(me_data.get("role").is_none());
    assert!(me_data.get("roles").is_none());
    assert!(me_data.get("scope").is_none());
    assert!(me_data.get("scopes").is_none());

    // 6. Token aplikasi (typ = "app") wajib ditolak pada GET /api/v1/users/me
    let app_tok_res = app
        .post("/api/v1/apps/token")
        .json(json!({
            "grant_type": "client_credentials",
            "client_id": client_id,
            "client_secret": client_secret,
        }))
        .await;
    app_tok_res.assert_ok();
    let app_jwt = app_tok_res.json()["data"]["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    app.get("/api/v1/users/me")
        .token(&app_jwt)
        .await
        .assert_status(401)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-token",
        );

    // 7. Refresh token rotasi & penolakan replay refresh token lama
    let refresh_res = app
        .post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "refresh_token",
            "client_id": client_id,
            "client_secret": client_secret,
            "refresh_token": refresh_token,
        }))
        .await;
    refresh_res.assert_ok();
    let refresh_json = refresh_res.json();
    let new_access = refresh_json["data"]["access_token"].as_str().unwrap().to_owned();
    let new_refresh = refresh_json["data"]["refresh_token"].as_str().unwrap().to_owned();
    assert_eq!(refresh_json["data"]["expires_in"], 900);
    assert_ne!(new_refresh, refresh_token);

    // Replay refresh token lama ditolak
    app.post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "refresh_token",
            "client_id": client_id,
            "client_secret": client_secret,
            "refresh_token": refresh_token,
        }))
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-grant",
        );

    app.get("/api/v1/users/me")
        .token(&new_access)
        .await
        .assert_ok();

    Ok(())
}

#[laravel::test(app = common::app)]
async fn oauth_broker_authorize_redirect_uri_and_parameter_validation(
    app: Application,
) -> laravel::Result<()> {
    let (_corpu_id, _client_id, _client_secret) = setup_sim_asn_and_corpu().await?;
    let registered = "https://corpu.karawangkab.go.id/auth/callback";

    // 1. redirect_uri tidak terdaftar -> 400 Problem Details, JANGAN redirect
    app.get("/api/v1/oauth/authorize?client_id=corpu&redirect_uri=https://evil.example.com/cb&response_type=code&state=s1")
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-redirect-uri",
        );

    // 2. client_id tidak dikenal -> 400 Problem Details, JANGAN redirect
    app.get(format!(
        "/api/v1/oauth/authorize?client_id=unknown-app&redirect_uri={registered}&response_type=code&state=s1"
    ))
    .await
    .assert_status(400)
    .assert_json_path(
        "type",
        "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-client",
    );

    // 3. redirect_uri terdaftar tetapi response_type != "code" -> redirect ke redirect_uri?error=...
    let bad_resp_type = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={registered}&response_type=token&state=st-99"
        ))
        .await;
    bad_resp_type.assert_status(302);
    let loc = bad_resp_type.header("location").unwrap();
    assert!(loc.starts_with(registered));
    let q = parse_query_map(loc);
    assert_eq!(
        q.get("error").map(String::as_str),
        Some("unsupported_response_type")
    );
    assert_eq!(q.get("state").map(String::as_str), Some("st-99"));

    // 4. redirect_uri terdaftar tetapi state kosong -> redirect ke redirect_uri?error=invalid_request
    let empty_state = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={registered}&response_type=code&state="
        ))
        .await;
    empty_state.assert_status(302);
    let q_state = parse_query_map(empty_state.header("location").unwrap());
    assert_eq!(
        q_state.get("error").map(String::as_str),
        Some("invalid_request")
    );

    // 5. redirect_uri terdaftar tetapi PKCE tidak valid -> redirect ke redirect_uri?error=invalid_request
    let bad_pkce = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={registered}&response_type=code&state=st-pkce&code_challenge=abc&code_challenge_method=MD5"
        ))
        .await;
    bad_pkce.assert_status(302);
    let q_pkce = parse_query_map(bad_pkce.header("location").unwrap());
    assert_eq!(
        q_pkce.get("error").map(String::as_str),
        Some("invalid_request")
    );
    assert_eq!(q_pkce.get("state").map(String::as_str), Some("st-pkce"));

    // 6. Callback dengan broker state salah -> 400 invalid-state
    app.get("/api/v1/auth/callback?code=c1&state=wrong-broker-state")
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-state",
        );

    Ok(())
}

#[laravel::test(app = common::app)]
async fn oauth_broker_rejects_pkce_mismatch_and_redirect_uri_mismatch_on_token_exchange(
    app: Application,
) -> laravel::Result<()> {
    let (_corpu_id, client_id, client_secret) = setup_sim_asn_and_corpu().await?;
    let redirect_uri = "https://corpu.karawangkab.go.id/auth/callback";
    let verifier = "verifier-benar-yang-panjang-minimal-empat-puluh-tiga-karakter";
    let challenge = pkce_s256(verifier);

    let auth_res = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={redirect_uri}&response_type=code&state=s-pkce&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .await;
    auth_res.assert_status(302);
    let broker_state = parse_query_map(auth_res.header("location").unwrap())
        .remove("state")
        .unwrap();

    let fake = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", |_req: &ClientRequest| {
            client::response().json(json!({
                "token_type": "Bearer",
                "access_token": "simasn-tok-mismatch",
                "expires_in": 3600
            }))
        })
        .with("https://sim-asn.test/api/user", |_req: &ClientRequest| {
            client::response().json(json!({
                "id": "asn-user-88",
                "email": "siti.asn@karawangkab.go.id",
                "full_name": "Siti Aminah",
                "employee_external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13"
            }))
        });

    let cb_res = app
        .get(format!(
            "/api/v1/auth/callback?code=simasn-c88&state={broker_state}"
        ))
        .with_cookies_from(&auth_res)
        .await;
    cb_res.assert_status(302);
    drop(fake);
    let hub_code = parse_query_map(cb_res.header("location").unwrap())
        .remove("code")
        .unwrap();

    // Wrong code_verifier -> 400 invalid-grant
    app.post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "authorization_code",
            "client_id": client_id,
            "client_secret": client_secret,
            "code": hub_code,
            "redirect_uri": redirect_uri,
            "code_verifier": "verifier-yang-salah-total",
        }))
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-grant",
        );

    // Buat code kedua untuk uji redirect_uri mismatch
    let auth_res2 = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={redirect_uri}&response_type=code&state=s-redir&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .await;
    let broker_state2 = parse_query_map(auth_res2.header("location").unwrap())
        .remove("state")
        .unwrap();
    let fake2 = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", |_req: &ClientRequest| {
            client::response().json(json!({
                "token_type": "Bearer",
                "access_token": "simasn-tok-88",
                "expires_in": 3600
            }))
        })
        .with("https://sim-asn.test/api/user", |_req: &ClientRequest| {
            client::response().json(json!({
                "id": "asn-user-88",
                "email": "siti.asn@karawangkab.go.id",
                "full_name": "Siti Aminah",
                "employee_external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13"
            }))
        });
    let cb_res2 = app
        .get(format!(
            "/api/v1/auth/callback?code=simasn-c88b&state={broker_state2}"
        ))
        .with_cookies_from(&auth_res2)
        .await;
    drop(fake2);
    let hub_code2 = parse_query_map(cb_res2.header("location").unwrap())
        .remove("code")
        .unwrap();

    // redirect_uri tidak cocok -> 400 invalid-grant
    app.post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "authorization_code",
            "client_id": client_id,
            "client_secret": client_secret,
            "code": hub_code2,
            "redirect_uri": "https://corpu.karawangkab.go.id/auth/other",
            "code_verifier": verifier,
        }))
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-grant",
        );

    // Buat code ketiga -> paksa kedaluwarsa -> ditolak 400 invalid-grant
    let auth_res3 = app
        .get(format!(
            "/api/v1/oauth/authorize?client_id=corpu&redirect_uri={redirect_uri}&response_type=code&state=s-exp&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .await;
    let broker_state3 = parse_query_map(auth_res3.header("location").unwrap())
        .remove("state")
        .unwrap();
    let fake3 = client::fake()
        .prevent_stray_requests()
        .with("https://sim-asn.test/oauth/token", |_req: &ClientRequest| {
            client::response().json(json!({
                "token_type": "Bearer",
                "access_token": "simasn-tok-88-exp",
                "expires_in": 3600
            }))
        })
        .with("https://sim-asn.test/api/user", |_req: &ClientRequest| {
            client::response().json(json!({
                "id": "asn-user-88",
                "email": "siti.asn@karawangkab.go.id",
                "full_name": "Siti Aminah",
                "employee_external_id": "4500bb74-4924-40f2-b8e5-e6cbdbee4f13"
            }))
        });
    let cb_res3 = app
        .get(format!(
            "/api/v1/auth/callback?code=simasn-c88c&state={broker_state3}"
        ))
        .with_cookies_from(&auth_res3)
        .await;
    drop(fake3);
    let hub_code3 = parse_query_map(cb_res3.header("location").unwrap())
        .remove("code")
        .unwrap();
    let exp_hash = sha256_hex(&hub_code3);
    db::query!(
        "UPDATE oauth_authorization_codes
         SET expires_at = now() - interval '1 minute'
         WHERE code_hash = {exp_hash}"
    )
    .update()
    .await?;

    app.post("/api/v1/oauth/token")
        .json(json!({
            "grant_type": "authorization_code",
            "client_id": client_id,
            "client_secret": client_secret,
            "code": hub_code3,
            "redirect_uri": redirect_uri,
            "code_verifier": verifier,
        }))
        .await
        .assert_status(400)
        .assert_json_path(
            "type",
            "https://hub.bkpsdm.karawangkab.go.id/errors/invalid-grant",
        );

    Ok(())
}
