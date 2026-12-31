//! The editable subset of the desktop HUD. The desktop parser validates colors,
//! metric names and enums. Enforce the editor's ranges here too, so an edit
//! cannot silently clamp to something other than the requested value.

use super::{INVALID, Object};
use crate::overlay::Layout;
use serde_json::{Value, json};

const COLOR: &str = "^#[0-9a-fA-F]{6}$";

pub(super) fn properties() -> Value {
    let standard = json!(Layout::default());
    let metrics: Vec<_> = standard["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["metric"])
        .collect();
    json!({
        "anchor": {"type": "string", "enum": [
            "top_left", "top", "top_right", "bottom_left", "bottom", "bottom_right"
        ]},
        "offset": {
            "description": "[x, y] inward from the anchor. Positive x moves right at center.",
            "type": "array", "minItems": 2, "maxItems": 2,
            "items": {"type": "number", "minimum": -4000, "maximum": 4000}
        },
        "arrangement": {"type": "string", "enum": ["list", "tiles", "strip"]},
        "headline": {"type": "boolean", "description": "Enlarge the first metric."},
        "numbers": {"type": "string", "enum": ["interface", "monospace"]},
        "width": {"type": "number", "minimum": 60, "maximum": 480},
        "scale": {"type": "number", "minimum": 0.5, "maximum": 3},
        "history_runs": {"type": "integer", "minimum": 1, "maximum": 10},
        "panel": {"type": "string", "pattern": COLOR},
        "labels": {"type": "string", "pattern": COLOR},
        "panel_opacity": {"type": "number", "minimum": 0, "maximum": 1},
        "text_opacity": {"type": "number", "minimum": 0.3, "maximum": 1},
        "graph": graph_schema(),
        "items": items_schema(&metrics)
    })
}

fn graph_schema() -> Value {
    json!({
        "type": "object", "minProperties": 1, "additionalProperties": false,
        "description": "Frame time graph. Use null for automatic ceiling or no target line.",
        "properties": {
            "style": {"type": "string", "enum": ["line", "area", "bars"]},
            "height": {"type": "number", "minimum": 16, "maximum": 120},
            "frames": {"type": "integer", "minimum": 30, "maximum": 240},
            "ceiling_ms": {"type": ["number", "null"], "minimum": 4, "maximum": 200},
            "target_fps": {"type": ["number", "null"], "minimum": 15, "maximum": 500}
        }
    })
}

fn items_schema(metrics: &[&Value]) -> Value {
    json!({
        "description": "Move these metrics to the front in this order, once each. \
            Omitted metrics keep their relative order and visibility. Set show to toggle \
            a metric or color to #RRGGBB (null restores the default).",
        "type": "array", "minItems": 1, "maxItems": metrics.len(),
        "items": {
            "type": "object", "required": ["metric"], "additionalProperties": false,
            "properties": {
                "metric": {"type": "string", "enum": metrics},
                "show": {"type": "boolean"},
                "color": {"type": ["string", "null"], "pattern": COLOR}
            }
        }
    })
}

/// Keep the wire projection explicit even if the desktop adds new fields.
pub(super) fn visible(mut layout: Value) -> Result<Value, &'static str> {
    let allowed = properties();
    let filter = |object: &mut Value, fields: &Value| -> Result<(), &'static str> {
        object
            .as_object_mut()
            .ok_or(INVALID)?
            .retain(|key, _| fields.get(key).is_some());
        Ok(())
    };
    filter(&mut layout, &allowed)?;
    filter(&mut layout["graph"], &allowed["graph"]["properties"])?;
    for item in layout["items"].as_array_mut().ok_or(INVALID)? {
        filter(item, &allowed["items"]["items"]["properties"])?;
    }
    Ok(layout)
}

pub(super) fn edit(
    layout: &mut Object,
    current: &Value,
    args: &Object,
) -> Result<(), &'static str> {
    let properties = properties();
    for (key, value) in args {
        let field = properties.get(key).ok_or("Unknown HUD setting.")?;
        let change = match key.as_str() {
            "items" => edit_items(layout, current, value)?,
            "graph" => {
                let graph = layout.entry("graph").or_insert_with(|| json!({}));
                let stored = graph.as_object_mut().ok_or(INVALID)?;
                let patch = value.as_object().filter(|p| !p.is_empty()).ok_or(INVALID)?;
                for (name, setting) in patch {
                    let spec = field["properties"]
                        .get(name)
                        .ok_or("Unknown graph setting.")?;
                    check(setting, spec)?;
                    stored.insert(name.clone(), setting.clone());
                }
                continue;
            }
            "offset" => {
                let pair = value.as_array().ok_or(INVALID)?;
                if pair.len() != 2 || !pair.iter().all(|v| in_range(v, &field["items"])) {
                    return Err("Use two offsets between -4000 and 4000.");
                }
                value.clone()
            }
            _ => {
                check(value, field)?;
                value.clone()
            }
        };
        layout.insert(key.clone(), change);
    }
    Ok(())
}

fn check(value: &Value, field: &Value) -> Result<(), &'static str> {
    let valid = match field["type"].as_str() {
        Some("boolean") => value.is_boolean(),
        Some("string") => value.is_string(),
        Some("integer") => value.is_u64() && in_range(value, field),
        Some("number") => in_range(value, field),
        None if field["type"] == json!(["number", "null"]) => {
            value.is_null() || in_range(value, field)
        }
        _ => false,
    };
    if !valid {
        return Err("HUD setting is outside the specified range or has the wrong type.");
    }
    Ok(())
}

fn in_range(value: &Value, field: &Value) -> bool {
    let (Some(min), Some(max), Some(n)) = (
        field["minimum"].as_f64(),
        field["maximum"].as_f64(),
        value.as_f64(),
    ) else {
        return false;
    };
    (min..=max).contains(&n)
}

fn edit_items(layout: &mut Object, current: &Value, value: &Value) -> Result<Value, &'static str> {
    let changes = value.as_array().ok_or(INVALID)?;
    let mut remaining = current["items"].as_array().ok_or(INVALID)?.clone();
    if changes.is_empty() || changes.len() > remaining.len() {
        return Err("Supply one or more distinct HUD metrics.");
    }
    // Preserve unknown fields on each original row. The normalized list has
    // completed partial layouts with hidden metrics in the editor's order.
    if let Some(stored) = layout.remove("items") {
        for (index, item) in stored.as_array().ok_or(INVALID)?.iter().enumerate() {
            let row = remaining.get_mut(index).ok_or(INVALID)?;
            if row["metric"] != item["metric"] {
                return Err("Cannot safely edit duplicated or invalid HUD metrics.");
            }
            *row = item.clone();
        }
    }
    let mut items = Vec::with_capacity(remaining.len());
    for change in changes {
        let fields = change.as_object().ok_or(INVALID)?;
        let metric = change["metric"].as_str().ok_or(INVALID)?;
        let index = remaining
            .iter()
            .position(|row| row["metric"] == metric)
            .ok_or("Use a known HUD metric only once.")?;
        let mut row = remaining.remove(index);
        for (key, value) in fields {
            match key.as_str() {
                "metric" => (),
                "show" if value.is_boolean() => row["show"] = value.clone(),
                "color" if value.is_string() || value.is_null() => row["color"] = value.clone(),
                _ => return Err("A metric accepts only metric, show and color."),
            }
        }
        items.push(row);
    }
    items.extend(remaining);
    Ok(Value::Array(items))
}
