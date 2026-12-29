mod expiry;

use expiry::Kind;
pub use expiry::{ExpiryPolicy, ExpiryStore};

mod mail;

pub use mail::{DemoOutbox, Outbox};

mod store;

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, io, sync::Arc};
pub use store::{FileUserStore, UserStore};
use webauthn_rs::prelude::*;

use tokio::sync::Mutex;

pub type SharedAuth<S> = Arc<Mutex<Auth<S>>>;

type Reply = Result<(HeaderMap, Json<Value>), StatusCode>;

fn reply(value: Value) -> Reply {
    Ok((HeaderMap::new(), Json(value)))
}

#[derive(Clone)]
pub struct BrowserPolicy {
    origin: String,
    cookie: String,
}

fn csrf(key: Uuid) -> String {
    // Domain-separated from the bearer token and its database fingerprint.
    let mut hash = openssl::sha::Sha256::new();
    hash.update(b"finpoise-csrf-v1");
    hash.update(key.as_bytes());
    Uuid::from_bytes(hash.finish()[..16].try_into().unwrap()).to_string()
}

impl BrowserPolicy {
    fn check(&self, headers: &HeaderMap, session: Option<Uuid>) -> Result<(), StatusCode> {
        let expected = session.map(csrf).unwrap_or_else(|| "bootstrap".into());
        if headers.get("origin").and_then(|v| v.to_str().ok()) != Some(&self.origin)
            || headers
                .get("sec-fetch-site")
                .is_some_and(|v| v != "same-origin")
            || headers.get("x-finpoise-csrf").and_then(|v| v.to_str().ok()) != Some(&expected)
        {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }

    fn set_cookie(&self, token: &str, seconds: u64) -> Reply {
        let mut headers = HeaderMap::new();
        let value = format!(
            "{}={token}; Path=/api/; Max-Age={seconds}; Secure; HttpOnly; SameSite=Strict",
            self.cookie
        );
        headers.insert("set-cookie", value.parse().map_err(|_| INTERNAL)?);
        Ok((headers, Json(json!({}))))
    }
}

const DENIED: StatusCode = StatusCode::UNAUTHORIZED;

const INTERNAL: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;

#[derive(Clone, Serialize, Deserialize)]
struct Email {
    address: String,
    verified: bool,
}

impl Email {
    fn unverified(address: String) -> Self {
        Self {
            address,
            verified: false,
        }
    }
}

// Read the original nullable email field as well as the new list.
fn read_emails<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Email>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Multiple(Vec<Email>),
        Single(Option<String>),
    }
    Ok(match Stored::deserialize(d)? {
        Stored::Multiple(values) => values,
        Stored::Single(value) => value.into_iter().map(Email::unverified).collect(),
    })
}

#[derive(Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(default, alias = "email", deserialize_with = "read_emails")]
    emails: Vec<Email>,
    id: Uuid,
    keys: Vec<Passkey>,
}

#[derive(Serialize, Deserialize)]
struct Confirmation {
    address: String,
    session: Option<Uuid>,
}

#[derive(Serialize, Deserialize)]
enum Ceremony {
    Discover(DiscoverableAuthentication),
    Register(Uuid, Option<String>, Option<Uuid>, PasskeyRegistration),
    Link(Uuid, Uuid, PasskeyAuthentication),
}

/// WebAuthn relying party settings for this deployment.
pub struct AuthConfig {
    pub expiry: ExpiryPolicy,
    pub state: ExpiryStore,
    /// Domain that scopes passkeys, without scheme or port.
    pub rp_id: String,
    /// Human-readable service name shown by passkey providers.
    pub rp_name: String,
    /// Delivery adapter for demo confirmations.
    pub outbox: Arc<dyn Outbox>,
    /// Expected browser origin, including scheme and any non-default port.
    pub origin: Url,
}

pub struct Auth<S> {
    web: Webauthn,
    browser: BrowserPolicy,
    store: S,
    users: Arc<HashMap<Uuid, User>>,
    outbox: Arc<dyn Outbox>,
    expiry: ExpiryPolicy,
    sessions: ExpiryStore,
}

/// Manages passkeys and sessions for Finpoise users.
///
/// Call [`Auth::open`] once at startup with the relying party configuration
/// and a user store. Share the returned handle between the sign-in
/// handler and protected routes. The file store persists passkeys across restarts. Sessions
/// and one-time challenges remain valid until consumed, revoked or expired.
///
/// # Example
///
/// ```no_run
/// use crate::auth::{self, Auth, AuthConfig, FileUserStore};
/// use axum::{middleware, routing::{get, post}, Router};
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let dir = std::path::PathBuf::from(std::env::var("HOME")?)
///     .join(".local/state/finpoise");
/// let store = FileUserStore::open(dir.clone()).await?;
/// let config = AuthConfig {
///     expiry:auth::ExpiryPolicy::default(),
///     state:auth::ExpiryStore::open(dir.join("auth.sqlite3")).await?,
///     outbox: std::sync::Arc::new(auth::DemoOutbox(dir.join("outbox"))),
///     rp_id: "localhost".into(),
///     rp_name: "Finpoise".into(),
///     origin: "http://localhost:3000".parse()?,
/// };
/// let auth = Auth::open(config, store).await?;
///
/// let sessions = auth.lock().await.sessions();
/// let app: Router = Router::new()
///     .route("/api/private", get(|| async { "Signed in" }))
///     .route_layer(middleware::from_fn_with_state(sessions, auth::require))
///     .route("/api/auth", post(auth::handle))
///     .with_state(auth);
/// # Ok(())
/// # }
/// ```
impl<S: UserStore> Auth<S> {
    pub fn sessions(&self) -> (BrowserPolicy, ExpiryStore) {
        (self.browser.clone(), self.sessions.clone())
    }

    pub async fn open(
        config: AuthConfig,
        store: S,
    ) -> Result<SharedAuth<S>, Box<dyn std::error::Error>> {
        config.expiry.validate()?;
        let origin = config.origin.origin().ascii_serialization();
        let web = WebauthnBuilder::new(&config.rp_id, &config.origin)?
            .timeout(config.expiry.ceremony)
            .rp_name(&config.rp_name)
            .build()?;
        let users = store.load().await?;
        Ok(Arc::new(Mutex::new(Self {
            web,
            browser: BrowserPolicy {
                origin,
                cookie: format!(
                    "__Secure-finpoise-{}",
                    config
                        .origin
                        .port_or_known_default()
                        .ok_or("missing origin port")?
                ),
            },
            store,
            users: Arc::new(users),
            outbox: config.outbox,
            expiry: config.expiry,
            sessions: config.state,
        })))
    }

    async fn save(&mut self, user: User) -> io::Result<()> {
        let mut users = (*self.users).clone();
        users.insert(user.id, user);
        let users = Arc::new(users);
        self.store.save(users.clone()).await?;
        self.users = users;
        Ok(())
    }

    async fn issue(&mut self, id: Uuid) -> Reply {
        let token = self.sessions.issue_session(id, self.expiry.session).await?;
        self.browser
            .set_cookie(&token, self.expiry.session.as_secs())
    }

    async fn challenge(&mut self, options: impl Serialize, state: Ceremony) -> Reply {
        let flow = Uuid::new_v4();
        self.sessions
            .insert(Kind::Ceremony, flow, state, self.expiry.ceremony)
            .await?;
        reply(json!({"flow":flow,"options":options}))
    }

    fn by_email(&self, email: Option<&str>) -> Option<&User> {
        self.users.values().find(|u| match email {
            None => u.emails.is_empty(),
            Some(address) => u.emails.iter().any(|e| e.address == address),
        })
    }

    async fn register(&mut self, id: Uuid, email: Option<String>, session: Option<Uuid>) -> Reply {
        let exclude = self
            .users
            .get(&id)
            .map(|u| u.keys.iter().map(|k| k.cred_id().clone()).collect());
        let name = email
            .clone()
            .unwrap_or_else(|| format!("Finpoise {}", &id.to_string()[..8]));
        let (options, state) = self
            .web
            .start_passkey_registration(id, &name, &name, exclude)
            .map_err(|_| INTERNAL)?;
        let mut options = json!(options);
        let selection = &mut options["publicKey"]["authenticatorSelection"];
        selection["residentKey"] = json!("required");
        selection["requireResidentKey"] = json!(true);
        self.challenge(options, Ceremony::Register(id, email, session, state))
            .await
    }

    async fn finish(&mut self, body: Value, session: Option<Uuid>, current: Option<Uuid>) -> Reply {
        let flow = serde_json::from_value::<Uuid>(body["flow"].clone()).map_err(|_| DENIED)?;
        let state: Ceremony = self.sessions.take(Kind::Ceremony, flow).await?;
        let credential = body["credential"].clone();
        match state {
            Ceremony::Register(id, email, expected, state) => {
                let mut user = match expected {
                    None if email.is_some()
                        && self.by_email(email.as_deref()).is_none()
                        && !self.users.contains_key(&id) =>
                    {
                        User {
                            id,
                            emails: email.into_iter().map(Email::unverified).collect(),
                            keys: vec![],
                        }
                    }
                    Some(token) if session == Some(token) && current == Some(id) => {
                        self.users.get(&id).ok_or(DENIED)?.clone()
                    }
                    _ => return Err(DENIED),
                };
                let key = self
                    .web
                    .finish_passkey_registration(
                        &serde_json::from_value(credential).map_err(|_| DENIED)?,
                        &state,
                    )
                    .map_err(|_| DENIED)?;
                if self
                    .users
                    .values()
                    .flat_map(|u| &u.keys)
                    .any(|k| k.cred_id() == key.cred_id())
                {
                    return Err(DENIED);
                }
                user.keys.push(key);
                self.save(user).await.map_err(|_| INTERNAL)?;
                if expected.is_some() {
                    reply(json!({}))
                } else {
                    self.issue(id).await
                }
            }
            Ceremony::Discover(state) => {
                let assertion: PublicKeyCredential =
                    serde_json::from_value(credential).map_err(|_| DENIED)?;
                let (id, credential_id) = self
                    .web
                    .identify_discoverable_authentication(&assertion)
                    .map_err(|_| DENIED)?;
                let key = self
                    .users
                    .get(&id)
                    .and_then(|u| {
                        u.keys
                            .iter()
                            .find(|k| k.cred_id().as_slice() == credential_id)
                    })
                    .ok_or(DENIED)?;
                let result = self
                    .web
                    .finish_discoverable_authentication(
                        &assertion,
                        state,
                        &[DiscoverableKey::from(key)],
                    )
                    .map_err(|_| DENIED)?;
                self.authenticated(id, None, result).await
            }
            Ceremony::Link(id, link, state) => {
                if Some(link) != session || current != Some(id) {
                    return Err(DENIED);
                }
                let result = self
                    .web
                    .finish_passkey_authentication(
                        &serde_json::from_value(credential).map_err(|_| DENIED)?,
                        &state,
                    )
                    .map_err(|_| DENIED)?;
                self.authenticated(id, Some(link), result).await
            }
        }
    }

    async fn authenticated(
        &mut self,
        id: Uuid,
        link: Option<Uuid>,
        result: AuthenticationResult,
    ) -> Reply {
        let mut user = self.users.get(&id).ok_or(DENIED)?.clone();
        let email = user.emails.first().map(|e| e.address.clone());
        let key = user
            .keys
            .iter_mut()
            .find(|k| k.cred_id() == result.cred_id())
            .ok_or(DENIED)?;
        if key.update_credential(&result) == Some(true) {
            self.save(user).await.map_err(|_| INTERNAL)?;
        }
        if link.is_some() {
            self.register(id, email, link).await
        } else {
            self.issue(id).await
        }
    }
}

fn email(body: &Value) -> Result<String, StatusCode> {
    let value = body["email"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let (local, domain) = value.split_once('@').ok_or(StatusCode::BAD_REQUEST)?;
    if local.is_empty()
        || value.len() > 254
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
        || domain.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(value)
}

pub async fn handle<S: UserStore + 'static>(
    State(shared): State<SharedAuth<S>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Reply {
    // Finish writes even if the client disconnects between persistence and cache publication.
    tokio::spawn(dispatch(shared, headers, body))
        .await
        .map_err(|_| INTERNAL)?
}

async fn dispatch<S: UserStore>(shared: SharedAuth<S>, headers: HeaderMap, body: Value) -> Reply {
    let mut a = shared.lock().await;
    let action = body["action"].as_str();
    let identity = a.sessions.lookup(&headers, &a.browser.cookie).await?;
    let session = identity.map(|(token, _)| token);
    let proof_session = if action == Some("status") {
        None
    } else {
        session
    };
    a.browser.check(&headers, proof_session)?;
    // Refresh the user snapshot under the same cross-process lease as any save.
    let _lease = a.store.lease().await.map_err(|_| INTERNAL)?;
    a.users = Arc::new(a.store.load().await.map_err(|_| INTERNAL)?);
    let current = identity.map(|(_, id)| id);
    match action {
        Some("status") => {
            let user = current.and_then(|id| a.users.get(&id));
            reply(
                json!({"csrf":session.map(csrf),"keys":user.map(|u|u.keys.len()),"emails":user.map(|u|&u.emails)}),
            )
        }
        Some(action @ ("setup" | "add_email")) => {
            let address = email(&body)?;
            // Address ownership is checked only after confirmation.
            let request = Uuid::new_v4();
            let ttl = a.expiry.confirmation;
            let registration = action == "setup";
            let code = if registration {
                if session.is_some() {
                    return Err(DENIED);
                }
                a.sessions.issue_otp(request, address.clone(), ttl).await?
            } else {
                let bound = session.ok_or(DENIED)?;
                a.sessions
                    .issue_confirmation(
                        request,
                        Confirmation {
                            address: address.clone(),
                            session: Some(bound),
                        },
                        ttl,
                    )
                    .await?
            };
            let outbox = a.outbox.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || outbox.deliver(request, &address, &code, ttl))
                    .await,
                Ok(Ok(()))
            ) {
                if registration {
                    a.sessions.discard_otp(request).await?;
                } else {
                    let _ = a
                        .sessions
                        .take::<Confirmation>(Kind::Confirmation, request)
                        .await;
                }
                return Err(INTERNAL);
            }
            reply(json!({"request":request,"expires_in":ttl.as_secs(),
                "attempts":if registration{expiry::ATTEMPTS}else{1},
                "resend_after":if registration{expiry::COOLDOWN}else{0}}))
        }
        Some("confirm") => {
            let request =
                serde_json::from_value::<Uuid>(body["request"].clone()).map_err(|_| DENIED)?;
            let code = body["code"].as_str().ok_or(DENIED)?;
            if let Some(id) = current {
                let c: Confirmation = a.sessions.take(Kind::Confirmation, request).await?;
                if c.session != session
                    || !a.sessions.verify_confirmation(code, request).await?
                    || a.by_email(Some(&c.address)).is_some()
                {
                    return Err(DENIED);
                }
                let mut user = a.users.get(&id).ok_or(DENIED)?.clone();
                user.emails.push(Email::unverified(c.address));
                a.save(user).await.map_err(|_| INTERNAL)?;
                reply(json!({}))
            } else {
                let address = a.sessions.redeem_otp(request, code).await?.ok_or(DENIED)?;
                if a.by_email(Some(&address)).is_some() {
                    return Err(DENIED);
                }
                a.register(Uuid::new_v4(), Some(address), None).await
            }
        }
        Some("login") => {
            let (mut options, state) = a
                .web
                .start_discoverable_authentication()
                .map_err(|_| DENIED)?;
            // The explicit sign-in button uses a modal prompt.
            options.mediation = None;
            a.challenge(options, Ceremony::Discover(state)).await
        }
        Some("link") => {
            let id = current.ok_or(DENIED)?;
            let link = session.ok_or(DENIED)?;
            let user = a.users.get(&id).ok_or(DENIED)?;
            let (options, state) = a
                .web
                .start_passkey_authentication(&user.keys)
                .map_err(|_| DENIED)?;
            a.challenge(options, Ceremony::Link(id, link, state)).await
        }
        Some("finish") => a.finish(body, session, current).await,
        Some("logout") => {
            if let Some(token) = session {
                a.sessions.take::<Uuid>(Kind::Session, token).await?;
            }
            a.browser.set_cookie("", 0)
        }
        _ => Err(DENIED),
    }
}

pub async fn require(
    State((browser, sessions)): State<(BrowserPolicy, ExpiryStore)>,
    mut req: Request,
    next: Next,
) -> Response {
    let (key, id) = match sessions.lookup(req.headers(), &browser.cookie).await {
        Ok(Some(identity)) => identity,
        Ok(None) => return DENIED.into_response(),
        Err(e) => return e.into_response(),
    };
    if !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    ) && browser.check(req.headers(), Some(key)).is_err()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    req.extensions_mut().insert(id);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    const COOKIE: &str = "__Secure-finpoise-3000";

    fn with_cookie(headers: &mut HeaderMap, response: HeaderMap) {
        let pair = response["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        headers.insert("cookie", pair.parse().unwrap());
    }

    #[derive(Default)]
    struct Sink(std::sync::Mutex<HashMap<Uuid, String>>);

    impl Outbox for Sink {
        fn deliver(
            &self,
            request: Uuid,
            _: &str,
            code: &str,
            _: std::time::Duration,
        ) -> io::Result<()> {
            self.0.lock().unwrap().insert(request, code.into());
            Ok(())
        }
    }

    fn config() -> AuthConfig {
        AuthConfig {
            expiry: ExpiryPolicy::default(),
            state: ExpiryStore::memory(),
            rp_id: "localhost".into(),
            outbox: Arc::new(Sink::default()),
            rp_name: "Test profile".into(),
            origin: "http://localhost:3000".parse().unwrap(),
        }
    }

    use super::*;

    #[tokio::test]
    async fn failed_write_keeps_sessions_live_and_snapshot_unchanged() {
        struct DelayedStore(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);
        impl UserStore for DelayedStore {
            async fn load(&self) -> io::Result<HashMap<Uuid, User>> {
                Ok(HashMap::from([(
                    Uuid::nil(),
                    User {
                        id: Uuid::nil(),
                        emails: vec![],
                        keys: vec![],
                    },
                )]))
            }
            async fn save(&mut self, _: Arc<HashMap<Uuid, User>>) -> io::Result<()> {
                self.0.notify_one();
                self.1.notified().await;
                Err(io::Error::other("write failed"))
            }
        }
        let started = Arc::new(tokio::sync::Notify::new());
        let resume = Arc::new(tokio::sync::Notify::new());
        let shared = Auth::open(config(), DelayedStore(started.clone(), resume.clone()))
            .await
            .unwrap();
        let mut auth = shared.lock().await;
        let (_, sessions) = auth.sessions();
        let (response, _) = auth.issue(Uuid::nil()).await.unwrap();
        let mut headers = HeaderMap::new();
        with_cookie(&mut headers, response);
        let mut changed = auth.users[&Uuid::nil()].clone();
        changed
            .emails
            .push(Email::unverified("demo@example.test".into()));
        let shared_writer = shared.clone();
        drop(auth);
        let writer = tokio::spawn(async move { shared_writer.lock().await.save(changed).await });
        started.notified().await;
        assert!(sessions.lookup(&headers, COOKIE).await.unwrap().is_some());
        resume.notify_one();
        assert!(writer.await.unwrap().is_err());
        assert!(shared.lock().await.users[&Uuid::nil()].emails.is_empty());
    }

    #[test]
    fn accepts_other_domains_and_rejects_malformed_addresses() {
        assert_eq!(
            email(&json!({"email":" Alex+Demo@Mail.Example.org "})).unwrap(),
            "alex+demo@mail.example.org"
        );
        for invalid in [
            "",
            "a@",
            "@example.org",
            "a@@example.org",
            "a@bad..org",
            "a@-bad.org",
            "a b@example.org",
            "a@b.org\nCc:x",
        ] {
            assert_eq!(
                email(&json!({"email":invalid})),
                Err(StatusCode::BAD_REQUEST)
            );
        }
    }

    #[test]
    fn old_email_migrates_as_unverified() {
        let user: User =
            serde_json::from_value(json!({"id":Uuid::nil(),"keys":[],"email":"old@example.test"}))
                .unwrap();
        assert_eq!(user.emails[0].address, "old@example.test");
        assert!(!user.emails[0].verified);
    }

    fn confirmation(outbox: &Sink, result: &Value) -> Json<Value> {
        let request: Uuid = serde_json::from_value(result["request"].clone()).unwrap();
        let code = outbox.0.lock().unwrap().remove(&request).unwrap();
        Json(json!({"action":"confirm","request":request,"code":code}))
    }

    #[tokio::test]
    async fn challenge_requires_origin_and_is_consumed_even_on_failure() {
        let outbox = Arc::new(Sink::default());
        let auth = Auth::open(
            AuthConfig {
                outbox: outbox.clone(),
                ..config()
            },
            HashMap::new(),
        )
        .await
        .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("origin", "http://localhost:4000".parse().unwrap());
        let setup = Json(json!({"action":"setup","email":"demo@example.org"}));
        assert_eq!(
            handle(State(auth.clone()), headers.clone(), setup.clone())
                .await
                .unwrap_err(),
            StatusCode::FORBIDDEN
        );
        headers.insert("x-finpoise-csrf", "bootstrap".parse().unwrap());
        headers.insert("origin", "http://localhost:3000".parse().unwrap());
        let (_, Json(result)) = handle(State(auth.clone()), headers.clone(), setup)
            .await
            .unwrap();
        let confirm = confirmation(&outbox, &result);
        let (_, Json(result)) = handle(State(auth.clone()), headers.clone(), confirm)
            .await
            .unwrap();
        assert_eq!(
            result["options"]["publicKey"]["authenticatorSelection"]["residentKey"],
            "required"
        );
        assert_eq!(
            result["options"]["publicKey"]["authenticatorSelection"]["userVerification"],
            "required"
        );
        assert_eq!(result["options"]["publicKey"]["rp"]["name"], "Test profile");
        assert_eq!(result["options"]["publicKey"]["rp"]["id"], "localhost");
        let body = Json(json!({"action":"finish","flow":result["flow"],"credential":{}}));
        assert_eq!(
            handle(State(auth.clone()), headers, body)
                .await
                .unwrap_err(),
            DENIED
        );
        assert!(auth
            .lock()
            .await
            .sessions
            .peek::<Ceremony>(
                Kind::Ceremony,
                serde_json::from_value(result["flow"].clone()).unwrap()
            )
            .await
            .is_none());
    }

    #[tokio::test]
    async fn duplicate_registration_is_closed_and_linking_requires_a_live_session() {
        let outbox = Arc::new(Sink::default());
        let auth = Auth::open(
            AuthConfig {
                outbox: outbox.clone(),
                ..config()
            },
            HashMap::new(),
        )
        .await
        .unwrap();
        let id = Uuid::new_v4();
        auth.lock()
            .await
            .save(User {
                id,
                emails: vec![Email::unverified("demo@example.test".into())],
                keys: vec![],
            })
            .await
            .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-finpoise-csrf", "bootstrap".parse().unwrap());
        headers.insert("origin", "http://localhost:3000".parse().unwrap());
        for address in ["demo@example.test", "new@example.test"] {
            let (_, Json(login)) = handle(
                State(auth.clone()),
                headers.clone(),
                Json(json!({"action":"login","email":address})),
            )
            .await
            .unwrap();
            assert_eq!(login["options"]["publicKey"]["allowCredentials"], json!([]));
            let (_, Json(response)) = handle(
                State(auth.clone()),
                headers.clone(),
                Json(json!({"action":"setup","email":address})),
            )
            .await
            .unwrap();
            assert_eq!(response["expires_in"], 600);
            assert!(response["request"].is_string());
            if address.starts_with("demo") {
                let confirm = confirmation(&outbox, &response);
                assert_eq!(
                    handle(State(auth.clone()), headers.clone(), confirm)
                        .await
                        .unwrap_err(),
                    DENIED
                );
            }
        }
        assert_eq!(
            handle(
                State(auth.clone()),
                headers.clone(),
                Json(json!({"action":"link"}))
            )
            .await
            .unwrap_err(),
            DENIED
        );
        let (response, _) = auth.lock().await.issue(id).await.unwrap();
        let anonymous = headers.clone();
        with_cookie(&mut headers, response);
        let (key, _) = auth
            .lock()
            .await
            .sessions
            .lookup(&headers, COOKIE)
            .await
            .unwrap()
            .unwrap();
        headers.insert("x-finpoise-csrf", csrf(key).parse().unwrap());
        let add = Json(json!({"action":"add_email","email":" Other@Example.NET ","verified":true}));
        assert_eq!(
            handle(State(auth.clone()), anonymous, add.clone())
                .await
                .unwrap_err(),
            DENIED
        );
        let (_, Json(result)) = handle(State(auth.clone()), headers.clone(), add)
            .await
            .unwrap();
        let confirm = confirmation(&outbox, &result);
        assert!(auth
            .lock()
            .await
            .by_email(Some("other@example.net"))
            .is_none());
        let _ = handle(State(auth.clone()), headers.clone(), confirm.clone())
            .await
            .unwrap();
        assert_eq!(
            handle(State(auth.clone()), headers.clone(), confirm)
                .await
                .unwrap_err(),
            DENIED
        );
        {
            let a = auth.lock().await;
            let user = a.by_email(Some("other@example.net")).unwrap();
            assert_eq!(user.id, id);
            assert!(!user.emails[1].verified);
        }
        let _ = handle(
            State(auth.clone()),
            headers.clone(),
            Json(json!({"action":"logout"})),
        )
        .await
        .unwrap();
        assert!(auth
            .lock()
            .await
            .sessions
            .lookup(&headers, COOKIE)
            .await
            .unwrap()
            .is_none());
    }
}
