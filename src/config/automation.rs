use super::*;
use std::collections::{BTreeMap, HashSet};

pub type Groups = BTreeMap<String, Vec<String>>;

pub(super) fn validate_groups(groups: &Groups, names: &HashSet<&String>) -> Result<()> {
    for (group, members) in groups {
        ensure!(
            !group.is_empty() && group.trim() == group && !group.contains(char::is_control),
            "invalid group name"
        );
        ensure!(!members.is_empty(), "empty group: {group}");
        let mut seen = HashSet::new();
        for name in members {
            ensure!(
                names.contains(name),
                "{group}: unknown node {name}; update [groups] before removing a member"
            );
            ensure!(seen.insert(name), "{group}: repeated node {name}");
        }
    }
    Ok(())
}

const ACTIONS: [(&str, char); 6] = [
    ("command", ':'),
    ("query", 'g'),
    ("lab", 'P'),
    ("operations", 'I'),
    ("workspace", 'W'),
    ("refresh", 'r'),
];

#[derive(Deserialize, Default)]
#[serde(transparent)]
pub struct Bindings(BTreeMap<String, char>);

impl Bindings {
    pub(super) fn validate(&self) -> Result<()> {
        for (name, key) in &self.0 {
            ensure!(
                ACTIONS.iter().any(|(action, _)| name == action),
                "unknown binding: {name}"
            );
            ensure!(
                key.is_ascii_uppercase() || ACTIONS.iter().any(|(_, default)| key == default),
                "{name}: choose an uppercase ASCII key or a remappable default"
            );
        }
        let mut used = HashSet::new();
        for (_, default) in ACTIONS {
            let key = self.key(default);
            ensure!(used.insert(key), "duplicate binding: {key}");
        }
        Ok(())
    }

    pub fn key(&self, default: char) -> char {
        ACTIONS
            .iter()
            .find(|(_, key)| *key == default)
            .and_then(|(name, _)| self.0.get(*name))
            .copied()
            .unwrap_or(default)
    }

    // Translate browse-mode shortcuts only. Editors, menus and confirmations
    // always receive the original event, including the literal confirmation y.
    pub fn translate(&self, key: char) -> Option<char> {
        if self.0.is_empty() {
            return Some(key);
        }
        for (name, default) in ACTIONS {
            if self.0.get(name).copied().unwrap_or(default) == key {
                return Some(default);
            }
        }
        (!ACTIONS.iter().any(|(_, default)| key == *default)).then_some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapped_shortcuts_do_not_fall_through_or_shadow_navigation() {
        let cfg = parse(&format!(
            "{TEMPLATE}\n[bindings]\nquery=':'\ncommand='g'\nworkspace='B'\n"
        ))
        .unwrap();
        assert_eq!(cfg.bindings.translate(':'), Some('g'));
        assert_eq!(cfg.bindings.translate('g'), Some(':'));
        assert_eq!(cfg.bindings.translate('B'), Some('W'));
        assert_eq!(cfg.bindings.translate('W'), None);
        for rule in [
            "query='j'",
            "query='P'",
            "query='y'",
            "query='QX'",
            "other='B'",
        ] {
            assert!(parse(&format!("{TEMPLATE}\n[bindings]\n{rule}")).is_err());
        }
    }

    #[test]
    fn rejects_ambiguous_groups() {
        for members in ["[]", "['missing']", "['local','local']"] {
            assert!(parse(&format!("{TEMPLATE}\n[groups]\ndev={members}")).is_err());
        }
    }
}
