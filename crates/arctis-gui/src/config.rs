use std::path::PathBuf;

#[derive(Clone, Default)]
pub struct Config {
    pub game_sink: String,
    pub chat_sink: String,
}

impl Config {
    fn path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        PathBuf::from(home).join(".config/arctis/config.toml")
    }

    pub fn load() -> Self {
        let path = Self::path();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => return Self::default(),
        };
        let mut cfg = Self::default();
        for line in text.lines() {
            if let Some(val) = line.strip_prefix("game_sink = ") {
                cfg.game_sink = val.trim().trim_matches('"').to_string();
            } else if let Some(val) = line.strip_prefix("chat_sink = ") {
                cfg.chat_sink = val.trim().trim_matches('"').to_string();
            }
        }
        cfg
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let content = format!(
            "game_sink = \"{}\"\nchat_sink = \"{}\"\n",
            self.game_sink, self.chat_sink
        );
        let _ = std::fs::write(path, content);
    }
}
