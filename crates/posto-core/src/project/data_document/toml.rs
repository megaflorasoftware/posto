//! TOML data documents through `toml_edit`.
//!
//! The TypeScript parses with npm `smol-toml` and writes the whole document
//! anew with its `stringify`, which drops comments and formatting. Here edits
//! happen on plain values exactly as in the TypeScript, and writing merges
//! the result into the document as it was read: unchanged values keep their
//! text and comments, changed ones are replaced in place, new keys are
//! appended and removed ones dropped. TOML has no null, so a null value is
//! left out (smol-toml refuses to write one).

use crate::yaml::js_value;
use serde_json::{Map, Number, Value};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike};

pub(super) fn parse(source: &str) -> Result<(DocumentMut, Value), String> {
    let doc = source
        .parse::<DocumentMut>()
        .map_err(|error| error.to_string().trim_end().to_string())?;
    let value = js_value(&table_value(doc.as_table()));
    Ok((doc, value))
}

/// The document with `value` merged in.
pub(super) fn write(doc: &DocumentMut, value: &Value) -> String {
    let mut doc = doc.clone();
    if let Value::Object(map) = value {
        merge_table(doc.as_table_mut(), map, false);
    }
    doc.to_string()
}

fn table_value(table: &dyn TableLike) -> Value {
    let mut map = Map::new();
    for (key, item) in table.iter() {
        if let Some(value) = item_value(item) {
            map.insert(key.to_string(), value);
        }
    }
    Value::Object(map)
}

fn item_value(item: &Item) -> Option<Value> {
    match item {
        Item::None => None,
        Item::Value(value) => Some(value_value(value)),
        Item::Table(table) => Some(table_value(table)),
        Item::ArrayOfTables(tables) => Some(Value::Array(
            tables.iter().map(|t| table_value(t)).collect(),
        )),
    }
}

fn value_value(value: &toml_edit::Value) -> Value {
    match value {
        toml_edit::Value::String(text) => Value::String(text.value().clone()),
        toml_edit::Value::Integer(int) => Value::Number(Number::from(*int.value())),
        toml_edit::Value::Float(float) => {
            Number::from_f64(*float.value()).map_or(Value::Null, Value::Number)
        }
        toml_edit::Value::Boolean(flag) => Value::Bool(*flag.value()),
        // smol-toml's dates serialize to their ISO text.
        toml_edit::Value::Datetime(datetime) => Value::String(datetime.value().to_string()),
        toml_edit::Value::Array(items) => Value::Array(items.iter().map(value_value).collect()),
        toml_edit::Value::InlineTable(table) => table_value(table),
    }
}

/// The value as written fresh: tables for maps, arrays of tables for lists of
/// maps, unless the parent is inline.
fn new_item(value: &Value, inline: bool) -> Option<Item> {
    match value {
        Value::Object(map) if !inline => {
            let mut table = Table::new();
            merge_table(&mut table, map, false);
            Some(Item::Table(table))
        }
        Value::Array(items)
            if !inline && !items.is_empty() && items.iter().all(Value::is_object) =>
        {
            let mut tables = ArrayOfTables::new();
            for item in items {
                let mut table = Table::new();
                if let Value::Object(map) = item {
                    merge_table(&mut table, map, false);
                }
                tables.push(table);
            }
            Some(Item::ArrayOfTables(tables))
        }
        other => new_value(other).map(Item::Value),
    }
}

fn new_value(value: &Value) -> Option<toml_edit::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(flag) => toml_edit::Value::from(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(int) => toml_edit::Value::from(int),
            None => toml_edit::Value::from(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => toml_edit::Value::from(text.as_str()),
        Value::Array(items) => {
            let mut array = Array::new();
            for item in items.iter().filter_map(new_value) {
                array.push(item);
            }
            toml_edit::Value::Array(array)
        }
        Value::Object(map) => {
            let mut table = InlineTable::new();
            merge_table(&mut table, map, true);
            toml_edit::Value::InlineTable(table)
        }
    })
}

fn merge_table(table: &mut dyn TableLike, map: &Map<String, Value>, inline: bool) {
    let stale: Vec<String> = table
        .iter()
        .map(|(key, _)| key.to_string())
        .filter(|key| !map.contains_key(key) || map[key].is_null())
        .collect();
    for key in stale {
        table.remove(&key);
    }
    for (key, value) in map {
        if value.is_null() {
            continue;
        }
        match table.get_mut(key) {
            Some(item) => merge_item(item, value, inline),
            None => {
                if let Some(item) = new_item(value, inline) {
                    table.insert(key, item);
                }
            }
        }
    }
}

fn merge_item(item: &mut Item, value: &Value, inline: bool) {
    if item_value(item).as_ref().map(js_value).as_ref() == Some(value) {
        return;
    }
    match (item, value) {
        (Item::Table(table), Value::Object(map)) => merge_table(table, map, false),
        (Item::ArrayOfTables(tables), Value::Array(items))
            if items.iter().all(Value::is_object) && !items.is_empty() =>
        {
            while tables.len() > items.len() {
                tables.remove(tables.len() - 1);
            }
            for (index, item) in items.iter().enumerate() {
                let Value::Object(map) = item else { continue };
                match tables.get_mut(index) {
                    Some(table) => merge_table(table, map, false),
                    None => {
                        let mut table = Table::new();
                        merge_table(&mut table, map, false);
                        tables.push(table);
                    }
                }
            }
        }
        (Item::Value(current), value) => merge_value(current, value),
        (item, value) => {
            if let Some(fresh) = new_item(value, inline) {
                *item = fresh;
            }
        }
    }
}

fn merge_value(current: &mut toml_edit::Value, value: &Value) {
    if js_value(&value_value(current)) == *value {
        return;
    }
    match (&mut *current, value) {
        (toml_edit::Value::InlineTable(table), Value::Object(map)) => merge_table(table, map, true),
        (toml_edit::Value::Array(array), Value::Array(items)) => {
            while array.len() > items.len() {
                array.remove(array.len() - 1);
            }
            for (index, item) in items.iter().enumerate() {
                if index < array.len() {
                    if let Some(slot) = array.get_mut(index) {
                        merge_value(slot, item);
                    }
                } else if let Some(fresh) = new_value(item) {
                    array.push(fresh);
                }
            }
        }
        (current, value) => {
            if let Some(mut fresh) = new_value(value) {
                // Keep the comments and spacing around the old value.
                *fresh.decor_mut() = current.decor().clone();
                *current = fresh;
            }
        }
    }
}
