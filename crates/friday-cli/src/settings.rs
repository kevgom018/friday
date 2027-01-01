//! `settings`, `auth` and `config`.

use std::collections::BTreeMap;

use anyhow::Result;
use friday_application::ports::SecretStore;
use friday_domain::settings::SettingsRepository;
use friday_infrastructure::secrets::{Keychain, save_key};
use friday_infrastructure::settings::TomlSettings;
use friday_protocol::{ClientMessage, DaemonMessage, PlannerChanges, Settings, SettingsChanges};

use crate::args::{AuthCommand, ConfigCommand, PlannerFields, SettingsCommand};
use crate::link::{Link, Place, expect_ok, unexpected};
use crate::records::duration;
use crate::render::{dim, secret};

pub async fn settings(place: &Place, command: SettingsCommand) -> Result<()> {
    let mut link = Link::open(place).await?;
    let fields = match command {
        SettingsCommand::Show => {
            print(&request(&mut link, ClientMessage::GetSettings).await?);
            return Ok(());
        }
        SettingsCommand::Set(fields) => *fields,
    };
    let mut models = BTreeMap::new();
    let mut fallback_models = BTreeMap::new();
    if fields.model.is_some() || fields.fallback_models.is_some() {
        let provider = match &fields.provider {
            Some(provider) => provider.clone(),
            None => request(&mut link, ClientMessage::GetSettings).await?.default_provider,
        };
        if let Some(list) = fields.fallback_models {
            fallback_models.insert(provider.clone(), list.split(',').map(str::to_string).collect());
        }
        if let Some(model) = fields.model {
            models.insert(provider, model);
        }
    }
    let update = ClientMessage::UpdateSettings(SettingsChanges {
        default_provider: fields.provider,
        private_provider: fields.private_provider,
        offline_provider: fields.offline_provider,
        models,
        fallback_models,
        assistant_name: fields.name,
        user_name: fields.user_name,
        persona: fields.persona,
        planner: planner_changes(fields.planner),
    });
    print(&request(&mut link, update).await?);
    Ok(())
}

/// `None` when there are none, so that an older daemon isn't told about something it doesn't know.
fn planner_changes(fields: PlannerFields) -> Option<PlannerChanges> {
    let changes = PlannerChanges {
        study_hours: fields.study_hours,
        days: fields.study_on.into_iter().collect(),
        longest_block_minutes: fields.longest_block,
        shortest_block_minutes: fields.shortest_block,
        break_minutes: fields.pause,
        daily_minutes: fields.daily_limit,
        buffer_hours: fields.buffer,
        suggest: fields.suggest,
    };
    (changes != PlannerChanges::default()).then_some(changes)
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
        let then = provider.fallback_models.iter().flatten();
        let then: String = then.map(|model| format!(", then {model}")).collect();
        println!("  {used} {:<10} {}{then}", provider.name, provider.model);
    }
    if let Some(name) = &settings.private_provider {
        println!("private     {name} (for conversations with private content)");
    }
    if let Some(name) = &settings.offline_provider {
        println!("offline     {name} (on this computer, while the usual one can't be reached)");
    }
    println!("name        {}", settings.assistant_name);
    println!("user name   {}", settings.user_name.as_deref().unwrap_or("(not set)"));
    println!("persona     {}", settings.persona.as_deref().unwrap_or("(not set)"));
    let planner = &settings.planner;
    let days = planner.days.iter().map(|(day, hours)| format!(", {day} {hours}"));
    println!("study hours {}{}", planner.study_hours, days.collect::<String>());
    println!(
        "planning    blocks of {} to {} min, {} min breaks, at most {} a day, done {} h before a deadline",
        planner.shortest_block_minutes,
        planner.longest_block_minutes,
        planner.break_minutes,
        duration(planner.daily_minutes),
        planner.buffer_hours,
    );
    let suggest = match planner.suggest {
        true => "for new exams and assignments, by herself",
        false => "only when you ask",
    };
    println!("suggestions {suggest}");
}

pub async fn auth(place: &Place, command: AuthCommand) -> Result<()> {
    let name = match command {
        AuthCommand::Set { name } => {
            let key = secret(&format!("Key for `{name}` (input hidden): "))?;
            save_key(&Keychain::open(), &name, &key)?;
            println!("Saved in the OS keychain.");
            name
        }
        AuthCommand::Remove { name } => {
            if !Keychain::open().delete(&name)? {
                println!("No key was saved for `{name}`.");
                return Ok(());
            }
            println!("Removed.");
            name
        }
    };
    reload_credentials(place, &name).await
}

/// Tells a running daemon which key changed in the keychain.
pub async fn reload_credentials(place: &Place, name: &str) -> Result<()> {
    let changed = ClientMessage::ReloadCredentials {
        name: Some(name.into()),
    };
    // It has changed either way, so a daemon that can't be reached isn't an error.
    match Link::daemon(&place.socket).await {
        Ok(Some(mut daemon)) => expect_ok(&mut daemon, changed).await?,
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
