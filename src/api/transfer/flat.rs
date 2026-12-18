use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};

use crate::api::edit;

// Bound the source record before decoding, including extra CSV quote escaping.
const MAX_RECORD: usize = 256 * 1024;

#[derive(Clone, Copy)]
pub(super) enum Format {
    Csv,
    Json,
}

fn text(kind: u64) -> bool {
    matches!(kind, 10 | 11 | 13 | 26..=28)
}

pub(super) struct Writer<W: Write> {
    out: BufWriter<W>,
    format: Format,
    columns: Vec<(String, u64)>,
    scratch: Vec<u8>,
    count: usize,
}

impl<W: Write> Writer<W> {
    pub(super) fn new(out: W, format: Format, kinds: &BTreeMap<String, u64>) -> Result<Self> {
        let mut out = BufWriter::new(out);
        let mut columns = Vec::new();
        match format {
            Format::Json => out.write_all(b"[")?,
            Format::Csv => {
                ensure!(!kinds.is_empty(), "CSV needs at least one column");
                for (name, &kind) in kinds {
                    if !columns.is_empty() {
                        out.write_all(b",")?;
                    }
                    csv_cell(&mut out, name.as_bytes())?;
                    columns.push((name.clone(), kind));
                }
                out.write_all(b"\r\n")?;
            }
        }
        Ok(Self {
            out,
            format,
            columns,
            scratch: Vec::new(),
            count: 0,
        })
    }

    pub(super) fn row(&mut self, row: &Value) -> Result<()> {
        let object = row.as_object().context("Expected a document object")?;
        ensure!(
            !object.contains_key("_docID"),
            "Flat exports must omit document IDs"
        );
        match self.format {
            Format::Json => {
                if self.count > 0 {
                    self.out.write_all(b",\n")?;
                }
                serde_json::to_writer(&mut self.out, row)?;
            }
            Format::Csv => {
                for (index, (name, kind)) in self.columns.iter().enumerate() {
                    if index > 0 {
                        self.out.write_all(b",")?;
                    }
                    match object.get(name).context("Incomplete export row")? {
                        Value::Null => self.out.write_all(b"\\N")?,
                        Value::String(s) if text(*kind) => csv_cell(&mut self.out, s.as_bytes())?,
                        value => {
                            self.scratch.clear();
                            serde_json::to_writer(&mut self.scratch, value)?;
                            csv_cell(&mut self.out, &self.scratch)?;
                        }
                    }
                }
                self.out.write_all(b"\r\n")?;
            }
        }
        self.count += 1;
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<()> {
        if matches!(self.format, Format::Json) {
            self.out.write_all(b"]\n")?;
        }
        self.out.flush()?;
        Ok(())
    }
}

fn csv_cell(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let quoted = bytes.is_empty()
        || bytes
            .iter()
            .any(|b| matches!(b, b',' | b'"' | b'\r' | b'\n'));
    if quoted {
        out.write_all(b"\"")?;
    }
    if bytes.starts_with(b"\\") {
        out.write_all(b"\\")?;
    }
    if !quoted {
        return out.write_all(bytes);
    }
    for part in bytes.split_inclusive(|b| *b == b'"') {
        out.write_all(part)?;
        if part.ends_with(b"\"") {
            out.write_all(b"\"")?;
        }
    }
    out.write_all(b"\"")
}

// serde_json::Value normally keeps only the last occurrence of a key. Check
// every object, including objects inside JSON-valued fields and arrays.
pub(super) struct Unique(pub(super) Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Unique;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON with unique object keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.insert(key, map.next_value::<Unique>()?.0).is_some() {
                return Err(de::Error::custom("Duplicate JSON key"));
            }
        }
        Ok(Unique(Value::Object(object)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
        let mut array = Vec::new();
        while let Some(Unique(value)) = seq.next_element()? {
            array.push(value);
        }
        Ok(Unique(Value::Array(array)))
    }

    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique(Value::Null))
    }

    fn visit_str<E>(self, value: &str) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }
}

struct Mapping<'a> {
    kinds: &'a BTreeMap<String, u64>,
    names: BTreeMap<String, String>,
}

impl<'a> Mapping<'a> {
    fn new(kinds: &'a BTreeMap<String, u64>, mapping: &str) -> Result<Self> {
        let mut names = BTreeMap::new();
        if !mapping.trim().is_empty() {
            ensure!(mapping.len() <= MAX_RECORD, "Field mapping too large");
            let Unique(Value::Object(entries)) =
                serde_json::from_str(mapping).context("Invalid field mapping")?
            else {
                bail!("Field mapping must be a JSON object")
            };
            let mut targets = BTreeSet::new();
            for (source, target) in entries {
                ensure!(!source.is_empty(), "Empty mapping source");
                let Value::String(target) = target else {
                    bail!("Mapping targets must be field names")
                };
                let (name, _) = kinds
                    .get_key_value(&target)
                    .context("Unknown mapping target")?;
                ensure!(targets.insert(name), "Duplicate mapping target");
                names.insert(source, target);
            }
        }
        Ok(Self { kinds, names })
    }

    fn json_row(&self, row: Value) -> Result<Value> {
        let Value::Object(mut row) = row else {
            bail!("Expected a JSON object")
        };
        // Remove all sources first so that swaps are independent of key order.
        if !self.names.is_empty() {
            let mut moved = Map::new();
            for (source, target) in &self.names {
                let value = row.remove(source).context("Missing mapping source")?;
                moved.insert(target.clone(), value);
            }
            for (target, value) in moved {
                ensure!(
                    row.insert(target, value).is_none(),
                    "Mapped field collision"
                );
            }
        }
        for (name, value) in &row {
            let kind = self.kinds.get(name).context("Unknown destination field")?;
            ensure!(
                edit::compatible(*kind, value),
                "Value incompatible with destination field"
            );
        }
        Ok(Value::Object(row))
    }

    fn csv_header(&self, header: &[String]) -> Result<Vec<(&str, u64)>> {
        let mut names = BTreeSet::new();
        let mut mapped = 0;
        let mut columns = Vec::with_capacity(header.len());
        for source in header {
            let target = if let Some(name) = self.names.get(source) {
                mapped += 1;
                name
            } else {
                source
            };
            let (name, &kind) = self
                .kinds
                .get_key_value(target)
                .context("Unknown CSV destination field")?;
            ensure!(names.insert(name), "Duplicate or colliding CSV column");
            columns.push((name.as_str(), kind));
        }
        ensure!(mapped == self.names.len(), "Missing CSV mapping source");
        Ok(columns)
    }
}

pub(super) fn read(
    input: impl Read,
    format: Format,
    kinds: &BTreeMap<String, u64>,
    mapping: &str,
    mut emit: impl FnMut(Value) -> Result<()>,
) -> Result<()> {
    let mapping = Mapping::new(kinds, mapping)?;
    let mut input = BufReader::new(input);
    match format {
        Format::Csv => {
            let mut bytes = input.bytes();
            let header = csv_record(&mut bytes, kinds.len())
                .context("Invalid CSV header")?
                .context("Missing CSV header")?;
            let columns = mapping.csv_header(&header)?;
            for n in 1.. {
                let Some(cells) = csv_record(&mut bytes, columns.len())
                    .map_err(|e| anyhow!("CSV row {n}: {e}"))?
                else {
                    break;
                };
                ensure!(cells.len() == columns.len(), "CSV row {n}: too few columns");
                let mut row = Map::new();
                for (index, (cell, &(name, kind))) in cells.into_iter().zip(&columns).enumerate() {
                    let value = csv_value(cell, kind)
                        .map_err(|e| anyhow!("CSV row {n}, column {}: {e}", index + 1))?;
                    row.insert(name.to_owned(), value);
                }
                emit(Value::Object(row)).map_err(|e| anyhow!("CSV row {n}: {e:#}"))?;
            }
        }
        Format::Json => {
            ensure!(
                peek_json(&mut input)? == Some(b'['),
                "Expected a JSON array"
            );
            input.consume(1);
            if peek_json(&mut input)? == Some(b']') {
                ensure!(mapping.names.is_empty(), "Missing JSON mapping source");
                input.consume(1);
            } else {
                for n in 1.. {
                    let row = json_record(&mut input)
                        .and_then(|row| mapping.json_row(row))
                        .map_err(|e| anyhow!("JSON row {n}: {e}"))?;
                    let delimiter = peek_json(&mut input)?;
                    ensure!(
                        matches!(delimiter, Some(b',' | b']')),
                        "JSON row {n}: expected comma or closing bracket"
                    );
                    input.consume(1);
                    emit(row).map_err(|e| anyhow!("JSON row {n}: {e:#}"))?;
                    if delimiter == Some(b']') {
                        break;
                    }
                }
            }
            ensure!(
                peek_json(&mut input)?.is_none(),
                "Trailing data after JSON array"
            );
        }
    }
    Ok(())
}

// Handle just the outer array here. A fresh limited reader around each object
// caps even an unterminated string without buffering the array or scanning braces.
fn json_record(input: &mut impl BufRead) -> Result<Value> {
    ensure!(peek_json(input)? == Some(b'{'), "Expected a JSON object");
    let mut limited = input.take(MAX_RECORD as u64);
    let result = Unique::deserialize(&mut serde_json::Deserializer::from_reader(&mut limited));
    if result.is_err() && limited.limit() == 0 {
        bail!("JSON record exceeds 256 KiB")
    }
    Ok(result?.0)
}

fn peek_json(input: &mut impl BufRead) -> io::Result<Option<u8>> {
    loop {
        let buf = input.fill_buf()?;
        let spaces = buf
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\r' | b'\n' | b'\t'))
            .count();
        let next = buf.get(spaces).copied();
        input.consume(spaces);
        if next.is_some() || spaces == 0 {
            return Ok(next);
        }
    }
}

fn csv_value(mut cell: String, kind: u64) -> Result<Value> {
    let value = if cell == r"\N" {
        Value::Null
    } else if text(kind) {
        if cell.starts_with(r"\\") {
            cell.remove(0);
        }
        Value::String(cell)
    } else {
        serde_json::from_str::<Unique>(&cell)?.0
    };
    ensure!(
        edit::compatible(kind, &value),
        "Value incompatible with destination field"
    );
    Ok(value)
}

fn csv_record(
    bytes: &mut impl Iterator<Item = io::Result<u8>>,
    width: usize,
) -> Result<Option<Vec<String>>> {
    use State::*;
    enum State {
        Start,
        Bare,
        Quoted,
        AfterQuote,
    }
    let mut state = Start;
    let mut cells = Vec::new();
    let mut cell = Vec::new();
    for offset in 0..=MAX_RECORD {
        let byte = bytes.next().transpose()?;
        if byte.is_none() && offset == 0 {
            return Ok(None);
        }
        match (state, byte) {
            (Quoted, None) => bail!("Unterminated quoted cell"),
            (Quoted, Some(b'"')) => state = AfterQuote,
            (Quoted, Some(b)) => {
                cell.push(b);
                state = Quoted;
            }
            (_, Some(b',' | b'\n' | b'\r') | None) => {
                ensure!(cells.len() < width, "Too many columns");
                cells.push(String::from_utf8(std::mem::take(&mut cell)).context("Invalid UTF-8")?);
                if byte != Some(b',') {
                    if byte == Some(b'\r') {
                        ensure!(
                            bytes.next().transpose()? == Some(b'\n'),
                            "Expected LF after CR"
                        );
                    }
                    return Ok(Some(cells));
                }
                state = Start;
            }
            (Start, Some(b'"')) => state = Quoted,
            (Bare, Some(b'"')) => bail!("Unexpected quote in unquoted cell"),
            (AfterQuote, Some(b'"')) => {
                cell.push(b'"');
                state = Quoted;
            }
            (AfterQuote, _) => bail!("Unexpected character after closing quote"),
            (_, Some(b)) => {
                cell.push(b);
                state = Bare;
            }
        }
    }
    bail!("CSV record exceeds 256 KiB")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn typed_round_trip_preserves_json_strings_nulls_and_multiline_text() -> Result<()> {
        let kinds = BTreeMap::from([
            ("text".into(), 11),
            ("data".into(), 14),
            ("tags".into(), 21),
        ]);
        let rows = [
            json!({"text":"a,\"b\"\r\nç\r", "data":"null", "tags":["a,b", null, "\""]}),
            json!({"text":r"\N", "data":null, "tags":[]}),
            json!({"text":"", "data":{"a":[true, -1, 0.5]}, "tags":null}),
            json!({"text":null, "data":false, "tags":[""]}),
            json!({"text":r"\\N", "data":0, "tags":["null"]}),
        ];
        for format in [Format::Csv, Format::Json] {
            let mut bytes = Vec::new();
            let mut writer = Writer::new(&mut bytes, format, &kinds)?;
            for row in &rows {
                writer.row(row)?;
            }
            writer.finish()?;
            let mut actual = Vec::new();
            read(bytes.as_slice(), format, &kinds, "", |row| {
                actual.push(row);
                Ok(())
            })?;
            assert_eq!(actual, rows);
        }
        Ok(())
    }

    #[test]
    fn mapped_columns_use_destination_types_and_preserve_unmapped_fields() -> Result<()> {
        let kinds = BTreeMap::from([("n".into(), 4), ("s".into(), 11), ("ok".into(), 2)]);
        for (format, input) in [
            (Format::Json, r#"[ {"n":"", "s":7, "ok":false} ]"#),
            (Format::Csv, "s,ok,n\r\n7,false,"),
        ] {
            let mut rows = Vec::new();
            read(
                input.as_bytes(),
                format,
                &kinds,
                r#"{"n":"s", "s":"n"}"#,
                |row| {
                    rows.push(row);
                    Ok(())
                },
            )?;
            assert_eq!(rows, [json!({"n":7,"s":"","ok":false})]);
        }
        Ok(())
    }

    #[test]
    fn rejects_missing_ambiguous_and_unknown_mappings() {
        let kinds = BTreeMap::from([("x".into(), 11), ("y".into(), 11)]);
        for (format, input) in [
            (Format::Csv, "x,y\na,b"),
            (Format::Json, r#"[{"x":"a","y":"b"}]"#),
        ] {
            for mapping in [
                r#"{"x":"y"}"#,
                r#"{"x":"x","x":"y"}"#,
                r#"{"x":"y","y":"y"}"#,
                r#"{"z":"x"}"#,
                r#"{"x":"z"}"#,
            ] {
                assert!(
                    read(input.as_bytes(), format, &kinds, mapping, |_| panic!(
                        "invalid row"
                    ))
                    .is_err()
                );
            }
        }
    }

    #[test]
    fn csv_errors_count_records_not_lines_and_do_not_echo_values() {
        let kinds = BTreeMap::from([("s".into(), 11)]);
        for tail in ["a\"", "\"a\"!", "\"a", "a,b", "a\r"] {
            let input = format!("s\r\n\"a\r\nb\"\r\n{tail}");
            let mut rows = Vec::new();
            let error = read(input.as_bytes(), Format::Csv, &kinds, "", |row| {
                rows.push(row);
                Ok(())
            })
            .unwrap_err();
            assert_eq!(rows, [json!({"s":"a\r\nb"})]);
            assert!(error.to_string().contains("row 2"));
            assert!(!error.to_string().contains("a\r\nb"));
        }
    }

    #[test]
    fn json_requires_unique_keys_and_a_single_complete_array() {
        let kinds = BTreeMap::from([("x".into(), 14)]);
        for input in [
            r#"[{"x":0,"\u0078":1}]"#,
            r#"[{"x":[{"a":0,"a":1}]}]"#,
            "[{},]",
            "[{}{}]",
            "[] []",
            "[{}",
            "[null]",
            "{}",
        ] {
            assert!(read(input.as_bytes(), Format::Json, &kinds, "", |_| Ok(())).is_err());
        }
    }

    #[test]
    fn callback_failure_stops_before_later_malformed_input() {
        let kinds = BTreeMap::from([("x".into(), 4)]);
        for (format, input) in [
            (Format::Csv, "x\n1\n2\n\""),
            (Format::Json, r#"[{"x":1},{"x":2},bad]"#),
        ] {
            let error = read(input.as_bytes(), format, &kinds, "", |row| {
                ensure!(row["x"] == 1, "rejected");
                Ok(())
            })
            .unwrap_err();
            assert!(error.to_string().contains("row 2: rejected"));
        }
    }

    #[test]
    fn unterminated_records_stop_at_the_source_limit() {
        let kinds = BTreeMap::from([("x".into(), 11)]);
        for (format, prefix) in [(Format::Csv, "x\n\""), (Format::Json, "[{\"x\":\"")] {
            let mut tail = io::repeat(b'x').take(2 * MAX_RECORD as u64);
            let input = prefix.as_bytes().chain(&mut tail);
            let error = read(input, format, &kinds, "", |_| panic!("invalid record")).unwrap_err();
            assert!(error.to_string().contains("row 1"));
            assert!(tail.limit() > 0);
        }
    }
}
