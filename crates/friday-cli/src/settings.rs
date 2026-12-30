//! `settings`, `auth` and `config`.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use friday_domain::settings::SettingsRepository;
use friday_infrastructure::secrets;
use friday_infrastructure::settings::TomlSettings;
use friday_protocol::{ClientMessage, DaemonMessage, Settings, SettingsChanges};

use crate::args::{AuthCommand, ConfigCommand, SettingsCommand};
use crate::link::{Link, Place, expect_ok, unexpected};
use crate::render::dim;

pub async fn settings(place: &Place, command: SettingsCommand) -> Result<()> {
    let mut link = Link::open(place).await?;
    let fields = match command {
        SettingsCommand::Show => {
            print(&request(&mut link, ClientMessage::GetSettings).await?);
            return Ok(());
        }
        SettingsCommand::Set(fields) => fields,
    };
    let mut models = BTreeMap::new();
    if let Some(model) = fields.model {
        let provider = match &fields.provider {
            Some(provider) => provider.clone(),
            None => request(&mut link, ClientMessage::GetSettings).await?.default_provider,
        };
        models.insert(provider, model);
    }
    let update = ClientMessage::UpdateSettings(SettingsChanges {
        default_provider: fields.provider,
        models,
        assistant_name: fields.name,
        user_name: fields.user_name,
        persona: fields.persona,
    });
    print(&request(&mut link, update).await?);
    Ok(())
}

async fn request(link: &mut Link, message: ClientMessage) -> Result<Settings> {
    match link.request(message).await? {
        DaemonMessage::Settings { settings } => Ok(settings),
        other => unexpected(other),
    }
}

fn print(settings: &Settings) {
    let origin = if settings.exists {
        settings.location.clone()
    } else {
        format!("built-in defaults; `friday config init` creates {}", settings.location)
    };
    println!("{}", dim(&origin));
    println!("provider    {}", settings.default_provider);
    for provider in &settings.providers {
        let used = if provider.name == settings.default_provider {
            "*"
        } else {
            " "
        };
        println!("  {used} {:<10} {}", provider.name, provider.model);
    }
    println!("name        {}", settings.assistant_name);
    println!("user name   {}", settings.user_name.as_deref().unwrap_or("(not set)"));
    println!("persona     {}", settings.persona.as_deref().unwrap_or("(not set)"));
}

pub async fn auth(place: &Place, command: AuthCommand) -> Result<()> {
    match command {
        AuthCommand::Set { provider } => {
            let key = rpassword::prompt_password(format!("Key for `{provider}` (input hidden): "))?;
            let key = key.trim();
            if key.is_empty() {
                bail!("no key entered");
            }
            secrets::set(&provider, key)?;
            println!("Saved in the OS keychain.");
        }
        AuthCommand::Remove { provider } => {
            if !secrets::delete(&provider)? {
                println!("No key was saved for `{provider}`.");
                return Ok(());
            }
            println!("Removed.");
        }
    }
    // The keychain has changed either way, so a daemon that can't be reached isn't an error.
    match Link::daemon(&place.socket).await {
        Ok(Some(mut daemon)) => expect_ok(&mut daemon, ClientMessage::ReloadCredentials).await?,
        Ok(None) => {}
        Err(err) => println!("Restart fridayd to use it: {err:#}"),
    }
    Ok(())
}

/// Works on the file directly, never through the daemon: the install script needs it before
/// there is a daemon.
pub async fn config(place: &Place, command: ConfigCommand) -> Result<()> {
    let settings = TomlSettings::locate(place.config.as_deref())?;
    match command {
        ConfigCommand::Path => println!("{}", settings.location()),
        ConfigCommand::Init => {
            if settings.create_example().await? {
                println!("Wrote {}", settings.location());
            } else {
                println!("A config already exists at {}", settings.location());
            }
        }
    }
    Ok(())
}
