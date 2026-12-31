//! Signing in the way Moodle's mobile app does. The user signs in to the site in their browser,
//! which ends on a page with a link for the app, and gives Friday that link. Friday never sees
//! the password.

use anyhow::{Result, bail};
use friday_domain::settings::MoodleSettings;
use md5::{Digest, Md5};

use super::Site;
use crate::accounts::from_base64;

/// What links for Friday start with. No program opens them: the user copies one.
const SCHEME: &str = "friday";

pub struct SignIn {
    site: Site,
    /// Comes back inside the link, mixed with the site's address, so that a link made for
    /// someone else's sign-in isn't accepted.
    passport: String,
}

impl SignIn {
    pub fn begin(settings: &MoodleSettings) -> Result<Self> {
        Ok(Self {
            site: Site::new(&settings.url)?,
            passport: uuid::Uuid::new_v4().simple().to_string(),
        })
    }

    /// The page to open in the browser.
    pub fn address(&self) -> String {
        let path = format!(
            "admin/tool/mobile/launch.php?service=moodle_mobile_app&passport={}&urlscheme={SCHEME}&confirmed=1",
            self.passport
        );
        self.site.page(&path)
    }

    /// The token in what the user pasted: the link, or a token they already have.
    pub fn token(&self, pasted: &str) -> Result<String> {
        let pasted = pasted.trim().trim_matches(['"', '\'', '<', '>']);
        if is_token(pasted) {
            return Ok(pasted.to_string());
        }
        let Some((_, coded)) = pasted.split_once("://token=") else {
            bail!("that isn't the link from Moodle's page; it starts with {SCHEME}://token=");
        };
        let coded = coded.replace("%3D", "=").replace("%2B", "+").replace("%2F", "/");
        let Some(text) = from_base64(&coded).and_then(|bytes| String::from_utf8(bytes).ok()) else {
            bail!("that link isn't complete; copy all of it and try again");
        };
        // <signature>:::<token>, and on some sites :::<another token> that Friday doesn't need.
        let mut parts = text.split(":::");
        let (Some(signature), Some(token)) = (parts.next(), parts.next()) else {
            bail!("that link isn't complete; copy all of it and try again");
        };
        if !self.signatures().any(|expected| expected == signature) {
            bail!("that link is from another sign-in; start again, and use the link from the page that opens");
        }
        if !is_token(token) {
            bail!("Moodle's link has no token in it; try to sign in again");
        }
        Ok(token.to_string())
    }

    /// The site signs with its own idea of its address, which may be the unencrypted one.
    fn signatures(&self) -> impl Iterator<Item = String> {
        let secure = &self.site.0;
        let plain = secure.replacen("https://", "http://", 1);
        [secure.clone(), plain].into_iter().map(|address| {
            let digest = Md5::digest(format!("{address}{}", self.passport));
            digest.iter().map(|byte| format!("{byte:02x}")).collect()
        })
    }
}

fn is_token(text: &str) -> bool {
    text.len() == 32 && text.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn sign_in() -> SignIn {
        SignIn {
            site: Site::new("https://moodle.example").unwrap(),
            passport: "abc".into(),
        }
    }

    // Made with other tools: printf '<md5 of https://moodle.exampleabc>:::<TOKEN>' | base64
    const LINK: &str =
        "friday://token=YTI3MWVlMTI3N2M0ZTI0ODdiOGY4NTJhMmY1ODlmYWQ6OjowMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZg==";
    const LONGER: &str = "friday://token=YTI3MWVlMTI3N2M0ZTI0ODdiOGY4NTJhMmY1ODlmYWQ6OjowMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZjo6Onp6eno=";

    #[test]
    fn the_page_is_moodles_own() {
        let first = SignIn::begin(&MoodleSettings::default()).unwrap();
        let second = SignIn::begin(&MoodleSettings::default()).unwrap();
        assert!(
            first
                .address()
                .starts_with("https://online.upr.edu/admin/tool/mobile/launch.php?service=moodle_mobile_app&passport=")
        );
        assert_ne!(first.address(), second.address());
    }

    #[test]
    fn the_token_is_taken_out_of_the_link() {
        for pasted in [LINK, LONGER, TOKEN, &format!("  \"{LINK}\"\n")] {
            assert_eq!(sign_in().token(pasted).unwrap(), TOKEN, "{pasted}");
        }
        assert_eq!(
            sign_in()
                .token(&LINK.replace('=', "%3D").replacen("%3D", "=", 1))
                .unwrap(),
            TOKEN
        );
    }

    #[test]
    fn other_links_are_refused_without_repeating_them() {
        let mut other = sign_in();
        other.passport = "xyz".into();
        let cut = &LINK[..60];
        for (sign_in, pasted, expected) in [
            (other, LINK, "another sign-in"),
            (sign_in(), cut, "isn't complete"),
            (sign_in(), "https://moodle.example/my", "isn't the link"),
            (sign_in(), "", "isn't the link"),
        ] {
            let err = sign_in.token(pasted).unwrap_err().to_string();
            assert!(err.contains(expected), "{pasted}: {err}");
            assert!(!err.contains(TOKEN) && !err.contains("NDNj"), "{err}");
        }
    }
}
