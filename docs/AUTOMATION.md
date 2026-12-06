# AI and human electronics editing

webcad shares one electronics model between the schematic, PCB canvas, property editor and JSON
API. Components and nets have stable string IDs. Every successful batch is a single named
undo/redo step, so human and automated edits use the same history.

## Review proposals in the app

1. Open **AI** in the toolbar, or run `AIWORKSPACE`.
2. Click **Copy snapshot** and provide the JSON to an assistant. **JSON schema** describes every
   supported operation. **Insert example** creates a board-size proposal for the current document.
3. Paste a proposal, then click **Preview proposal**. Review `changes`, the resulting
   `electronics`, and `issues`. Preview does not change the document, even if the pasted request
   says `"action":"apply"`.
4. Click **Apply reviewed proposal** to commit. Editing the proposal, replacing the document, or
   any intervening human/AI edit requires another preview. Undo reverts the entire batch.

The command line also accepts `AI {"action":"snapshot"}` and other protocol requests. Explicit
`apply` requests on this command line, the browser API and CLI execute directly; clients should
obtain any needed human approval before sending them. The review panel is the in-app approval path.

## Protocol version 1

Read the current context first:

```json
{"action":"snapshot"}
```

The result includes `revision`, `document_generation`, `electronics`, `issues`, collection counts,
document title, `workspace` (`drafting`, `modeling`, `schematic`, or `pcb`), and selection context.
`selected_electronics` is either null or `{kind,id}` for the current electronics selection;
`selected_drawing_entities` lists selected drafting entity IDs. Electronics geometry is always in millimeters;
rotation is in radians. Component maps, net maps, wire maps and track maps are keyed by their IDs.
`selected_drawing_entities` describes the drafting workspace only. `pin_positions` lists every
component pin's reference, name, net ID (or null), and transformed `schematic_position` and
`pcb_position`. Use these coordinates as routing endpoints, including for rotated components.
Preview/apply results also contain `pin_positions` for the proposed model.

Use `{"action":"schema"}` to obtain the JSON Schema for requests, including all operation and
record definitions. The protocol rejects unknown request and operation fields, malformed JSON,
empty operation batches, missing revision or document generation, and invalid model references.
The limit is 1,000 operations and 2 MiB per request.

Both `preview` and `apply` require the exact context from the snapshot:

```json
{
  "action": "preview",
  "expected_revision": 0,
  "expected_document_generation": 0,
  "actor": "layout-assistant",
  "label": "Add R1",
  "operations": [
    {
      "op": "put_component",
      "component": {
        "id": "r1",
        "reference": "R1",
        "value": "1k",
        "kind": "resistor",
        "schematic": { "position": [30, 30], "rotation": 0 },
        "pcb": { "position": [30, 30], "rotation": 0 },
        "locked": false
      }
    }
  ]
}
```

Replace the two context values with the latest snapshot values. Preview returns `applied:false`,
`changed`, `base_revision`, `revision`, counts before/after, IDs added/updated/removed, the complete
proposed electronics model, and rule issues. Board changes include the old and new dimensions.

After reviewing, submit the same request with `"action":"apply"`. A successful edit increments
`revision`; a valid batch that changes nothing does not add history or increment it. The history
label is `actor: label`. A revision conflict, wrong document generation, malformed record or
invalid batch leaves the entire document and history unchanged. Read a fresh snapshot and rebuild
the proposal after a conflict. Undo and redo also increment revision. Document generation changes
when the session opens or creates another document, including a replacement with the same revision.
These counters belong to the running editor session; they are not persisted concurrency tokens
for independently running CLI processes.

| Operation | Payload | Behavior |
|---|---|---|
| `put_component` | `component` | Create or replace a complete component record by ID |
| `remove_component` | `id` | Remove a component and remove its pin references from nets |
| `put_net` | `net` | Create or replace a net and its explicit pin membership |
| `remove_net` | `id` | Remove a net and its schematic wires and copper tracks |
| `put_wire` | `wire` | Create or replace a schematic polyline |
| `remove_wire` | `id` | Remove a schematic polyline |
| `put_track` | `track` | Create or replace a PCB copper polyline |
| `remove_track` | `id` | Remove a PCB copper polyline |
| `set_board` | `board` | Replace rectangular board dimensions and clearance |

Net pin membership is authoritative. Removing a wire or track removes its drawn path, while
keeping the logical net. To disconnect a pin, replace its net with a `put_net` record omitting
that pin; remove or update affected paths in the same batch. The component inspector's Disconnect
button performs this as one undoable action and removes incident endpoint paths in both views.
Likewise, API `put_component` stores placements exactly as supplied: when moving a connected
component, include updated paths using the `pin_positions` from the snapshot. Interactive canvas
moves and property edits automatically keep attached endpoints with their pins.

Operations run in order, with structural validation of the final model. A net may reference
components introduced later in the same batch. `put_*` is a complete record replacement, not a
partial-field merge. Reference designators and net names must be nonempty and unique. Existing
locked components must first be unlocked with an otherwise unchanged `put_component` before
geometry or other properties can be changed. The preview reports cascading removals too.

Available component kinds are `resistor`, `capacitor`, `led`, and `connector2`; each has pins
`"1"` and `"2"` **as strings**. LED pins are anode and cathode respectively. For example:

```json
{
  "op": "put_net",
  "net": {
    "id": "power",
    "name": "+5V",
    "pins": [
      { "component": "j1", "pin": "1" },
      { "component": "r1", "pin": "1" }
    ]
  }
}
```

Wires are `{id,net,points}`. Copper tracks are `{id,net,layer,width,points}`, with layer `front` or
`back`, positive width, and at least two `[x,y]` points. A board is
`{width,height,clearance}`, with positive dimensions and nonnegative clearance. Board origin is
`[0,0]`. One pin cannot belong to multiple nets. A polyline crossing in the schematic does not
assign net membership: net pin references are authoritative.

## Browser integration

Once the web application has loaded, same-page automation can use `window.webcad.request`.
It returns a Promise of the parsed protocol response and rejects on errors. Requests execute on
the UI thread and therefore share the live document, undo history, and revision checks.

```javascript
const snapshot = await window.webcad.request({ action: "snapshot" });
const proposal = {
  action: "preview",
  expected_revision: snapshot.revision,
  expected_document_generation: snapshot.document_generation,
  actor: "layout-assistant",
  label: "Resize board",
  operations: [{
    op: "set_board",
    board: { width: 80, height: 60, clearance: 0.25 }
  }]
};
const review = await window.webcad.request(proposal);
console.log(review.changes, review.issues);
// After the proposal has been reviewed and approved:
const result = await window.webcad.request({ ...proposal, action: "apply" });
```

Calls made while the app is loading reject. The bridge queues at most 128 pending requests.
This is a same-page API; it does not start a remote server or provide an authentication layer.

## Headless CLI

Build or run the CLI with Cargo. It reads one compact JSON request per stdin line and writes one
JSON response per line. Keep the process open for an interactive read/preview/apply session.

```sh
cargo build -p wcad-app --bin webcad-cli
printf '%s\n' '{"action":"snapshot"}' | target/debug/webcad-cli --demo
```

Arguments:

| Argument | Meaning |
|---|---|
| `--input source.wcad` | Load a document; also supports `.wcadz` |
| `--output result.wcad` | Save after all requests succeed; the path must not already exist |
| `--demo` | Initialize the LED demonstration in an empty electronics document |

Responses are `{"ok":true,"result":...}` or `{"ok":false,"error":"..."}`. Any failed request
makes the process exit unsuccessfully and prevents writing the output file. Earlier successful
batches still exist in that process's memory; each individual batch remains atomic. Existing
output files are protected against overwriting. The file extension `.wcadz` selects compression.

A new empty CLI session starts with revision `0`, generation `0`; loading an input file starts
with revision `0`, generation `1`; `--demo` increments revision. Always read a snapshot to obtain
the actual values. This Python example keeps one process alive through the complete workflow:

```python
import json
import subprocess

process = subprocess.Popen(
    ["target/debug/webcad-cli", "--output", "reviewed-board.wcad"],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
)

def request(value):
    process.stdin.write(json.dumps(value) + "\n")
    process.stdin.flush()
    response = json.loads(process.stdout.readline())
    if not response["ok"]:
        raise RuntimeError(response["error"])
    return response["result"]

snapshot = request({"action": "snapshot"})
proposal = {
    "action": "preview",
    "expected_revision": snapshot["revision"],
    "expected_document_generation": snapshot["document_generation"],
    "actor": "layout-assistant",
    "label": "Resize board",
    "operations": [{"op": "set_board", "board": {
        "width": 80, "height": 60, "clearance": 0.25,
    }}],
}
print(json.dumps(request(proposal), indent=2))
# Obtain approval here when a human review is required.
request({**proposal, "action": "apply"})
process.stdin.close()
assert process.wait() == 0
```

## Scope of checks

Structural validation and design-rule checks serve different purposes. Invalid references,
nonfinite geometry, nonpositive dimensions and duplicate net pin assignments reject a batch.
Editable issues such as unconnected pins, unrouted nets, copper clearance and board-edge
violations appear in `issues` with severity, code, message and object IDs. Such issues do not block
a structurally valid edit; review them in the preview and PCB rule panel.

This version provides built-in two-pin footprints, a rectangular board and two copper layers.
The checks are editing aids. There is no fabrication export, arbitrary footprint library,
autorouter, via model or circuit simulator in this protocol. Finishing an edit does not establish
manufacturing readiness or validate electrical behavior.

Native saves now use webcad file format version 2. Version 1 files remain readable; older applications reject version 2 instead of silently dropping the electronics data.
