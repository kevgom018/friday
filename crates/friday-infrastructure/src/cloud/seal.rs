//! How the records are encrypted before they leave. The ciphers are the RustCrypto crates' and `age`;
//! what's here is only what goes into them. docs/decisions/0047-an-encrypted-copy-in-supabase.md says
//! why, and what it protects against. Changing anything here makes a copy unreadable: that needs another
//! `FORMAT`.

use age::secrecy::SecretString;
use anyhow::{Context, Result, anyhow, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use friday_domain::backups::Passphrase;
use friday_domain::cloud::{CopyId, DataKey, Head, Problem, ProblemKind, Record, Token};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

/// Which version of all this a copy is in.
pub const FORMAT: u32 = 1;

/// Lengths are rounded up to this, so they say less about what's inside.
const ROUND: usize = 256;
const NONCE: usize = 24;

/// How much work each guess at the passphrase takes, as for a backup: about a second and 256 MB.
const WORK: u8 = 18;
/// Room for a later Friday to ask for more. Whoever controls the server could ask for anything: each step
/// doubles the memory, and this is 1 GB.
const MOST_WORK: u8 = 20;

pub type Name = [u8; 32];
pub type Hash = [u8; 32];

pub fn hash(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

/// Seals and opens the records of one copy.
pub struct Sealer {
    copy: CopyId,
    records: XChaCha20Poly1305,
    heads: XChaCha20Poly1305,
    names: Hash,
}

impl Sealer {
    pub fn new(key: &DataKey, copy: CopyId) -> Self {
        // A key for each purpose, and others for each copy.
        let derived = Hkdf::<Sha256>::new(Some(copy.to_string().as_bytes()), key.reveal());
        let derive = |purpose: &str| {
            let mut out = [0; 32];
            let info = format!("friday-cloud-{FORMAT}/{purpose}");
            derived
                .expand(info.as_bytes(), &mut out)
                .expect("32 bytes is a length that HKDF can give");
            out
        };
        let cipher = |purpose: &str| XChaCha20Poly1305::new(&derive(purpose).into());
        Self {
            copy,
            records: cipher("records"),
            heads: cipher("head"),
            names: derive("names"),
        }
    }

    /// What a record is called on the server, where nobody can tell what it is.
    pub fn name(&self, kind: &str, key: &str) -> Name {
        let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(&self.names).expect("any length is fine");
        mac.update(kind.as_bytes());
        mac.update(&[0]);
        mac.update(key.as_bytes());
        mac.finalize().into_bytes().into()
    }

    /// Which copy, which record and which batch. The cipher checks it without storing it.
    fn place(&self, what: &str, name: &[u8], number: u64) -> Vec<u8> {
        let copy = self.copy.to_string();
        let parts = [
            what.as_bytes(),
            &[0],
            copy.as_bytes(),
            &[0],
            name,
            &number.to_be_bytes(),
        ];
        parts.concat()
    }

    pub fn seal(&self, record: &Record, number: u64) -> Result<(Name, Vec<u8>)> {
        let name = self.name(&record.kind, &record.key);
        let place = self.place("record", &name, number);
        Ok((name, seal(&self.records, &serde_json::to_vec(record)?, &place)?))
    }

    /// Opens a record if it's exactly the one that was sent under this name in this batch.
    pub fn open(&self, name: &[u8], number: u64, sealed: &[u8]) -> Result<Record> {
        let text = open(&self.records, sealed, &self.place("record", name, number))
            .context("a record in the cloud copy was changed, or isn't where it belongs")?;
        let record: Record = serde_json::from_slice(&text).context("a record in the cloud copy makes no sense")?;
        if self.name(&record.kind, &record.key) != name {
            bail!("a record in the cloud copy has another one's name");
        }
        Ok(record)
    }

    pub fn seal_head(&self, head: &Head) -> Result<Vec<u8>> {
        let place = self.place("head", &[], head.number);
        seal(&self.heads, &serde_json::to_vec(head)?, &place)
    }

    /// Opens a copy's head, if it's the one of this batch.
    pub fn open_head(&self, sealed: &[u8], number: u64, token: Token) -> Result<Head> {
        let text = open(&self.heads, sealed, &self.place("head", &[], number))
            .context("the cloud copy's description was changed, or belongs to another moment")?;
        let head: Head = serde_json::from_slice(&text).context("the cloud copy's description makes no sense")?;
        if head.number != number || head.token != token.to_string() {
            bail!("the cloud copy's description belongs to another moment");
        }
        Ok(head)
    }

    pub fn fingerprint(&self) -> Fingerprint {
        let mut hash = Sha256::new();
        hash.update(format!("friday-fingerprint-{FORMAT}"));
        hash.update(self.copy.to_string());
        Fingerprint(hash)
    }

    /// Tells whether a passphrase is the one that was used before, to somebody who has the key.
    pub fn mark(key: &DataKey, passphrase: &Passphrase) -> Vec<u8> {
        let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key.reveal()).expect("any length is fine");
        mac.update(b"friday-passphrase\0");
        mac.update(passphrase.reveal().as_bytes());
        mac.finalize().into_bytes().to_vec()
    }
}

/// The fingerprint of all records, which have to come in the order of their names.
pub struct Fingerprint(Sha256);

impl Fingerprint {
    pub fn add(&mut self, name: &[u8], number: u64, sealed: &Hash) {
        self.0.update(name);
        self.0.update(number.to_be_bytes());
        self.0.update(sealed);
    }

    pub fn finish(self) -> String {
        self.0.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

fn seal(cipher: &XChaCha20Poly1305, text: &[u8], place: &[u8]) -> Result<Vec<u8>> {
    let length = u32::try_from(text.len()).context("a record is too big for the cloud copy")?;
    let mut padded = length.to_be_bytes().to_vec();
    padded.extend_from_slice(text);
    padded.resize(padded.len().next_multiple_of(ROUND), 0);
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|err| anyhow!("the system gave no random bytes: {err}"))?;
    let payload = Payload {
        msg: &padded,
        aad: place,
    };
    let sealed = cipher
        .encrypt(&XNonce::from(nonce), payload)
        .map_err(|_| anyhow!("could not encrypt a record"))?;
    Ok([nonce.as_slice(), &sealed].concat())
}

fn open(cipher: &XChaCha20Poly1305, sealed: &[u8], place: &[u8]) -> Result<Vec<u8>> {
    let (nonce, text) = sealed.split_first_chunk::<NONCE>().context("it isn't whole")?;
    let payload = Payload { msg: text, aad: place };
    let padded = cipher
        .decrypt(&XNonce::from(*nonce), payload)
        .map_err(|_| anyhow!("it doesn't open"))?;
    let (length, text) = padded.split_first_chunk::<4>().context("it isn't whole")?;
    let text = text.get(..u32::from_be_bytes(*length) as usize);
    Ok(text.context("it isn't whole")?.to_vec())
}

pub fn new_key() -> Result<DataKey> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|err| anyhow!("the system gave no random bytes: {err}"))?;
    Ok(DataKey::new(bytes))
}

fn secret(passphrase: &Passphrase) -> SecretString {
    SecretString::from(passphrase.reveal().to_string())
}

/// Encrypts the data key with the passphrase. Slow on purpose.
pub fn wrap(key: &DataKey, passphrase: &Passphrase) -> Result<Vec<u8>> {
    let mut recipient = age::scrypt::Recipient::new(secret(passphrase));
    recipient.set_work_factor(WORK);
    age::encrypt(&recipient, key.reveal()).context("could not encrypt the key")
}

/// Slow on purpose.
pub fn unwrap(wrapped: &[u8], passphrase: &Passphrase) -> Result<DataKey> {
    let mut identity = age::scrypt::Identity::new(secret(passphrase));
    identity.set_max_work_factor(MOST_WORK);
    let key = age::decrypt(&identity, wrapped).map_err(|err| match err {
        age::DecryptError::ExcessiveWork { .. }
        | age::DecryptError::InvalidHeader
        | age::DecryptError::UnknownFormat => {
            anyhow!("the key of the cloud copy was changed")
        }
        _ => anyhow!(Problem::new(
            ProblemKind::Missing,
            "that isn't the passphrase of the cloud copy"
        )),
    })?;
    let key: [u8; 32] = key
        .try_into()
        .map_err(|_| anyhow!("the key of the cloud copy was changed"))?;
    Ok(DataKey::new(key))
}

#[cfg(test)]
mod tests {
    use friday_domain::cloud::{Counts, WriterId};

    use super::*;

    fn record(title: &str) -> Record {
        let row = serde_json::json!({ "id": "a", "title": title });
        Record {
            kind: "tasks".into(),
            key: r#"["a"]"#.into(),
            row: row.as_object().unwrap().clone(),
        }
    }

    #[test]
    fn a_record_opens_only_as_itself() {
        let (key, copy) = (new_key().unwrap(), CopyId::new());
        let sealer = Sealer::new(&key, copy);
        let (name, sealed) = sealer.seal(&record("Read chapter 3"), 7).unwrap();
        assert_eq!(sealer.open(&name, 7, &sealed).unwrap(), record("Read chapter 3"));

        for at in [0, NONCE, sealed.len() - 1] {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(sealer.open(&name, 7, &changed).is_err(), "byte {at}");
        }
        assert!(sealer.open(&name, 7, &sealed[..20]).is_err(), "cut off");
        assert!(sealer.open(&name, 8, &sealed).is_err(), "said to be newer");
        let other = sealer.name("tasks", r#"["b"]"#);
        assert!(sealer.open(&other, 7, &sealed).is_err(), "swapped with another");
        let elsewhere = Sealer::new(&key, CopyId::new());
        assert!(elsewhere.open(&name, 7, &sealed).is_err(), "from another copy");
        let stranger = Sealer::new(&new_key().unwrap(), copy);
        assert!(stranger.open(&name, 7, &sealed).is_err(), "with another key");
    }

    #[test]
    fn nothing_shows_through() {
        let key = new_key().unwrap();
        let sealer = Sealer::new(&key, CopyId::new());
        let (name, one) = sealer.seal(&record("Exam"), 1).unwrap();
        let (_, two) = sealer.seal(&record("Exam"), 1).unwrap();
        assert_ne!(one, two, "the same twice looks different");
        let (_, longer) = sealer.seal(&record("Exam of Calculus II"), 1).unwrap();
        assert_eq!(one.len(), longer.len(), "small differences in length don't show");
        assert_eq!(one.len() % ROUND, NONCE + 16);
        for secret in ["Exam", "tasks", "title"] {
            assert!(!one.windows(secret.len()).any(|part| part == secret.as_bytes()));
        }
        assert_ne!(name, Sealer::new(&key, CopyId::new()).name("tasks", r#"["a"]"#));
        // Where one part ends and the next begins counts.
        assert_ne!(sealer.name("a", "bc"), sealer.name("ab", "c"));
    }

    #[test]
    fn a_head_belongs_to_one_moment() {
        let sealer = Sealer::new(&new_key().unwrap(), CopyId::new());
        let token = Token::new();
        let head = Head {
            number: 4,
            token: token.to_string(),
            writer: WriterId::new().to_string(),
            at: "2027-01-12T07:00:00Z".into(),
            schema: 20,
            friday: "0.1.0".into(),
            counts: Counts::from([("tasks".into(), 2), ("goals".into(), 1)]),
            fingerprint: "00".into(),
        };
        let sealed = sealer.seal_head(&head).unwrap();
        assert_eq!(sealer.open_head(&sealed, 4, token).unwrap(), head);
        assert!(sealer.open_head(&sealed, 5, token).is_err());
        assert!(sealer.open_head(&sealed, 4, Token::new()).is_err());
        // A head isn't a record, even with the same key.
        assert!(sealer.open(&[], 4, &sealed).is_err());
    }

    #[test]
    fn the_fingerprint_changes_with_every_part() {
        let sealer = Sealer::new(&new_key().unwrap(), CopyId::new());
        let of = |records: &[(u8, u64, u8)]| {
            let mut all = sealer.fingerprint();
            for (name, number, sealed) in records {
                all.add(&[*name; 32], *number, &[*sealed; 32]);
            }
            all.finish()
        };
        let whole = of(&[(1, 1, 1), (2, 1, 2)]);
        assert_eq!(whole, of(&[(1, 1, 1), (2, 1, 2)]));
        for other in [
            &[(1, 1, 1)][..],                   // one is missing
            &[(1, 1, 1), (2, 1, 3)],            // changed
            &[(1, 1, 1), (2, 2, 2)],            // another version
            &[(1, 1, 2), (2, 1, 1)],            // swapped
            &[(1, 1, 1), (2, 1, 2), (3, 1, 3)], // one too many
        ] {
            assert_ne!(whole, of(other), "{other:?}");
        }
        let elsewhere = Sealer::new(&new_key().unwrap(), CopyId::new());
        assert_ne!(elsewhere.fingerprint().finish(), sealer.fingerprint().finish());
    }

    /// Whoever controls the server could ask for more memory than this computer has.
    #[test]
    fn a_key_that_asks_for_too_much_work_isnt_tried() {
        let passphrase = Passphrase::typed("seven lazy otters sing").unwrap();
        let mut wrapped = wrap(&DataKey::new([7; 32]), &passphrase).unwrap();
        let end = wrapped.windows(4).position(|four| four == b" 18\n").unwrap();
        wrapped[end + 1..end + 3].copy_from_slice(b"21");
        let refused = unwrap(&wrapped, &passphrase).unwrap_err().to_string();
        assert!(refused.contains("was changed"), "{refused}");
    }

    #[test]
    fn the_passphrase_opens_the_key_and_another_says_so() {
        let key = new_key().unwrap();
        let passphrase = Passphrase::typed("seven lazy otters sing").unwrap();
        let wrapped = wrap(&key, &passphrase).unwrap();
        assert!(unwrap(&wrapped, &passphrase).unwrap() == key);
        let wrong = Passphrase::typed("seven lazy otters sang").unwrap();
        assert!(unwrap(&wrapped, &wrong).unwrap_err().to_string().contains("passphrase"));
        assert!(unwrap(b"something else", &passphrase).is_err());
        assert_eq!(Sealer::mark(&key, &passphrase), Sealer::mark(&key, &passphrase));
        assert_ne!(Sealer::mark(&key, &passphrase), Sealer::mark(&key, &wrong));
    }
}
