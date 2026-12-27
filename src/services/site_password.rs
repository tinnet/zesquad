//! The optional shared password in front of the whole app, `SITE_PASSWORD`.
//!
//! A session that gave the right one holds the password's fingerprint, so changing the password
//! (or `APP_KEY`) logs everyone out of it.

use laravel::config::Section;
use laravel::container::singleton;
use laravel::session::Session;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::config::site::Site;

const SESSION_KEY: &str = "site_password";

pub struct SitePassword {
    key: String,
    /// `None` without a password: everyone may enter.
    fingerprint: Option<[u8; 32]>,
}

#[singleton]
async fn site_password(site: Section<Site>) -> laravel::Result<SitePassword> {
    let key = laravel::config().app.key.clone().unwrap_or_default();

    Ok(SitePassword::new(key, site.password()))
}

impl SitePassword {
    fn new(key: String, password: Option<&str>) -> Self {
        let fingerprint = password.map(|password| fingerprint(&key, password));

        Self { key, fingerprint }
    }

    pub fn is_set(&self) -> bool {
        self.fingerprint.is_some()
    }

    /// Whether `given` is the password; the time taken doesn't tell how much of it was right.
    pub fn matches(&self, given: &str) -> bool {
        self.is(&fingerprint(&self.key, given))
    }

    /// Lets a session that gave the password in from now on.
    pub fn admit(&self, session: &Session) -> laravel::Result<()> {
        session.regenerate()?;
        session.put(SESSION_KEY, self.fingerprint);

        Ok(())
    }

    /// Whether a session may enter: it gave today's password, or there's none.
    pub fn admits(&self, session: &Session) -> bool {
        !self.is_set()
            || session
                .get(SESSION_KEY)
                .is_some_and(|given: [u8; 32]| self.is(&given))
    }

    fn is(&self, fingerprint: &[u8; 32]) -> bool {
        self.fingerprint
            .as_ref()
            .is_some_and(|ours| ours.ct_eq(fingerprint).into())
    }
}

fn fingerprint(key: &str, password: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(key)
        .chain_update([0])
        .chain_update(password)
        .finalize()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_password_matches() {
        let password = SitePassword::new("key".to_owned(), Some("correct horse"));

        assert!(password.matches("correct horse"));
        assert!(!password.matches("Correct horse"));
        assert!(!password.matches(""));
    }

    #[test]
    fn another_password_or_key_ends_logins() {
        let given = fingerprint("key", "correct horse");

        assert!(SitePassword::new("key".to_owned(), Some("correct horse")).is(&given));
        assert!(!SitePassword::new("key".to_owned(), Some("battery staple")).is(&given));
        assert!(!SitePassword::new("other".to_owned(), Some("correct horse")).is(&given));
    }
}
