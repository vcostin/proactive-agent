use super::*;
use crate::personality::{one_line, Personality, ASSISTANT, FRIEND, MAX_NAME_CHARS, MAX_TEXT_CHARS};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersonalitySettings {
    pub personality: Personality,
    pub agent_name: String,
    /// The user's own text, also while another personality is chosen. Empty if there is none.
    pub own_text: String,
}

impl PersonalitySettings {
    /// The error is for the user. `before` is the text saved now: one that was too long already,
    /// from a settings file edited by hand, must not keep the rest from being saved.
    fn validate(&self, before: &str) -> Result<(), String> {
        if self.agent_name.trim().chars().count() > MAX_NAME_CHARS {
            return Err(format!("The name can have at most {MAX_NAME_CHARS} characters."));
        }
        let length = self.own_text.trim().chars().count();
        if length > MAX_TEXT_CHARS && self.own_text != before {
            return Err(format!("The text can have at most {MAX_TEXT_CHARS} characters. It has {length}."));
        }
        if self.personality == Personality::Custom && length == 0 {
            return Err("Write a text, or choose another personality.".into());
        }
        Ok(())
    }
}

/// The settings, and the texts of the ready-made personalities to show.
#[derive(Debug, Serialize)]
pub struct PersonalityView {
    #[serde(flatten)]
    settings: PersonalitySettings,
    assistant_text: &'static str,
    friend_text: &'static str,
}

#[tauri::command]
pub async fn get_personality_settings(config: State<'_, SharedConfig>) -> CmdResult<PersonalityView> {
    let cfg = config.read().await;
    let settings = PersonalitySettings {
        personality: cfg.personality,
        agent_name: cfg.agent_name.clone(),
        own_text: cfg.persona_prompt.clone(),
    };
    Ok(PersonalityView { settings, assistant_text: ASSISTANT, friend_text: FRIEND })
}

/// Takes effect with the next message.
#[tauri::command]
pub async fn set_personality_settings(
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
    settings: PersonalitySettings,
) -> CmdResult<()> {
    let path = app_handle.path().app_config_dir().map_err(to_cmd_err)?.join("config.json");
    let mut cfg = config.write().await;
    settings.validate(&cfg.persona_prompt)?;
    let mut next = cfg.clone();
    next.personality = settings.personality;
    next.agent_name = one_line(&settings.agent_name);
    next.persona_prompt = settings.own_text;
    next.save(&path).map_err(|e| format!("the settings could not be saved: {e}"))?;
    *cfg = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_explained_and_an_old_long_text_does_not_block_the_rest() {
        let settings = |personality, name: &str, text: &str| PersonalitySettings {
            personality,
            agent_name: name.into(),
            own_text: text.into(),
        };
        let long = "ж".repeat(MAX_TEXT_CHARS + 1);
        use Personality::*;
        assert!(settings(Friend, "", "").validate("").is_ok());
        assert!(settings(Custom, &"é".repeat(40), &"ж".repeat(MAX_TEXT_CHARS)).validate("").is_ok());
        assert!(settings(Custom, "Ada", &long).validate(&long).is_ok());
        for (bad, says) in [
            (settings(Custom, "Ada", &long), "at most 4000"),
            (settings(Custom, "Ada", " \n"), "Write a text"),
            (settings(Friend, &"a".repeat(41), ""), "at most 40"),
        ] {
            assert!(bad.validate("").unwrap_err().contains(says));
        }
    }
}
