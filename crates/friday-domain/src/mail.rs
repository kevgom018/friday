//! **Mail** that Friday reads. An email can open the user's other accounts: it may hold a sign-in
//! code or a link that resets a password. Those are hidden when an [`Email`] is made, so no part
//! of Friday, and no model, ever has them.

use anyhow::{Result, bail};
use chrono::NaiveDate;
use url::Url;

use crate::shared::Timestamp;

const LONGEST_TEXT: usize = 20_000;
const LONGEST_HEADER: usize = 300;
const MOST_FOUND: usize = 25;
const DEFAULT_FOUND: usize = 10;

/// What to look for. Everything given has to match; with nothing given, it's the latest mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailQuery {
    words: Vec<String>,
    /// Part of the sender's name or address.
    from: Option<String>,
    pub unread: bool,
    /// From this day on.
    pub since: Option<NaiveDate>,
    /// Up to this day, included.
    pub until: Option<NaiveDate>,
    most: usize,
}

impl MailQuery {
    pub fn new(words: &str, from: Option<&str>, most: Option<usize>) -> Result<Self> {
        let words = plain_words(words);
        let from = from
            .map(|from| plain_words(from).join(" "))
            .filter(|from| !from.is_empty());
        if words.len() > 20 {
            bail!("too many words to look for; use a few");
        }
        Ok(Self {
            words,
            from,
            most: most.unwrap_or(DEFAULT_FOUND).clamp(1, MOST_FOUND),
            ..Self::default()
        })
    }

    /// Without anything that a mail service could take for a command.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    pub fn from(&self) -> Option<&str> {
        self.from.as_deref()
    }

    pub fn most(&self) -> usize {
        self.most
    }
}

/// Services have search languages of their own (`in:trash`, `OR`, quotes). Only words are left.
fn plain_words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '@' | '.' | '_' | '-' | '+')))
        .map(|word| word.trim_matches(['-', '+', '.']))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether what the user knows of a sender is in how the email writes them, such as `ana diaz` in
/// `Ana Díaz <ana@upr.edu>`.
pub fn is_from(wanted: &str, sender: &str) -> bool {
    let sender = folded(sender);
    folded(wanted).split(' ').all(|word| sender.contains(word))
}

/// Whether all the words are somewhere in the text, whatever their capitals and accents.
pub fn has_words(words: &[String], text: &str) -> bool {
    let text = folded(text);
    words.iter().all(|word| text.contains(&folded(word)))
}

/// An email as its service sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedEmail {
    pub id: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub at: Timestamp,
    pub unread: bool,
    /// All of it, or its first words.
    pub text: String,
    /// Where the user can open it.
    pub link: Option<String>,
}

/// An email without anything that signs in to an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email {
    email: ReceivedEmail,
    is_hidden: bool,
}

impl std::ops::Deref for Email {
    type Target = ReceivedEmail;
    fn deref(&self) -> &ReceivedEmail {
        &self.email
    }
}

impl Email {
    /// If it looks like a sign-in code, a password reset or a sign-in link, only who sent it, and
    /// when, is kept. In the others, long addresses are cut: they can sign in too, or say who
    /// clicked.
    pub fn new(mut email: ReceivedEmail) -> Self {
        let is_hidden = signs_in(&email.subject, &email.text);
        if is_hidden {
            email.subject = "(hidden)".into();
            email.text =
                "(Hidden: it looks like a sign-in code, a password reset or a sign-in link. Open it in your mail.)"
                    .into();
        } else {
            email.subject = shortened(&with_short_addresses(&email.subject), LONGEST_HEADER);
            email.text = shortened(&with_short_addresses(&email.text), LONGEST_TEXT);
        }
        email.from = shortened(&email.from, LONGEST_HEADER);
        email.to = shortened(&email.to, LONGEST_HEADER);
        Self { email, is_hidden }
    }

    pub fn is_hidden(&self) -> bool {
        self.is_hidden
    }
}

/// In English and Spanish, without accents. Better to hide one too many: the user can open it in
/// their mail.
const SAYS_SO: &[&str] = &[
    // Codes
    "verification code",
    "security code",
    "login code",
    "log-in code",
    "sign-in code",
    "sign in code",
    "access code",
    "authentication code",
    "authorization code",
    "one-time",
    "one time code",
    "one time pass",
    "passcode",
    "two-factor",
    "two factor",
    "2-step verification",
    "two-step verification",
    "your code is",
    "codigo de verificacion",
    "codigo de seguridad",
    "codigo de acceso",
    "codigo de autenticacion",
    "codigo de confirmacion",
    "codigo de inicio de sesion",
    "codigo de un solo uso",
    "contrasena de un solo uso",
    "contrasena temporal",
    "temporary password",
    "clave temporal",
    "codigo es",
    // Resets
    "reset your password",
    "reset password",
    "password reset",
    "reset the password",
    "reset my password",
    "create a new password",
    "set a new password",
    "set your password",
    "recover your account",
    "account recovery",
    "restablecer contrasena",
    "restablecer tu contrasena",
    "restablecer su contrasena",
    "restablecer la contrasena",
    "restablece tu contrasena",
    "restablezca su contrasena",
    "restablecimiento de contrasena",
    "restablecimiento de la contrasena",
    "recuperar tu cuenta",
    "recuperar su cuenta",
    "recupera tu cuenta",
    "nueva contrasena",
    // Links
    "magic link",
    "sign-in link",
    "sign in link",
    "login link",
    "log-in link",
    "verify your email",
    "confirm your email",
    "verify your account",
    "confirm your account",
    "activate your account",
    "enlace de inicio de sesion",
    "enlace para iniciar sesion",
    "enlace magico",
    "verifica tu correo",
    "verifique su correo",
    "confirma tu correo",
    "confirme su correo",
    "verifica tu cuenta",
    "confirma tu cuenta",
    "activa tu cuenta",
    "active su cuenta",
];

const NAMES_A_CODE: &[&str] = &["code", "codigo", "otp", "pin", "clave", "token"];
/// How many words apart a code and its name can be: "482 913 is your Acme code".
const NEARBY: usize = 8;

fn signs_in(subject: &str, text: &str) -> bool {
    let whole = folded(&format!("{subject}\n{text}"));
    if SAYS_SO.iter().any(|phrase| whole.contains(phrase)) {
        return true;
    }
    let words: Vec<&str> = whole
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let codes: Vec<usize> = (0..words.len()).filter(|&at| is_code(&words, at)).collect();
    words
        .iter()
        .enumerate()
        .any(|(at, word)| NAMES_A_CODE.contains(word) && codes.iter().any(|code| code.abs_diff(at) <= NEARBY))
}

/// Four to eight digits, or two groups of three, but not a year.
fn is_code(words: &[&str], at: usize) -> bool {
    let digits = |word: &str| word.chars().all(|c| c.is_ascii_digit());
    let word = words[at];
    let is_year = word.len() == 4 && (word.starts_with("19") || word.starts_with("20"));
    let in_two_groups = || word.len() == 3 && words.get(at + 1).is_some_and(|next| next.len() == 3 && digits(next));
    digits(word) && !is_year && ((4..=8).contains(&word.len()) || in_two_groups())
}

/// Lowercase, in one line, without accents or characters that can't be seen (which could hide a
/// phrase from us and not from a reader).
fn folded(text: &str) -> String {
    let letters: String = text
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'á' | 'à' => Some('a'),
            'é' => Some('e'),
            'í' => Some('i'),
            'ó' => Some('o'),
            'ú' | 'ü' => Some('u'),
            'ñ' => Some('n'),
            '\u{2010}'..='\u{2014}' => Some('-'),
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}' => None,
            // Accents as characters of their own.
            '\u{300}'..='\u{36f}' => None,
            c => Some(c),
        })
        .collect();
    letters.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cuts what follows `?` or `#` from every web address, and any long random part of its path.
fn with_short_addresses(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = next_address(rest) {
        kept.push_str(&rest[..start]);
        let address = &rest[start..];
        let end = address
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | ')' | ']' | '}' | '|'))
            .unwrap_or(address.len());
        kept.push_str(&short_address(&address[..end]));
        rest = &address[end..];
    }
    kept.push_str(rest);
    kept
}

fn next_address(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    ["http://", "https://"]
        .iter()
        .filter_map(|start| lower.find(start))
        .min()
}

fn short_address(address: &str) -> String {
    let Ok(url) = Url::parse(address) else {
        return "(an address)".into();
    };
    let mut short = format!("{}://{}", url.scheme(), url.host_str().unwrap_or_default());
    if let Some(port) = url.port() {
        short.push_str(&format!(":{port}"));
    }
    let mut was_cut = url.query().is_some() || url.fragment().is_some() || !url.username().is_empty();
    for part in url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
    {
        if looks_random(part) {
            was_cut = true;
            break;
        }
        short.push('/');
        short.push_str(part);
    }
    if was_cut {
        short.push('…');
    }
    short
}

fn looks_random(part: &str) -> bool {
    let has = |test: fn(char) -> bool| part.chars().any(test);
    let mixed = has(|c| c.is_ascii_digit()) && has(|c| c.is_ascii_alphabetic());
    // Words joined with hyphens, as in most titles, aren't random.
    let longest = part.split(['-', '_', '.']).map(str::len).max().unwrap_or(0);
    part.len() > 80 || (longest >= 16 && (mixed || longest >= 30)) || uuid::Uuid::parse_str(part).is_ok()
}

fn shortened(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}… (cut short)", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn email(subject: &str, text: &str) -> Email {
        Email::new(ReceivedEmail {
            id: "1".into(),
            from: "Acme <no-reply@acme.example>".into(),
            to: "me@example.com".into(),
            subject: subject.into(),
            at: Timestamp::parse("2027-01-01T00:00:00Z").unwrap(),
            unread: true,
            text: text.into(),
            link: None,
        })
    }

    #[test]
    fn what_signs_in_is_hidden() {
        for (subject, text) in [
            ("Your Acme verification code", "It's 482913."),
            ("482913 is your Acme code", "Don't share it."),
            ("Hola", "Tu código de verificación es 4829"),
            ("Tu CO\u{301}DIGO", "Usa 482-913 para entrar"),
            ("Welcome", "Your pin: 4 8 2 9 or 91827"),
            ("Reset your password", "Click https://acme.example/r/abc"),
            ("Aviso", "Para restablecer su contraseña, oprima aquí"),
            ("Your ma\u{200b}gic li\u{ad}nk", "Click to continue"),
            ("Bienvenido", "Verifica\ntu   correo aquí"),
        ] {
            let email = email(subject, text);
            assert!(email.is_hidden(), "{subject}: {text}");
            for secret in ["4829", "482913", "acme.example/r", "91827"] {
                assert!(!email.subject.contains(secret) && !email.text.contains(secret));
            }
            assert_eq!(email.from, "Acme <no-reply@acme.example>");
        }
    }

    #[test]
    fn ordinary_mail_is_not() {
        for (subject, text) in [
            (
                "Matrícula 2027",
                "El curso MATE3031 empieza el 15 de enero de 2027 en el salón 104.",
            ),
            ("Code of conduct 2027", "Please read the new code before class."),
            ("Order 48291375 shipped", "It arrives on Tuesday."),
            ("Meeting", "Call me at 787 555 0100 before noon"),
            ("Password tips", "Never share your password with anyone."),
        ] {
            assert!(!email(subject, text).is_hidden(), "{subject}: {text}");
        }
    }

    #[test]
    fn addresses_lose_what_could_sign_in() {
        for (address, expected) in [
            ("https://upr.edu/calendario/2027", "https://upr.edu/calendario/2027"),
            ("https://a.example/go?token=abc#x", "https://a.example/go…"),
            ("https://a.example/u/9f8a7b6c5d4e3f2a1b/x", "https://a.example/u…"),
            ("https://me:pw@a.example/", "https://a.example…"),
            (
                "https://a.example/how-to-register-for-spring-courses-2027",
                "https://a.example/how-to-register-for-spring-courses-2027",
            ),
        ] {
            let text = format!("See <{address}>, ok?");
            assert_eq!(email("Hi", &text).text, format!("See <{expected}>, ok?"));
        }
    }

    #[test]
    fn a_query_is_only_words() {
        let query = MailQuery::new("in:trash \"final exam\" -OR (beca)", Some("prof@upr.edu"), Some(900)).unwrap();
        assert_eq!(query.words(), ["in", "trash", "final", "exam", "OR", "beca"]);
        assert_eq!(query.from(), Some("prof@upr.edu"));
        assert_eq!(query.most(), MOST_FOUND);
        assert!(MailQuery::new("", None, None).unwrap().words().is_empty());
    }

    #[test]
    fn a_sender_is_found_by_part_of_their_name_or_address() {
        let ana = "Ana M. Díaz <ana.diaz@upr.edu>";
        for wanted in ["ana", "diaz ANA", "upr.edu", "ana.diaz@upr.edu", "Díaz"] {
            assert!(is_from(wanted, ana), "{wanted}");
        }
        assert!(!is_from("ana ortiz", ana));
        let words = ["matricula".to_string(), "ANA".into()];
        assert!(has_words(&words, "La Matri\u{301}cula\nde Ana"));
        assert!(!has_words(&words, "La matrícula") && has_words(&[], ""));
    }

    #[test]
    fn long_mail_is_cut() {
        let long = email("Hi", &"palabra ".repeat(10_000));
        assert!(long.text.ends_with("(cut short)") && long.text.chars().count() < LONGEST_TEXT + 20);
    }
}
