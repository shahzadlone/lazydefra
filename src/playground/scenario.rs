use anyhow::{Context, Result, anyhow, bail, ensure};
use apollo_parser::{
    Parser,
    cst::{Definition, Type},
};
use serde::{Deserialize, Deserializer, Serialize, de::IntoDeserializer};
use std::{fmt::Write as _, io::Write as _, path::Path};

const REPLAY: &str = "# Replay: lazydefra --playground FILE\n\
# Use -c WORKSPACE to select a trusted workspace supplying the DefraDB binary.\n\
# Wait for each step: s start, p partition, w concurrent writes, c reconnect.\n";

#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Topology {
    Hub,
    Star,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Storage {
    Memory,
    Regolith,
}

#[derive(Debug, Clone, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scenario {
    pub(super) nodes: usize,
    #[serde(deserialize_with = "string_enum")]
    pub(super) topology: Topology,
    #[serde(deserialize_with = "string_enum")]
    pub(super) storage: Storage,
    pub(super) seed: u32,
    pub(super) schema: String,
    pub(super) fixtures: usize,
}

// TOML also represents unit variants as tables. Accept only literal choices here.
fn string_enum<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(d)?.into_deserializer())
}

impl Scenario {
    pub(crate) fn parse(input: &str) -> Result<Self> {
        ensure!(input.len() <= 16 * 1024, "Scenario exceeds 16 KiB");
        // TOML's formatted errors can contain entire lines from an untrusted file.
        let scenario: Self = toml::from_str(input).map_err(|e| {
            anyhow!(
                "Invalid scenario TOML at byte {}: expected nodes, topology (hub/star), storage (memory/regolith), seed, schema and fixtures",
                e.span().map_or(0, |span| span.start)
            )
        })?;
        scenario.validated()
    }

    fn validated(&self) -> Result<Self> {
        ensure!((2..=5).contains(&self.nodes), "Choose 2 to 5 nodes");
        ensure!((1..=10).contains(&self.fixtures), "Choose 1 to 10 fixtures");
        Ok(Self {
            schema: canonical_schema(&self.schema)?,
            ..*self
        })
    }

    pub(super) fn fixture(&self, index: usize) -> String {
        format!("note-{}-{index}", self.seed)
    }

    pub(super) fn export(&self, path: &Path) -> Result<()> {
        let body = toml::to_string(&self.validated()?)?;
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(REPLAY.as_bytes())?;
        temp.write_all(body.as_bytes())?;
        temp.persist_noclobber(path)?;
        Ok(())
    }
}

fn canonical_schema(input: &str) -> Result<String> {
    // Never copy user-supplied identifiers, trivia or literals into a replay.
    const NAMES: [&str; 10] = [
        "text", "revision", "extra1", "extra2", "extra3", "extra4", "extra5", "extra6", "extra7",
        "extra8",
    ];
    ensure!(
        !input.contains(['#', '"', '@', '(', '=']),
        "No SDL comments, descriptions, directives, arguments or defaults"
    );
    let tree = Parser::new(input).recursion_limit(16).parse();
    if let Some(error) = tree.errors().next() {
        bail!("Invalid scenario SDL at byte {}", error.index());
    }
    let mut definitions = tree.document().definitions();
    let Some(Definition::ObjectTypeDefinition(note)) = definitions.next() else {
        bail!("Expected type Note");
    };
    ensure!(
        definitions.next().is_none()
            && note.name().is_some_and(|name| name.text() == "Note")
            && note.implements_interfaces().is_none(),
        "Use only a single type Note without interfaces"
    );
    let mut fields = [const { None }; NAMES.len()];
    for field in note
        .fields_definition()
        .context("Note needs fields")?
        .field_definitions()
    {
        let name = field.name().context("Missing field name")?.text();
        let index = NAMES
            .iter()
            .position(|key| name == *key)
            .context("Note allows only text, revision and extra1 through extra8")?;
        let Some(Type::NamedType(ty)) = field.ty() else {
            bail!("Use nullable scalar fields only");
        };
        let ty = ty.name().context("Missing field type")?.text();
        ensure!(
            matches!(ty.as_str(), "String" | "Int" | "Boolean" | "Float"),
            "Expected String, Int, Boolean or Float"
        );
        ensure!(fields[index].replace(ty).is_none(), "Duplicate Note field");
    }
    ensure!(
        fields[0].as_deref() == Some("String") && fields[1].as_deref() == Some("Int"),
        "Note requires text: String and revision: Int"
    );
    let mut schema = String::from("type Note {");
    for (name, ty) in NAMES.into_iter().zip(fields) {
        if let Some(ty) = ty {
            write!(schema, " {name}: {ty}")?;
        }
    }
    schema.push_str(" }");
    Ok(schema)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const INPUT: &str = r#"nodes = 5
topology = "hub"
storage = "memory"
seed = 42
schema = "type Note { text: String revision: Int }"
fixtures = 3
"#;

    #[test]
    fn rejects_out_of_range_or_unexpected_settings() {
        for (key, replacement) in [
            ("nodes = 5", "nodes = 1"),
            ("nodes = 5", "nodes = 6"),
            ("fixtures = 3", "fixtures = 0"),
            ("fixtures = 3", "fixtures = 11"),
            ("seed = 42", "seed = 4294967296"),
            ("seed = 42", ""),
            ("\"hub\"", "{ hub = {} }"),
            ("memory", "unsupported"),
        ] {
            assert!(
                Scenario::parse(&INPUT.replace(key, replacement)).is_err(),
                "{replacement}"
            );
        }
        let error = Scenario::parse(&format!("{INPUT}binary = 'private-value'\n")).unwrap_err();
        assert!(!format!("{error:#}").contains("private-value"));
        assert!(Scenario::parse(&format!("{INPUT}#{}", "x".repeat(16 * 1024))).is_err());
    }

    #[test]
    fn rejects_annotated_or_incompatible_schemas() {
        for sdl in [
            "type Note { text: String }",
            "type Note { text: Int revision: String }",
            "type Note { text: String revision: Int text: String }",
            "type Note { text: String revision: Int extra1: Note }",
            "type Note { text: String revision: Int extra1: [String] }",
            "type Note { text: String revision: Int extra1: Boolean! }",
            "type Note { text: String revision: Int customName: String }",
            "type Note { text: String revision: Int extra9: Float }",
            "type Note { text: String revision: Int } type Other { id: Int }",
            "type Note implements Other { text: String revision: Int }",
            "type Note { text: String revision: Int } # comment",
            "type Note { \"description\" text: String revision: Int }",
            "type Note { text: String @default(value: 1) revision: Int }",
            "type Note { text(a: Int = 1): String revision: Int }",
        ] {
            assert!(canonical_schema(sdl).is_err(), "{sdl}");
        }
    }

    #[test]
    fn export_is_private_replayable_and_never_overwrites() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("private-name.toml");
        let input = INPUT.replace(
            "text: String revision: Int",
            "extra8:Float, revision:Int text:String extra1:Boolean",
        );
        let mut scenario = Scenario::parse(&format!("{input}# private-comment"))?;
        scenario.export(&path)?;
        let output = fs::read_to_string(&path)?;
        assert!(!output.contains("private-"));
        let replay = Scenario::parse(&output)?;
        assert_eq!(replay, scenario);
        assert_eq!(
            replay.schema,
            "type Note { text: String revision: Int extra1: Boolean extra8: Float }"
        );
        assert_eq!(replay.fixture(0), scenario.fixture(0));
        assert_ne!(replay.fixture(0), replay.fixture(1));
        scenario.seed += 1;
        assert_ne!(replay.fixture(0), scenario.fixture(0));
        assert!(scenario.export(&path).is_err());
        assert_eq!(fs::read_to_string(&path)?, output);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path)?.permissions().mode() & 0o077, 0);
        }
        Ok(())
    }
}
