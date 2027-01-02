//! The encrypted copy in Supabase: what goes into the encryption (`seal`), where the keys are (`vault`),
//! the connection (`server`), and how Friday knows a copied folder (`place`). What's still to be sent is
//! in the database, in `sqlite/cloud.rs`.

pub mod place;
pub mod seal;
pub mod server;
pub mod vault;

/// Makes the role and the tables there. The owner runs it by hand: Friday never has the rights for it.
const SCRIPT: &str = include_str!("setup.sql");

/// What the connection string is saved as in the keychain.
pub const CONNECTION: &str = "supabase";

/// What the passphrase of a copy is saved as while the user takes it over, when this computer has none or
/// another one. It becomes the backups' passphrase after that.
pub const PASSPHRASE_TO_TAKE_OVER: &str = "cloud-passphrase";

/// The script with the password that the user chose for the role, typed twice.
pub fn script_for(password: &str, again: &str) -> anyhow::Result<String> {
    if password.trim() != again.trim() {
        anyhow::bail!("the two aren't the same; type it again");
    }
    script(password.trim())
}

/// The script for the owner to run, with what the server needs to check this password.
pub fn script(password: &str) -> anyhow::Result<String> {
    Ok(SCRIPT.replace("{VERIFIER}", &vault::verifier(password)?))
}
