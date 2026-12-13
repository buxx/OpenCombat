use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Weapons {
    pub main: Option<String>,
    #[serde(default)]
    pub anti_tank: Option<String>,
    #[serde(default)]
    pub support: Option<String>,
    #[serde(default)]
    pub grenades: Vec<String>,
}

impl Weapons {
    pub fn empty() -> Weapons {
        Weapons {
            main: None,
            anti_tank: None,
            support: None,
            grenades: vec![],
        }
    }
}
