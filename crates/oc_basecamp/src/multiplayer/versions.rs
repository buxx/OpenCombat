use serde::{Deserialize, Serialize};

use crate::{map::Map, mods::ModInfo};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub version: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    pub game: String,
    pub mod_: Named,
    pub map: Named,
}

impl Versions {
    /// Versions of the game played with mod `mod_name` on map `map_name`, as installed here
    pub fn local(
        mods: &[ModInfo],
        maps: &[Map],
        mod_name: &str,
        map_name: &str,
    ) -> Result<Self, String> {
        let mod_ = mods
            .iter()
            .find(|m| m.name == mod_name)
            .ok_or_else(|| format!("Mod '{mod_name}' not found"))?;
        let map = maps
            .iter()
            .find(|m| m.name == map_name)
            .ok_or_else(|| format!("Map '{map_name}' not found"))?;
        Ok(Self {
            game: crate::GAME_VERSION.to_string(),
            mod_: Named {
                name: mod_.name.clone(),
                version: mod_.version,
            },
            map: Named {
                name: map.name.clone(),
                version: map.revision,
            },
        })
    }

    /// Check the guest (this basecamp) can play the game of the host (`self`): same game version,
    /// same mod and map installed with same versions. Error lists every difference.
    pub fn check(&self, game: &str, mods: &[ModInfo], maps: &[Map]) -> Result<(), String> {
        let mut differences = vec![];
        if self.game != game {
            differences.push(format!("OpenCombat v{game} (host: v{})", self.game));
        }
        let mod_ = mods
            .iter()
            .find(|m| m.name == self.mod_.name)
            .map(|m| m.version);
        differences.extend(difference("Mod", &self.mod_, mod_));
        let map = maps
            .iter()
            .find(|m| m.name == self.map.name)
            .map(|m| m.revision);
        differences.extend(difference("Map", &self.map, map));

        match differences.is_empty() {
            true => Ok(()),
            false => Err(format!(
                "Can't join: versions differ from the host: {}",
                differences.join(", ")
            )),
        }
    }
}

fn difference(kind: &str, host: &Named, local: Option<u32>) -> Option<String> {
    let name = &host.name;
    let host = host.version;
    match local {
        Some(local) if local == host => None,
        Some(local) => Some(format!("{kind} {name} v{local} (host: v{host})")),
        None => Some(format!("{kind} {name} not installed (host: v{host})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mod_info(name: &str, version: u32) -> ModInfo {
        ModInfo {
            name: name.into(),
            version,
            a_name: "A".into(),
            b_name: "B".into(),
            a_color: [0; 3],
            b_color: [0; 3],
        }
    }

    fn map(name: &str, revision: u32) -> Map {
        Map {
            name: name.into(),
            revision,
            compatibility: vec![],
        }
    }

    fn host(game: &str, mod_version: u32, map_version: u32) -> Versions {
        Versions {
            game: game.into(),
            mod_: Named {
                name: "mod1".into(),
                version: mod_version,
            },
            map: Named {
                name: "map1".into(),
                version: map_version,
            },
        }
    }

    #[test]
    fn local_versions_are_read_from_installed_mod_and_map() {
        let versions = Versions::local(&[mod_info("mod1", 3)], &[map("map1", 5)], "mod1", "map1");

        assert_eq!(versions, Ok(host(crate::GAME_VERSION, 3, 5)));
    }

    #[test]
    fn same_versions_can_join() {
        let result = host("1.0.0", 3, 5).check("1.0.0", &[mod_info("mod1", 3)], &[map("map1", 5)]);

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn every_difference_is_reported() {
        let result = host("1.0.0", 3, 5).check("1.1.0", &[mod_info("mod1", 2)], &[map("map1", 6)]);

        assert_eq!(
            result,
            Err(
                "Can't join: versions differ from the host: OpenCombat v1.1.0 (host: v1.0.0), \
                 Mod mod1 v2 (host: v3), Map map1 v6 (host: v5)"
                    .into()
            )
        );
    }

    #[test]
    fn missing_mod_or_map_is_reported() {
        let result = host("1.0.0", 3, 5).check("1.0.0", &[mod_info("mod2", 3)], &[]);

        assert_eq!(
            result,
            Err(
                "Can't join: versions differ from the host: Mod mod1 not installed (host: v3), \
                 Map map1 not installed (host: v5)"
                    .into()
            )
        );
    }
}
