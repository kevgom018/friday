//! Web push: encrypted for the device (RFC 8291), signed by Friday (RFC 8292), and carried by the push
//! service of whoever made the device (RFC 8030).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::TimeDelta;
use friday_application::notifications::{Delivery, PushService};
use friday_application::ports::{Clock, SecretStore};
use friday_domain::Timestamp;
use friday_domain::devices::RemoteSettings;
use friday_domain::notifications::{Notification, Subscription};
use p256::PublicKey;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use reqwest::{Client, StatusCode, redirect};
use serde_json::{Value, json};

use crate::llm::CONNECT;
use crate::secrets;

/// The keychain's name for the signing key. It has to stay the same: devices take notifications from
/// this key only.
const KEY: &str = "push";
/// Push services want a way to reach whoever sends. This says nothing about the user.
const CONTACT: &str = "mailto:friday@example.com";
/// How long a signature counts. Services refuse more than a day.
const VALID: TimeDelta = TimeDelta::hours(12);
/// Services don't like a new signature for each notification.
const RENEWED_AFTER: TimeDelta = TimeDelta::hours(1);
/// How long the service keeps a notification for a phone that's off.
const KEPT_SECONDS: u32 = 12 * 60 * 60;
const PATIENCE: Duration = Duration::from_secs(10);

struct Pass {
    token: String,
    made_at: Timestamp,
}

pub struct WebPush {
    http: Client,
    secrets: Arc<dyn SecretStore>,
    clock: Arc<dyn Clock>,
    /// Kept once it's known, or macOS could ask about the keychain when nobody is there.
    key: Arc<Mutex<Option<SigningKey>>>,
    /// By service.
    passes: Mutex<HashMap<String, Pass>>,
}

impl WebPush {
    pub fn new(secrets: Arc<dyn SecretStore>, clock: Arc<dyn Clock>) -> Result<Self> {
        let http = Client::builder()
            .connect_timeout(CONNECT)
            .timeout(PATIENCE)
            // Only the service that was checked gets it.
            .redirect(redirect::Policy::none())
            .build()?;
        Ok(Self {
            http,
            secrets,
            clock,
            key: Arc::default(),
            passes: Mutex::default(),
        })
    }

    /// The signing key, made the first time.
    async fn signing_key(&self, settings: &RemoteSettings) -> Result<SigningKey> {
        let (kept, secrets) = (self.key.clone(), self.secrets.clone());
        let variable = settings.push_key_env.clone();
        // Reading it can block while macOS asks the user.
        let read = move || {
            let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(key) = kept.as_ref() {
                return Ok(key.clone());
            }
            let key = find_key(variable.as_deref(), secrets.as_ref())?;
            *kept = Some(key.clone());
            anyhow::Ok(key)
        };
        tokio::task::spawn_blocking(read).await?
    }

    fn pass(&self, service: String, key: &SigningKey) -> String {
        let now = self.clock.now();
        let mut passes = self.passes.lock().unwrap_or_else(PoisonError::into_inner);
        let is_fresh = |pass: &&Pass| {
            let age = now.instant() - pass.made_at.instant();
            age >= TimeDelta::zero() && age < RENEWED_AFTER
        };
        if let Some(pass) = passes.get(&service).filter(is_fresh) {
            return pass.token.clone();
        }
        let token = sign(&service, now, key);
        let pass = Pass {
            token: token.clone(),
            made_at: now,
        };
        passes.insert(service, pass);
        token
    }
}

fn find_key(variable: Option<&str>, secrets: &dyn SecretStore) -> Result<SigningKey> {
    let saved = match secrets::from_environment(variable) {
        Some(key) => Some(key),
        // One that can't be read isn't one without a key: making another would end every notification that
        // devices asked for.
        None => secrets.get(KEY)?,
    };
    match saved {
        Some(text) => {
            let wrong = "the key for notifications is damaged; remove `push` from the keychain and turn them on again";
            let bytes = URL_SAFE_NO_PAD.decode(text.trim()).ok().context(wrong)?;
            SigningKey::from_slice(&bytes).ok().context(wrong)
        }
        None => {
            let mut bytes = [0; 32];
            getrandom::fill(&mut bytes).map_err(|err| anyhow!("no random numbers: {err}"))?;
            // All but a few in 2^256 are keys.
            let key = SigningKey::from_slice(&bytes).context("couldn't make a key; try again")?;
            secrets.set(KEY, &URL_SAFE_NO_PAD.encode(bytes))?;
            Ok(key)
        }
    }
}

fn public(key: &SigningKey) -> String {
    URL_SAFE_NO_PAD.encode(key.verifying_key().to_sec1_point(false).as_bytes())
}

/// A signed note that says whom it's for and until when it counts (a JSON web token).
fn sign(service: &str, now: Timestamp, key: &SigningKey) -> String {
    let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let until = (now.instant() + VALID).timestamp();
    let text = format!(
        "{}.{}",
        part(json!({ "typ": "JWT", "alg": "ES256" })),
        part(json!({ "aud": service, "exp": until, "sub": CONTACT })),
    );
    let signature: Signature = key.sign(text.as_bytes());
    format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

/// WebKit shows this by itself, without any of the page's code (https://webkit.org/blog/16535/). Another
/// with the same tag takes its place.
fn declare(what: Notification, origin: &str) -> String {
    let opens = match what {
        Notification::Welcome => "#/settings",
        Notification::Needed => "#/approvals",
    };
    json!({
        "web_push": 8030,
        "notification": {
            "title": what.title(),
            "body": what.body(),
            "navigate": format!("{origin}/{opens}"),
            "lang": "en",
            "dir": "ltr",
            "tag": "friday",
        },
    })
    .to_string()
}

fn encrypt(to: &Subscription, text: String) -> Result<Vec<u8>> {
    let wrong = "the device's keys for notifications aren't right";
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok().context(wrong);
    let key = PublicKey::from_sec1_bytes(&decode(&to.key)?).ok().context(wrong)?;
    let secret: [u8; 16] = decode(&to.secret)?.try_into().ok().context(wrong)?;
    web_push_native::encrypt(text.into_bytes(), &key, &secret).map_err(|err| anyhow!("couldn't encrypt: {err}"))
}

#[async_trait]
impl PushService for WebPush {
    async fn key(&self, settings: &RemoteSettings) -> Result<String> {
        Ok(public(&self.signing_key(settings).await?))
    }

    async fn send(&self, settings: &RemoteSettings, to: &Subscription, what: Notification) -> Result<Delivery> {
        let origin = settings.address().context("remote access has no address")?;
        let key = self.signing_key(settings).await?;
        let body = encrypt(to, declare(what, origin.origin()))?;
        let pass = self.pass(to.address.service(), &key);
        let answer = self
            .http
            .post(to.address.as_str())
            .header("Authorization", format!("vapid t={pass}, k={}", public(&key)))
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", KEPT_SECONDS)
            .header("Urgency", "high")
            // One that's still on its way is replaced by the next.
            .header("Topic", "friday")
            .body(body)
            .send()
            .await
            // The address is only for Friday and the service.
            .map_err(|err| err.without_url())
            .context("the push service can't be reached")?;
        match answer.status() {
            status if status.is_success() => Ok(Delivery::Done),
            StatusCode::NOT_FOUND | StatusCode::GONE => Ok(Delivery::Gone),
            status => {
                let answer: Value = answer.json().await.unwrap_or_default();
                let is_plain = |reason: &&str| reason.len() < 50 && reason.chars().all(|c| c.is_ascii_alphanumeric());
                let reason = answer["reason"].as_str().filter(is_plain).unwrap_or("no reason");
                bail!("the push service refused it: {status} ({reason})")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use friday_application::ports::SystemClock;
    use friday_domain::devices::DeviceId;
    use friday_domain::notifications::PushAddress;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    use super::*;
    use crate::secrets::MemorySecrets;

    fn push(secrets: &Arc<MemorySecrets>) -> WebPush {
        WebPush::new(secrets.clone(), Arc::new(SystemClock)).unwrap()
    }

    fn settings() -> RemoteSettings {
        RemoteSettings {
            push_key_env: None,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn the_key_stays_the_same_and_is_only_in_the_keychain() {
        let secrets = Arc::new(MemorySecrets::default());
        let first = push(&secrets).key(&settings()).await.unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(&first).unwrap().len(), 65);
        assert_eq!(push(&secrets).key(&settings()).await.unwrap(), first);
        assert_ne!(secrets.get(KEY).unwrap().unwrap(), first);
        // Not replaced without a word.
        secrets.set(KEY, "damaged").unwrap();
        assert!(push(&secrets).key(&settings()).await.is_err());
        assert_eq!(secrets.get(KEY).unwrap().unwrap(), "damaged");
    }

    #[test]
    fn the_signature_is_for_one_service_and_half_a_day() {
        let key = SigningKey::from_slice(&[7; 32]).unwrap();
        let now = Timestamp::parse("2027-01-12T10:00:00Z").unwrap();
        let token = sign("https://web.push.apple.com", now, &key);
        let (text, signature) = token.rsplit_once('.').unwrap();
        let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap();
        VerifyingKey::from(&key).verify(text.as_bytes(), &signature).unwrap();
        let claims = URL_SAFE_NO_PAD.decode(text.split_once('.').unwrap().1).unwrap();
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 1_799_748_000 + 12 * 60 * 60);
    }

    #[test]
    fn a_signature_is_used_again_for_an_hour() {
        struct At(Mutex<Timestamp>);
        impl Clock for At {
            fn now(&self) -> Timestamp {
                *self.0.lock().unwrap()
            }
        }
        let clock = Arc::new(At(Mutex::new(Timestamp::parse("2027-01-12T10:00:00Z").unwrap())));
        let push = WebPush::new(Arc::new(MemorySecrets::default()), clock.clone()).unwrap();
        let key = SigningKey::from_slice(&[7; 32]).unwrap();
        let first = push.pass("https://a.push.apple.com".into(), &key);
        assert_ne!(push.pass("https://b.push.apple.com".into(), &key), first);
        *clock.0.lock().unwrap() = Timestamp::parse("2027-01-12T10:59:00Z").unwrap();
        assert_eq!(push.pass("https://a.push.apple.com".into(), &key), first);
        *clock.0.lock().unwrap() = Timestamp::parse("2027-01-12T11:00:00Z").unwrap();
        assert_ne!(push.pass("https://a.push.apple.com".into(), &key), first);
    }

    #[test]
    fn only_the_device_can_read_it() {
        let device = p256::SecretKey::from_slice(&[9; 32]).unwrap();
        let to = Subscription {
            device: DeviceId::new(),
            address: PushAddress::parse("https://web.push.apple.com/x", None).unwrap(),
            key: URL_SAFE_NO_PAD.encode(device.public_key().to_sec1_bytes()),
            secret: URL_SAFE_NO_PAD.encode([3; 16]),
        };
        let sealed = encrypt(&to, declare(Notification::Needed, "https://mac.example")).unwrap();
        let opened = web_push_native::decrypt(sealed, &device, &[3; 16]).unwrap();
        let opened: Value = serde_json::from_slice(&opened).unwrap();
        assert_eq!(opened["web_push"], 8030);
        assert_eq!(opened["notification"]["navigate"], "https://mac.example/#/approvals");

        for (key, secret) in [
            ("", &to.secret),
            ("AAAA", &to.secret),
            (to.key.as_str(), &String::new()),
        ] {
            let wrong = Subscription {
                key: key.into(),
                secret: secret.clone(),
                ..to.clone()
            };
            assert!(encrypt(&wrong, String::new()).is_err());
        }
    }
}
