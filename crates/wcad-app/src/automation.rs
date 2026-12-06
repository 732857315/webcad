//! Structured, revision-checked electronics edits for AI clients and human review.
//!
//! `preview` validates a complete batch against a copy of the model. `apply` performs the same
//! checks and records one undo step. The review panel additionally binds approval to the exact
//! proposal text and the current document identity.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wcad_doc::electronics::{EdaOperation, Electronics, PinRef};

use crate::editor::{Editor, Workspace};

const PROTOCOL_VERSION: u32 = 1;
const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_OPERATIONS: usize = 1000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Snapshot {},
    Schema {},
    Preview {
        expected_revision: u64,
        expected_document_generation: u64,
        actor: String,
        label: String,
        operations: Vec<EdaOperation>,
    },
    Apply {
        expected_revision: u64,
        expected_document_generation: u64,
        actor: String,
        label: String,
        operations: Vec<EdaOperation>,
    },
}

#[derive(Clone, Debug)]
struct Batch {
    revision: u64,
    generation: u64,
    actor: String,
    label: String,
    operations: Vec<EdaOperation>,
}

impl Request {
    fn into_batch(self) -> Result<Batch, String> {
        match self {
            Self::Preview {
                expected_revision,
                expected_document_generation,
                actor,
                label,
                operations,
            }
            | Self::Apply {
                expected_revision,
                expected_document_generation,
                actor,
                label,
                operations,
            } => Ok(Batch {
                revision: expected_revision,
                generation: expected_document_generation,
                actor,
                label,
                operations,
            }),
            _ => Err("A proposal must use action 'preview' or 'apply'.".into()),
        }
    }
}

fn parse(input: &str) -> Result<Request, String> {
    if input.len() > MAX_REQUEST_BYTES {
        return Err("Request exceeds the 2 MiB limit.".into());
    }
    serde_json::from_str(input).map_err(|e| format!("Invalid automation request: {e}"))
}

fn validate_context(ed: &Editor, batch: &Batch) -> Result<(), String> {
    if batch.generation != ed.document_generation() {
        return Err("Document changed. Read a fresh snapshot and review a new proposal.".into());
    }
    if batch.revision != ed.doc.revision() {
        return Err(format!(
            "Revision conflict: expected {}, current {}. Read a fresh snapshot and review a new proposal.",
            batch.revision,
            ed.doc.revision()
        ));
    }
    if batch.actor.trim().is_empty() || batch.actor.chars().count() > 120 {
        return Err("actor must contain 1–120 characters.".into());
    }
    if batch.label.trim().is_empty() || batch.label.chars().count() > 256 {
        return Err("label must contain 1–256 characters.".into());
    }
    if batch.operations.is_empty() || batch.operations.len() > MAX_OPERATIONS {
        return Err(format!("operations must contain 1–{MAX_OPERATIONS} items."));
    }
    Ok(())
}

fn candidate(ed: &Editor, batch: &Batch) -> Result<Electronics, String> {
    validate_context(ed, batch)?;
    ed.doc.electronics.apply_operations(&batch.operations)
}

fn counts(model: &Value) -> Value {
    let mut counts = serde_json::Map::new();
    for name in ["components", "nets", "wires", "tracks"] {
        let count = match &model[name] {
            Value::Array(items) => items.len(),
            Value::Object(items) => items.len(),
            _ => 0,
        };
        counts.insert(name.into(), json!(count));
    }
    Value::Object(counts)
}

fn indexed_items(value: &Value) -> std::collections::BTreeMap<String, &Value> {
    match value {
        Value::Object(items) => items.iter().map(|(id, item)| (id.clone(), item)).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| item["id"].as_str().map(|id| (id.to_owned(), item)))
            .collect(),
        _ => Default::default(),
    }
}

fn differences(before: &Value, after: &Value) -> Value {
    let mut changes = serde_json::Map::new();
    for name in ["components", "nets", "wires", "tracks"] {
        let old = indexed_items(&before[name]);
        let new = indexed_items(&after[name]);
        let added: Vec<_> = new.keys().filter(|id| !old.contains_key(*id)).collect();
        let removed: Vec<_> = old.keys().filter(|id| !new.contains_key(*id)).collect();
        let updated: Vec<_> = new
            .iter()
            .filter_map(|(id, value)| old.get(id).filter(|old| *old != value).map(|_| id))
            .collect();
        changes.insert(
            name.into(),
            json!({"added":added,"removed":removed,"updated":updated}),
        );
    }
    if before["board"] != after["board"] {
        changes.insert(
            "board".into(),
            json!({"before": before["board"], "after": after["board"]}),
        );
    }
    Value::Object(changes)
}

// Expose transformed pin coordinates so clients can route rotated footprints without duplicating
// the built-in library geometry or trying to infer endpoints from rendered symbols.
fn pin_positions(model: &Electronics) -> Value {
    let memberships: std::collections::BTreeMap<_, _> = model
        .nets
        .values()
        .flat_map(|net| net.pins.iter().map(move |pin| (pin, &net.id)))
        .collect();
    let pins: Vec<_> = model
        .components
        .values()
        .flat_map(|component| {
            let memberships = &memberships;
            component.kind.pins().iter().map(move |pin| {
                let reference = PinRef {
                    component: component.id.clone(),
                    pin: pin.number.into(),
                };
                json!({
                    "component": component.id,
                    "reference": component.reference,
                    "pin": pin.number,
                    "name": pin.name,
                    "net": memberships.get(&reference),
                    "schematic_position": model.pin_position(&reference, false),
                    "pcb_position": model.pin_position(&reference, true),
                })
            })
        })
        .collect();
    json!(pins)
}

fn snapshot(ed: &Editor) -> Value {
    let electronics = json!(ed.doc.electronics);
    json!({
        "protocol_version": PROTOCOL_VERSION,
        "action": "snapshot",
        "revision": ed.doc.revision(),
        "document_generation": ed.document_generation(),
        "title": ed.doc.meta.title,
        "workspace": match ed.workspace {
            Workspace::Drafting => "drafting",
            Workspace::Modeling => "modeling",
            Workspace::Schematic => "schematic",
            Workspace::Pcb => "pcb",
        },
        "selected_electronics": ed.electronics_selection,
        "pin_positions": pin_positions(&ed.doc.electronics),
        "electronics_units": "mm",
        "rotation_units": "radians",
        "selected_drawing_entities": ed.selection.to_vec(),
        "counts": counts(&electronics),
        "electronics": electronics,
        "issues": ed.doc.electronics.check_rules(),
    })
}

fn batch_response(ed: &Editor, batch: &Batch, next: &Electronics, apply: bool) -> Value {
    let before = json!(ed.doc.electronics);
    let after = json!(next);
    let changed = before != after;
    json!({
        "protocol_version": PROTOCOL_VERSION,
        "action": if apply {"apply"} else {"preview"},
        "applied": apply,
        "changed": changed,
        "base_revision": ed.doc.revision(),
        "revision": ed.doc.revision() + u64::from(apply && changed),
        "document_generation": ed.document_generation(),
        "actor": batch.actor,
        "label": batch.label,
        "operation_count": batch.operations.len(),
        "counts_before": counts(&before),
        "counts_after": counts(&after),
        "changes": differences(&before, &after),
        "electronics": after,
        "pin_positions": pin_positions(next),
        "issues": next.check_rules(),
    })
}

fn apply_batch(ed: &mut Editor, batch: &Batch) -> Result<String, String> {
    let next = candidate(ed, batch)?;
    // Serialize before the transaction, so even a response error cannot leave an unreported edit.
    let response = serde_json::to_string_pretty(&batch_response(ed, batch, &next, true))
        .map_err(|e| e.to_string())?;
    ed.doc.transact(
        format!("{}: {}", batch.actor.trim(), batch.label.trim()),
        |tx| {
            *tx.electronics_mut() = next;
        },
    );
    ed.pump();
    Ok(response)
}

/// Execute one JSON protocol request. Errors leave the document and undo history untouched.
///
/// Programmatic `apply` is an explicit write. Clients that need a human approval workflow should
/// send their proposal to the review panel, or call `preview` and obtain approval before `apply`.
pub fn execute_json(ed: &mut Editor, input: &str) -> Result<String, String> {
    let request = parse(input)?;
    let response = match request {
        Request::Snapshot {} => snapshot(ed),
        Request::Schema {} => schema(),
        request @ Request::Preview { .. } => {
            let batch = request.into_batch()?;
            let next = candidate(ed, &batch)?;
            batch_response(ed, &batch, &next, false)
        }
        request @ Request::Apply { .. } => return apply_batch(ed, &request.into_batch()?),
    };
    serde_json::to_string_pretty(&response).map_err(|e| e.to_string())
}

/// Discoverable JSON Schema and protocol semantics. Definitions describe complete replacement
/// records; `put_*` operations update records with the same stable ID.
pub fn schema() -> Value {
    let mut preview = object_schema(
        json!({
            "action":{"const":"preview"},
            "expected_revision":{"type":"integer","minimum":0},
            "expected_document_generation":{"type":"integer","minimum":0},
            "actor":{"type":"string","minLength":1,"maxLength":120},
            "label":{"type":"string","minLength":1,"maxLength":256},
            "operations":{"type":"array","minItems":1,"maxItems":MAX_OPERATIONS,"items":{"$ref":"#/$defs/operation"}}
        }),
        &[
            "action",
            "expected_revision",
            "expected_document_generation",
            "actor",
            "label",
            "operations",
        ],
    );
    let mut apply = preview.clone();
    apply["properties"]["action"]["const"] = json!("apply");
    preview["description"] = json!(
        "Validate a batch on a copy; return changes and rule issues without mutating the document."
    );
    apply["description"] = json!(
        "Validate and apply one undoable batch. Read a fresh snapshot after a revision conflict."
    );
    let mut operations = Vec::new();
    for (op, key, definition) in [
        ("put_component", "component", "component"),
        ("put_net", "net", "net"),
        ("put_wire", "wire", "wire"),
        ("put_track", "track", "track"),
        ("set_board", "board", "board"),
    ] {
        let mut props = serde_json::Map::new();
        props.insert("op".into(), json!({"const":op}));
        props.insert(key.into(), json!({"$ref":format!("#/$defs/{definition}")}));
        operations.push(object_schema(Value::Object(props), &["op", key]));
    }
    for op in [
        "remove_component",
        "remove_net",
        "remove_wire",
        "remove_track",
    ] {
        operations.push(object_schema(
            json!({"op":{"const":op},"id":{"$ref":"#/$defs/id"}}),
            &["op", "id"],
        ));
    }
    json!({
        "$schema":"https://json-schema.org/draft/2020-12/schema",
        "title":"webcad electronics automation request",
        "protocol_version":PROTOCOL_VERSION,
        "description":"Electronics coordinates and widths are millimeters; rotations are radians. Stable IDs identify records. Include expected_document_generation from snapshot when a UI session can open another document. Structural validation rejects the whole batch; rule issues are reported for review and do not block applying valid geometry.",
        "oneOf":[
            object_schema(json!({"action":{"const":"snapshot"}}), &["action"]),
            object_schema(json!({"action":{"const":"schema"}}), &["action"]),
            preview,
            apply
        ],
        "$defs": {
            "id":{"type":"string","minLength":1},
            "point":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}},
            "placement":object_schema(json!({"position":{"$ref":"#/$defs/point"},"rotation":{"type":"number"}}), &["position","rotation"]),
            "component":object_schema(json!({
                "id":{"$ref":"#/$defs/id"},"reference":{"type":"string"},"value":{"type":"string"},
                "kind":{"enum":["resistor","capacitor","led","connector2"]},
                "schematic":{"$ref":"#/$defs/placement"},"pcb":{"$ref":"#/$defs/placement"},"locked":{"type":"boolean"}
            }), &["id","reference","value","kind","schematic","pcb","locked"]),
            "pin":object_schema(json!({"component":{"$ref":"#/$defs/id"},"pin":{"type":"string","enum":["1","2"]}}), &["component","pin"]),
            "net":object_schema(json!({"id":{"$ref":"#/$defs/id"},"name":{"type":"string"},"pins":{"type":"array","items":{"$ref":"#/$defs/pin"}}}), &["id","name","pins"]),
            "wire":object_schema(json!({"id":{"$ref":"#/$defs/id"},"net":{"$ref":"#/$defs/id"},"points":{"type":"array","minItems":2,"items":{"$ref":"#/$defs/point"}}}), &["id","net","points"]),
            "track":object_schema(json!({"id":{"$ref":"#/$defs/id"},"net":{"$ref":"#/$defs/id"},"layer":{"enum":["front","back"]},"width":{"type":"number","exclusiveMinimum":0},"points":{"type":"array","minItems":2,"items":{"$ref":"#/$defs/point"}}}), &["id","net","layer","width","points"]),
            "board":object_schema(json!({"width":{"type":"number","exclusiveMinimum":0},"height":{"type":"number","exclusiveMinimum":0},"clearance":{"type":"number","minimum":0}}), &["width","height","clearance"]),
            "operation":{"oneOf":operations}
        }
    })
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

#[derive(Default)]
pub struct AutomationPanel {
    input: String,
    output: String,
    error: bool,
    reviewed: Option<ReviewedProposal>,
    initialized: bool,
}

struct ReviewedProposal {
    batch: Batch,
    input: String,
    generation: u64,
}

impl AutomationPanel {
    fn preview(&mut self, ed: &Editor) {
        self.reviewed = None;
        let result = (|| {
            let batch = parse(&self.input)?.into_batch()?;
            let next = candidate(ed, &batch)?;
            let response = serde_json::to_string_pretty(&batch_response(ed, &batch, &next, false))
                .map_err(|e| e.to_string())?;
            self.reviewed = Some(ReviewedProposal {
                batch,
                input: self.input.clone(),
                generation: ed.document_generation(),
            });
            Ok(response)
        })();
        self.set_result(result);
    }

    fn can_apply(&self, ed: &Editor) -> bool {
        self.reviewed.as_ref().is_some_and(|proposal| {
            proposal.input == self.input
                && proposal.generation == ed.document_generation()
                && proposal.batch.revision == ed.doc.revision()
        })
    }

    fn apply(&mut self, ed: &mut Editor) {
        if !self.can_apply(ed) {
            self.reviewed = None;
            self.set_result(Err(
                "Proposal or document changed. Preview again before applying.".into(),
            ));
            return;
        }
        if let Some(proposal) = self.reviewed.take() {
            let result = apply_batch(ed, &proposal.batch);
            self.set_result(result);
        }
    }

    fn set_result(&mut self, result: Result<String, String>) {
        match result {
            Ok(text) => {
                self.output = text;
                self.error = false;
            }
            Err(error) => {
                self.output = error;
                self.error = true;
            }
        }
    }

    fn example(&mut self, ed: &Editor) {
        self.input = serde_json::to_string_pretty(&json!({
            "action":"preview",
            "expected_revision":ed.doc.revision(),
            "expected_document_generation":ed.document_generation(),
            "actor":"assistant",
            "label":"Set board size",
            "operations":[{"op":"set_board","board":{"width":80.0,"height":60.0,"clearance":0.25}}]
        }))
        .unwrap_or_default();
        self.reviewed = None;
        self.initialized = true;
    }
}

/// The body of the AI collaboration window. Proposals always require an explicit preview before
/// its Apply button is enabled; pasting an `apply` request does not execute it.
pub fn panel(ui: &mut egui::Ui, ed: &mut Editor, state: &mut AutomationPanel) {
    let lang = ed.lang;
    if !state.initialized {
        state.example(ed);
    }
    ui.label(lang.pick(
        "复制快照给 AI → 粘贴 JSON 提案 → 预览变更和规则检查 → 人工应用。每批修改均可撤销。",
        "Copy a snapshot to AI → paste a JSON proposal → preview changes and rule checks → apply. Each batch is undoable.",
    ));
    ui.small(format!(
        "{}: {} · {}: {}",
        lang.pick("文档版本", "Revision"),
        ed.doc.revision(),
        lang.pick("文档会话", "Document generation"),
        ed.document_generation()
    ));
    ui.horizontal_wrapped(|ui| {
        if ui.button(lang.pick("读取快照", "Read snapshot")).clicked() {
            state.reviewed = None;
            state.set_result(execute_json(ed, r#"{"action":"snapshot"}"#));
        }
        if ui.button(lang.pick("复制快照", "Copy snapshot")).clicked()
            && let Ok(snapshot) = execute_json(ed, r#"{"action":"snapshot"}"#)
        {
            ui.ctx().copy_text(snapshot);
        }
        if ui.button(lang.pick("协议格式", "JSON schema")).clicked() {
            state.reviewed = None;
            state.set_result(execute_json(ed, r#"{"action":"schema"}"#));
        }
        if ui.button(lang.pick("插入示例", "Insert example")).clicked() {
            state.example(ed);
        }
    });
    ui.separator();
    ui.label(lang.pick("JSON 提案（可直接编辑）", "JSON proposal (editable)"));
    let edited = egui::ScrollArea::vertical()
        .id_salt("automation_input")
        .max_height(210.0)
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut state.input)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(10),
            )
            .changed()
        })
        .inner;
    if edited {
        state.reviewed = None;
    }
    ui.horizontal(|ui| {
        if ui
            .button(lang.pick("预览提案", "Preview proposal"))
            .clicked()
        {
            state.preview(ed);
        }
        if ui
            .add_enabled(
                state.can_apply(ed),
                egui::Button::new(lang.pick("应用已审阅提案", "Apply reviewed proposal")),
            )
            .clicked()
        {
            state.apply(ed);
        }
        if ui.button(lang.pick("复制结果", "Copy result")).clicked() {
            ui.ctx().copy_text(state.output.clone());
        }
    });
    if state.reviewed.is_some() && !state.can_apply(ed) {
        ui.colored_label(
            egui::Color32::YELLOW,
            lang.pick(
                "文档已更改，请更新版本并重新预览。",
                "Document changed; update the revision and preview again.",
            ),
        );
    }
    ui.separator();
    ui.label(lang.pick("审阅结果 / 规则检查", "Review / rule checks"));
    if state.error {
        ui.colored_label(egui::Color32::LIGHT_RED, &state.output);
    } else {
        egui::ScrollArea::vertical()
            .id_salt("automation_output")
            .max_height(300.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut state.output)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .desired_rows(10)
                        .interactive(false),
                );
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Harness;

    fn board_request(action: &str, revision: u64, width: f64) -> String {
        json!({"action":action,"expected_revision":revision,"expected_document_generation":0,"actor":"test-agent","label":"Resize board","operations":[{"op":"set_board","board":{"width":width,"height":60.0,"clearance":0.25}}]}).to_string()
    }

    #[test]
    fn preview_is_read_only_and_apply_is_one_undo_step() {
        let mut h = Harness::new();
        let before = json!(h.ed.doc.electronics);
        let preview: Value = serde_json::from_str(
            &execute_json(&mut h.ed, &board_request("preview", 0, 77.0)).unwrap(),
        )
        .unwrap();
        assert_eq!(json!(h.ed.doc.electronics), before);
        assert_eq!(h.ed.doc.revision(), 0);
        assert!(!h.ed.doc.can_undo());
        assert_eq!(preview["applied"], false);
        assert_eq!(preview["electronics"]["board"]["width"], 77.0);
        execute_json(&mut h.ed, &board_request("apply", 0, 77.0)).unwrap();
        assert_eq!(h.ed.doc.revision(), 1);
        assert_eq!(h.ed.doc.undo_label(), Some("test-agent: Resize board"));
        assert!(h.ed.doc.undo().is_some());
        assert_eq!(json!(h.ed.doc.electronics), before);
        assert!(!h.ed.doc.can_undo());
        assert!(h.ed.doc.redo().is_some());
        assert_eq!(json!(h.ed.doc.electronics)["board"]["width"], 77.0);
    }

    #[test]
    fn stale_and_invalid_batches_do_not_partially_apply() {
        let mut h = Harness::new();
        execute_json(&mut h.ed, &board_request("apply", 0, 77.0)).unwrap();
        let before = json!(h.ed.doc.electronics);
        assert!(
            execute_json(&mut h.ed, &board_request("apply", 0, 88.0))
                .unwrap_err()
                .contains("Revision conflict")
        );
        let mut invalid: Value = serde_json::from_str(&board_request("apply", 1, 88.0)).unwrap();
        invalid["operations"]
            .as_array_mut()
            .unwrap()
            .push(json!({"op":"set_board","board":{"width":-1.0,"height":60.0,"clearance":0.25}}));
        assert!(execute_json(&mut h.ed, &invalid.to_string()).is_err());
        assert_eq!(json!(h.ed.doc.electronics), before);
        assert_eq!(h.ed.doc.revision(), 1);
        assert_eq!(h.ed.doc.undo_label(), Some("test-agent: Resize board"));
    }

    #[test]
    fn review_requires_same_text_revision_and_document() {
        let mut h = Harness::new();
        let mut panel = AutomationPanel {
            input: board_request("apply", 0, 77.0),
            ..Default::default()
        };
        assert!(!panel.can_apply(&h.ed));
        panel.preview(&h.ed);
        assert!(panel.can_apply(&h.ed));
        assert_eq!(
            h.ed.doc.revision(),
            0,
            "Pasted apply requests only preview in the panel"
        );
        panel.input.push(' ');
        assert!(!panel.can_apply(&h.ed));
        panel.preview(&h.ed);
        assert!(panel.can_apply(&h.ed));
        h.ed.set_document(wcad_doc::Document::new());
        assert!(
            !panel.can_apply(&h.ed),
            "A new document with the same revision invalidates review"
        );
        panel.apply(&mut h.ed);
        assert_eq!(h.ed.doc.revision(), 0);
        assert!(panel.error);
    }

    #[test]
    fn schema_and_snapshot_are_discoverable_and_strict() {
        let mut h = Harness::new();
        let schema: Value =
            serde_json::from_str(&execute_json(&mut h.ed, r#"{"action":"schema"}"#).unwrap())
                .unwrap();
        assert_eq!(
            schema["$defs"]["operation"]["oneOf"]
                .as_array()
                .unwrap()
                .len(),
            9
        );
        let snapshot: Value =
            serde_json::from_str(&execute_json(&mut h.ed, r#"{"action":"snapshot"}"#).unwrap())
                .unwrap();
        assert_eq!(snapshot["revision"], 0);
        assert_eq!(snapshot["workspace"], "drafting");
        assert_eq!(snapshot["selected_electronics"], Value::Null);
        assert!(snapshot["pin_positions"].is_array());
        assert!(snapshot["issues"].is_array());
        assert!(execute_json(&mut h.ed, r#"{"action":"snapshot","unexpected":true}"#).is_err());
        let mut wrong_document: Value =
            serde_json::from_str(&board_request("apply", 0, 77.0)).unwrap();
        wrong_document["expected_document_generation"] = json!(99);
        assert!(
            execute_json(&mut h.ed, &wrong_document.to_string())
                .unwrap_err()
                .contains("Document changed")
        );
        assert_eq!(h.ed.doc.revision(), 0);
    }
}
